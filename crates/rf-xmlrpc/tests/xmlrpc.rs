//! Differential tests: `xmlrpc.php` (rf-xmlrpc) vs the reference PHP WordPress.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

fn admin() -> [String; 2] {
    [s("admin"), s("admin")]
}

/// Requests whose answer does not depend on the database content: compared against the
/// shared live instance (http://127.0.0.1:8082), Rust running on a copy of `wp_ref`.
#[test]
fn live_static_calls() {
    if !live_available() {
        eprintln!("SKIP: reference WordPress on :8082 not running");
        return;
    }
    let Some(app) = app("rf_test_xmlrpc_live") else {
        return;
    };
    let cases: Vec<(&str, &str, &str, String)> = vec![
        ("get", "GET", "", String::new()),
        ("put", "PUT", "", String::new()),
        ("list_methods", "POST", "", call("system.listMethods", &[])),
        (
            "capabilities",
            "POST",
            "",
            call("system.getCapabilities", &[]),
        ),
        ("say_hello", "POST", "", call("demo.sayHello", &[])),
        (
            "add_two",
            "POST",
            "",
            call("demo.addTwoNumbers", &[i(3), i(39)]),
        ),
        (
            "add_two_short",
            "POST",
            "",
            call("demo.addTwoNumbers", &[i(3)]),
        ),
        (
            "add_two_double",
            "POST",
            "",
            call(
                "demo.addTwoNumbers",
                &["<double>1.5</double>".into(), s("2")],
            ),
        ),
        ("unknown_method", "POST", "", call("wp.noSuchMethod", &[])),
        (
            "parse_error",
            "POST",
            "",
            "<methodCall><methodName>x".into(),
        ),
        ("empty_body", "POST", "", String::new()),
        (
            "not_method_call",
            "POST",
            "",
            "<?xml version=\"1.0\"?><methodResponse><params/></methodResponse>".into(),
        ),
        (
            "bad_login",
            "POST",
            "",
            call("wp.getUsersBlogs", &[s("admin"), s("wrong")]),
        ),
        (
            "bad_login_quote",
            "POST",
            "",
            call("wp.getUsersBlogs", &[s("ad'min"), s("pa\"ss\\")]),
        ),
        ("insufficient_args", "POST", "", call("wp.getPost", &[i(1)])),
        (
            "blogger_template",
            "POST",
            "",
            call("blogger.getTemplate", &[]),
        ),
        (
            "mt_supported_methods",
            "POST",
            "",
            call("mt.supportedMethods", &[]),
        ),
        (
            "mt_text_filters",
            "POST",
            "",
            call("mt.supportedTextFilters", &[]),
        ),
        (
            "pingback_bad_args",
            "POST",
            "",
            call("pingback.ping", &[s("x")]),
        ),
        (
            "multicall",
            "POST",
            "",
            call(
                "system.multicall",
                &[arr(&[
                    st(&[("methodName", s("demo.sayHello")), ("params", arr(&[]))]),
                    st(&[
                        ("methodName", s("demo.addTwoNumbers")),
                        ("params", arr(&[i(1), i(2)])),
                    ]),
                    st(&[("methodName", s("system.multicall")), ("params", arr(&[]))]),
                    st(&[("methodName", s("no.such")), ("params", arr(&[]))]),
                    st(&[
                        ("methodName", s("wp.getUsersBlogs")),
                        ("params", arr(&[s("admin"), s("bad")])),
                    ]),
                ])],
            ),
        ),
        (
            "multicall_bad",
            "POST",
            "",
            call("system.multicall", &[s("x")]),
        ),
        (
            "values",
            "POST",
            "",
            call(
                "demo.sayHello",
                &[
                    "<base64>aGVsbG8=</base64>".into(),
                    "<dateTime.iso8601>20240102T03:04:05</dateTime.iso8601>".into(),
                    "<i4>7</i4>".into(),
                    "plain".into(),
                ],
            ),
        ),
    ];
    for (name, method, q, body) in &cases {
        let r = rust(&app, method, q, body);
        let p = php(LIVE, method, q, body);
        assert_same(name, &r, &p);
    }
    // RSD: the live instance lives on :8082, the copy of wp_ref on :8081.
    let r = rust(&app, "GET", "rsd", "");
    let mut p = php(LIVE, "GET", "rsd", "");
    p.body = p.body.replace("127.0.0.1:8082", "127.0.0.1:8081");
    assert_same("rsd", &r, &p);
}

/// One request against both sides.
fn both(
    app: &std::sync::Arc<rf_core::App>,
    srv: &PhpServer,
    name: &str,
    body: &str,
    rules: &[(&str, &str)],
) -> String {
    let r = normalize(rust(app, "POST", "", body), rules);
    let p = normalize(php(&srv.base, "POST", "", body), rules);
    if std::env::var_os("RF_XMLRPC_DUMP").is_some() {
        let dir = std::env::temp_dir().join("rf-xmlrpc-dump");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(format!("{name}.xml")), &r.body);
    }
    assert_same(name, &r, &p);
    r.body
}

/// Read-only calls on the pristine content (Rust and PHP on the same database copy).
#[test]
fn read_only_calls() {
    let db = "rf_test_xmlrpc_read";
    let Some(app) = app(db) else { return };
    let Some(srv) = PhpServer::start(db) else {
        return;
    };
    let [u, p] = admin();
    let au = |extra: &[String]| -> Vec<String> {
        let mut v = vec![i(1), u.clone(), p.clone()];
        v.extend_from_slice(extra);
        v
    };
    let cases: Vec<(&str, String)> = vec![
        (
            "getUsersBlogs",
            call("wp.getUsersBlogs", &[u.clone(), p.clone()]),
        ),
        ("getPost", call("wp.getPost", &au(&[i(1)]))),
        (
            "getPost_fields",
            call(
                "wp.getPost",
                &au(&[
                    i(1),
                    arr(&[s("post_title"), s("terms"), s("custom_fields")]),
                ]),
            ),
        ),
        ("getPost_missing", call("wp.getPost", &au(&[i(999)]))),
        ("getPosts", call("wp.getPosts", &au(&[]))),
        (
            "getPosts_page",
            call(
                "wp.getPosts",
                &au(&[st(&[("post_type", s("page")), ("post_status", s("draft"))])]),
            ),
        ),
        (
            "getPosts_badtype",
            call("wp.getPosts", &au(&[st(&[("post_type", s("nope"))])])),
        ),
        ("getTerm", call("wp.getTerm", &au(&[s("category"), i(1)]))),
        ("getTerms", call("wp.getTerms", &au(&[s("category")]))),
        ("getTerms_badtax", call("wp.getTerms", &au(&[s("nope")]))),
        ("getTaxonomy", call("wp.getTaxonomy", &au(&[s("post_tag")]))),
        ("getTaxonomies", call("wp.getTaxonomies", &au(&[]))),
        ("getUser", call("wp.getUser", &au(&[i(1)]))),
        ("getUsers", call("wp.getUsers", &au(&[]))),
        ("getProfile", call("wp.getProfile", &au(&[]))),
        (
            "getPage",
            call("wp.getPage", &[i(1), i(2), u.clone(), p.clone()]),
        ),
        ("getPages", call("wp.getPages", &au(&[]))),
        ("getPageList", call("wp.getPageList", &au(&[]))),
        ("getAuthors", call("wp.getAuthors", &au(&[]))),
        ("getTags", call("wp.getTags", &au(&[]))),
        ("getCategories", call("wp.getCategories", &au(&[]))),
        (
            "suggestCategories",
            call("wp.suggestCategories", &au(&[s("Unc"), i(5)])),
        ),
        ("getComment", call("wp.getComment", &au(&[i(1)]))),
        (
            "getComments",
            call("wp.getComments", &au(&[st(&[("post_id", i(1))])])),
        ),
        ("getCommentCount", call("wp.getCommentCount", &au(&[i(1)]))),
        (
            "getCommentStatusList",
            call("wp.getCommentStatusList", &au(&[])),
        ),
        ("getPostStatusList", call("wp.getPostStatusList", &au(&[]))),
        ("getPageStatusList", call("wp.getPageStatusList", &au(&[]))),
        ("getPageTemplates", call("wp.getPageTemplates", &au(&[]))),
        ("getOptions", call("wp.getOptions", &au(&[]))),
        (
            "getOptions_some",
            call(
                "wp.getOptions",
                &au(&[arr(&[s("blog_title"), s("software_version"), s("nope")])]),
            ),
        ),
        ("getMediaLibrary", call("wp.getMediaLibrary", &au(&[]))),
        (
            "getMediaItem_missing",
            call("wp.getMediaItem", &au(&[i(1)])),
        ),
        ("getPostFormats", call("wp.getPostFormats", &au(&[]))),
        // `show-supported` needs the theme's add_theme_support( 'post-formats' ) from
        // functions.php (rf-theme), which the wave-1 theme environment does not run.
        ("getPostType", call("wp.getPostType", &au(&[s("post")]))),
        ("getPostTypes", call("wp.getPostTypes", &au(&[]))),
        ("getRevisions", call("wp.getRevisions", &au(&[i(1)]))),
        (
            "blogger_getUsersBlogs",
            call("blogger.getUsersBlogs", &[s("k"), u.clone(), p.clone()]),
        ),
        (
            "blogger_getUserInfo",
            call("blogger.getUserInfo", &[s("k"), u.clone(), p.clone()]),
        ),
        (
            "blogger_getPost",
            call("blogger.getPost", &[s("k"), i(1), u.clone(), p.clone()]),
        ),
        (
            "blogger_getRecentPosts",
            call(
                "blogger.getRecentPosts",
                &[s("k"), i(1), u.clone(), p.clone(), i(5)],
            ),
        ),
        (
            "mw_getPost",
            call("metaWeblog.getPost", &[i(1), u.clone(), p.clone()]),
        ),
        (
            "mw_getRecentPosts",
            call(
                "metaWeblog.getRecentPosts",
                &[i(1), u.clone(), p.clone(), i(10)],
            ),
        ),
        (
            "mw_getCategories",
            call("metaWeblog.getCategories", &[i(1), u.clone(), p.clone()]),
        ),
        (
            "mt_getRecentPostTitles",
            call(
                "mt.getRecentPostTitles",
                &[i(1), u.clone(), p.clone(), i(10)],
            ),
        ),
        (
            "mt_getCategoryList",
            call("mt.getCategoryList", &[i(1), u.clone(), p.clone()]),
        ),
        (
            "mt_getPostCategories",
            call("mt.getPostCategories", &[i(1), u.clone(), p.clone()]),
        ),
        (
            "mt_getTrackbackPings",
            call("mt.getTrackbackPings", &[i(1)]),
        ),
        (
            "getPingbacks",
            call(
                "pingback.extensions.getPingbacks",
                &[s("http://127.0.0.1:8081/?p=1")],
            ),
        ),
        (
            "getPingbacks_bad",
            call(
                "pingback.extensions.getPingbacks",
                &[s("http://example.com/nothing")],
            ),
        ),
        (
            "pingback_ping_same",
            call(
                "pingback.ping",
                &[
                    s("http://127.0.0.1:8081/?p=1"),
                    s("http://127.0.0.1:8081/?p=1"),
                ],
            ),
        ),
        (
            "pingback_ping_notarget",
            call(
                "pingback.ping",
                &[s("http://example.com/a"), s("http://example.com/b")],
            ),
        ),
        (
            "pingback_ping_offline",
            call(
                "pingback.ping",
                &[
                    s("http://example.invalid/a"),
                    s("http://127.0.0.1:8081/?p=1"),
                ],
            ),
        ),
    ];
    for (name, body) in &cases {
        both(&app, &srv, name, body, &[]);
    }
}

/// The response-time dependent parts of write responses (creation dates).
const NOW_RULES: &[(&str, &str)] = &[(
    r"<dateTime\.iso8601>\d{8}T\d{2}:\d{2}:\d{2}</dateTime\.iso8601>",
    "<dateTime.iso8601>NOW</dateTime.iso8601>",
)];

/// Create / edit / delete through every API family. Rust runs on one copy of `wp_ref`,
/// PHP on another identical copy, so ids and content evolve identically.
#[test]
fn write_calls() {
    let (db_rs, db_php) = ("rf_test_xmlrpc_write_rs", "rf_test_xmlrpc_write_php");
    let Some(app) = app(db_rs) else { return };
    if app_copy(db_php).is_none() {
        return;
    }
    let Some(srv) = PhpServer::start(db_php) else {
        return;
    };
    let [u, p] = admin();
    let au = |extra: &[String]| -> Vec<String> {
        let mut v = vec![i(1), u.clone(), p.clone()];
        v.extend_from_slice(extra);
        v
    };
    let dt = |v: &str| format!("<dateTime.iso8601>{v}</dateTime.iso8601>");
    let content = "Hello <b>bold</b> 'single' \"double\" back\\slash &amp; <!--more--> more text http://example.invalid/a.mp3";
    let cases: Vec<(&str, String)> = vec![
        (
            "newPost",
            call(
                "wp.newPost",
                &au(&[st(&[
                    ("post_title", s("XR \"Post\" it's")),
                    ("post_content", s(content)),
                    ("post_excerpt", s("An excerpt")),
                    ("post_status", s("publish")),
                    ("post_date", dt("20240102T03:04:05")),
                    ("sticky", b(true)),
                    ("post_format", s("aside")),
                    ("comment_status", s("open")),
                    (
                        "terms_names",
                        st(&[
                            ("post_tag", arr(&[s("alpha"), s("Beta Tag")])),
                            ("category", arr(&[s("Uncategorized")])),
                        ]),
                    ),
                    (
                        "custom_fields",
                        arr(&[st(&[("key", s("color")), ("value", s("blue's"))])]),
                    ),
                ])]),
            ),
        ),
        ("getPost_new", call("wp.getPost", &au(&[i(5)]))),
        (
            "editPost",
            call(
                "wp.editPost",
                &au(&[
                    i(5),
                    st(&[
                        ("post_title", s("XR edited")),
                        ("sticky", b(false)),
                        ("terms", st(&[("category", arr(&[i(1)]))])),
                        (
                            "custom_fields",
                            arr(&[st(&[("key", s("size")), ("value", s("L"))])]),
                        ),
                    ]),
                ]),
            ),
        ),
        ("getPost_edited", call("wp.getPost", &au(&[i(5)]))),
        (
            "editPost_stale",
            call(
                "wp.editPost",
                &au(&[
                    i(5),
                    st(&[
                        ("if_not_modified_since", dt("20000101T00:00:00")),
                        ("post_title", s("x")),
                    ]),
                ]),
            ),
        ),
        ("getRevisions", call("wp.getRevisions", &au(&[i(5)]))),
        (
            "getPosts_after",
            call(
                "wp.getPosts",
                &au(&[st(&[
                    ("number", i(3)),
                    ("orderby", s("ID")),
                    ("order", s("DESC")),
                ])]),
            ),
        ),
        (
            "newTerm",
            call(
                "wp.newTerm",
                &au(&[st(&[
                    ("name", s("XR Term & Co")),
                    ("taxonomy", s("category")),
                    ("description", s("Desc 'q'")),
                    ("parent", i(1)),
                ])]),
            ),
        ),
        (
            "getTerm_new",
            call("wp.getTerm", &au(&[s("category"), i(5)])),
        ),
        (
            "editTerm",
            call(
                "wp.editTerm",
                &au(&[
                    i(5),
                    st(&[
                        ("taxonomy", s("category")),
                        ("name", s("XR Term 2")),
                        ("slug", s("xr-term-2")),
                        ("parent", i(0)),
                    ]),
                ]),
            ),
        ),
        (
            "getTerms_search",
            call(
                "wp.getTerms",
                &au(&[
                    s("category"),
                    st(&[("search", s("XR")), ("hide_empty", b(false))]),
                ]),
            ),
        ),
        (
            "newTerm_dup",
            call(
                "wp.newTerm",
                &au(&[st(&[("name", s("XR Term 2")), ("taxonomy", s("category"))])]),
            ),
        ),
        (
            "deleteTerm",
            call("wp.deleteTerm", &au(&[s("category"), i(5)])),
        ),
        (
            "newCategory",
            call(
                "wp.newCategory",
                &au(&[st(&[
                    ("name", s("XR Cat")),
                    ("slug", s("")),
                    ("description", s("cd")),
                ])]),
            ),
        ),
        ("getCategories", call("wp.getCategories", &au(&[]))),
        ("deleteCategory", call("wp.deleteCategory", &au(&[i(7)]))),
        ("getTags", call("wp.getTags", &au(&[]))),
        (
            "newComment",
            call(
                "wp.newComment",
                &au(&[i(5), st(&[("content", s("Nice 'post' <em>x</em>"))])]),
            ),
        ),
        ("getComment_new", call("wp.getComment", &au(&[i(2)]))),
        (
            "editComment",
            call(
                "wp.editComment",
                &au(&[
                    i(2),
                    st(&[
                        ("status", s("hold")),
                        ("content", s("Edited")),
                        ("author", s("Ann")),
                    ]),
                ]),
            ),
        ),
        (
            "getComments",
            call(
                "wp.getComments",
                &au(&[st(&[("post_id", i(5)), ("status", s("hold"))])]),
            ),
        ),
        ("getCommentCount", call("wp.getCommentCount", &au(&[i(5)]))),
        ("deleteComment", call("wp.deleteComment", &au(&[i(2)]))),
        (
            "setOptions",
            call(
                "wp.setOptions",
                &au(&[st(&[
                    ("blog_title", s("XR \"Blog\"")),
                    ("software_version", s("1")),
                ])]),
            ),
        ),
        (
            "getOptions_after",
            call(
                "wp.getOptions",
                &au(&[arr(&[s("blog_title"), s("blog_tagline")])]),
            ),
        ),
        (
            "editProfile",
            call(
                "wp.editProfile",
                &au(&[st(&[("first_name", s("Ad'min")), ("bio", s("Bio"))])]),
            ),
        ),
        ("getProfile_after", call("wp.getProfile", &au(&[]))),
        (
            "newPage",
            call(
                "wp.newPage",
                &au(&[
                    st(&[
                        ("title", s("XR Page")),
                        ("description", s("Page body")),
                        ("wp_slug", s("xr-page")),
                        ("wp_page_order", i(3)),
                    ]),
                    b(true),
                ]),
            ),
        ),
        (
            "getPage_new",
            call("wp.getPage", &[i(1), i(8), u.clone(), p.clone()]),
        ),
        (
            "editPage",
            call(
                "wp.editPage",
                &[
                    i(1),
                    i(8),
                    u.clone(),
                    p.clone(),
                    st(&[("title", s("XR Page 2"))]),
                    b(true),
                ],
            ),
        ),
        ("getPageList", call("wp.getPageList", &au(&[]))),
        ("deletePage", call("wp.deletePage", &au(&[i(8)]))),
        (
            "mw_newPost",
            call(
                "metaWeblog.newPost",
                &[
                    i(1),
                    u.clone(),
                    p.clone(),
                    st(&[
                        ("title", s("MW post")),
                        ("description", s("MW body")),
                        ("mt_text_more", s("More")),
                        ("mt_excerpt", s("Ex")),
                        ("mt_keywords", s("k1, k2")),
                        ("categories", arr(&[s("Uncategorized")])),
                        ("mt_allow_comments", i(1)),
                        ("dateCreated", dt("20240203T04:05:06")),
                        (
                            "custom_fields",
                            arr(&[st(&[("key", s("mwkey")), ("value", s("mwval"))])]),
                        ),
                    ]),
                    b(true),
                ],
            ),
        ),
        (
            "mw_getPost",
            call("metaWeblog.getPost", &[i(11), u.clone(), p.clone()]),
        ),
        (
            "mw_editPost",
            call(
                "metaWeblog.editPost",
                &[
                    i(11),
                    u.clone(),
                    p.clone(),
                    st(&[
                        ("title", s("MW edited")),
                        ("description", s("Body 2")),
                        ("post_type", s("post")),
                    ]),
                    b(false),
                ],
            ),
        ),
        (
            "mw_getPost_edited",
            call("metaWeblog.getPost", &[i(11), u.clone(), p.clone()]),
        ),
        (
            "mt_setPostCategories",
            call(
                "mt.setPostCategories",
                &[
                    i(11),
                    u.clone(),
                    p.clone(),
                    arr(&[st(&[("categoryId", s("1"))])]),
                ],
            ),
        ),
        (
            "mt_getPostCategories",
            call("mt.getPostCategories", &[i(11), u.clone(), p.clone()]),
        ),
        (
            "mt_publishPost",
            call("mt.publishPost", &[i(11), u.clone(), p.clone()]),
        ),
        (
            "mw_getRecentPosts",
            call(
                "metaWeblog.getRecentPosts",
                &[i(1), u.clone(), p.clone(), i(3)],
            ),
        ),
        (
            "blogger_newPost",
            call(
                "blogger.newPost",
                &[
                    s("k"),
                    i(1),
                    u.clone(),
                    p.clone(),
                    s("<title>Blogger T</title><category>1</category>Blogger body"),
                    b(true),
                ],
            ),
        ),
        (
            "blogger_getPost",
            call("blogger.getPost", &[s("k"), i(14), u.clone(), p.clone()]),
        ),
        (
            "blogger_editPost",
            call(
                "blogger.editPost",
                &[
                    s("k"),
                    i(14),
                    u.clone(),
                    p.clone(),
                    s("<title>Blogger T2</title>Body 2"),
                    b(true),
                ],
            ),
        ),
        (
            "blogger_deletePost",
            call(
                "blogger.deletePost",
                &[s("k"), i(14), u.clone(), p.clone(), b(true)],
            ),
        ),
        (
            "mt_getRecentPostTitles",
            call(
                "mt.getRecentPostTitles",
                &[i(1), u.clone(), p.clone(), i(5)],
            ),
        ),
        ("deletePost", call("wp.deletePost", &au(&[i(5)]))),
        ("deletePost_again", call("wp.deletePost", &au(&[i(5)]))),
        (
            "getPosts_final",
            call("wp.getPosts", &au(&[st(&[("post_status", s("trash"))])])),
        ),
        (
            "multicall_mixed",
            call(
                "system.multicall",
                &[arr(&[
                    st(&[
                        ("methodName", s("wp.getPost")),
                        ("params", arr(&au(&[i(11), arr(&[s("post_title")])]))),
                    ]),
                    st(&[
                        ("methodName", s("wp.getPost")),
                        ("params", arr(&au(&[i(999)]))),
                    ]),
                ])],
            ),
        ),
    ];
    for (name, body) in &cases {
        both(&app, &srv, name, body, NOW_RULES);
    }
    assert_same_db(db_rs, db_php);
}

/// The outgoing side: `do_all_pings` (pingbacks, enclosures, trackbacks, ping services)
/// with external HTTP blocked (`WP_HTTP_BLOCK_EXTERNAL`) — the database effects must
/// match PHP's.
#[test]
fn outgoing_pings() {
    let (db_rs, db_php) = ("rf_test_xmlrpc_pings_rs", "rf_test_xmlrpc_pings_php");
    let Some(app) = app(db_rs) else { return };
    if app_copy(db_php).is_none() {
        return;
    }
    let Some(srv) = PhpServer::start(db_php) else {
        return;
    };
    let [u, p] = admin();
    let post = call(
        "metaWeblog.newPost",
        &[
            i(1),
            u.clone(),
            p.clone(),
            st(&[
                ("title", s("Pinging")),
                (
                    "description",
                    s(
                        "See <a href=\"http://example.invalid/target/\">this</a> and http://example.invalid/song.mp3",
                    ),
                ),
                (
                    "mt_tb_ping_urls",
                    arr(&[s("http://example.invalid/trackback/")]),
                ),
                ("mt_allow_pings", i(1)),
            ]),
            b(true),
        ],
    );
    both(&app, &srv, "pings_newPost", &post, NOW_RULES);

    // Rust: run the cron hook in a CLI context.
    let ctx = rf_core::Ctx::cli(app.clone());
    rf_core::hooks::do_action(&ctx, "do_pings", &[]);
    // PHP: the same on its copy.
    let out = std::process::Command::new("php")
        .arg("-d")
        .arg(format!("auto_prepend_file={PHP_PREPEND}"))
        .arg("-r")
        .arg(format!(
            "require '{WP_EVAL}/wp-load.php'; do_action( 'do_pings' );"
        ))
        .env("RF_WP_DB", db_php)
        .output()
        .expect("php");
    assert!(
        out.status.success(),
        "php do_pings: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let dump = |db: &str| -> Vec<String> {
        let d = rf_core::db::Db::connect(&rf_core::testing::test_config(db)).unwrap();
        let mut rows = d
            .get_col("SELECT CONCAT(post_id, '|', meta_key, '|', meta_value) FROM wp_postmeta WHERE post_id > 4 ORDER BY meta_id", ())
            .unwrap();
        rows.extend(d.get_col("SELECT CONCAT(ID, '|', post_type, '|', to_ping, '|', pinged) FROM wp_posts WHERE ID > 4 ORDER BY ID", ()).unwrap());
        rows
    };
    let (r, p) = (dump(db_rs), dump(db_php));
    assert!(!r.is_empty());
    assert_eq!(r, p);
}

/// Login with an application password (allowed for XML-RPC requests) and with a wrong
/// one; the same `_application_passwords` user meta is installed in both databases.
#[test]
fn application_password_login() {
    let (db_rs, db_php) = ("rf_test_xmlrpc_apppw_rs", "rf_test_xmlrpc_apppw_php");
    let Some(app) = app_with(db_rs, |b| {
        b.hooks.add_filter(
            "wp_is_application_passwords_available",
            "__return_true",
            10,
            |_, _, _| serde_json::json!(true),
        );
    }) else {
        return;
    };
    if app_copy(db_php).is_none() {
        return;
    }
    let prepend = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend_apppw.php");
    let Some(srv) = PhpServer::start_with(db_php, prepend) else {
        return;
    };
    let out = std::process::Command::new("php")
        .arg("-d")
        .arg(format!("auto_prepend_file={PHP_PREPEND}"))
        .arg("-r")
        .arg(format!(
            "require '{WP_EVAL}/wp-load.php'; $r = WP_Application_Passwords::create_new_application_password( 1, array( 'name' => 'xr' ) ); echo $r[0];"
        ))
        .env("RF_WP_DB", db_php)
        .output()
        .expect("php");
    let password = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert_eq!(
        password.len(),
        24,
        "app password: {password} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let copy = rf_core::db::Db::connect(&rf_core::testing::test_config(db_rs)).unwrap();
    copy.query(
        &format!(
            "INSERT INTO wp_usermeta (user_id, meta_key, meta_value) SELECT user_id, meta_key, meta_value FROM `{db_php}`.wp_usermeta WHERE meta_key = '_application_passwords'"
        ),
        (),
    )
    .unwrap();
    copy.query(
        &format!(
            "INSERT INTO wp_options (option_name, option_value, autoload) SELECT option_name, option_value, autoload FROM `{db_php}`.wp_options WHERE option_name = 'using_application_passwords'"
        ),
        (),
    )
    .unwrap();
    let chunked = password
        .as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    for (name, pw) in [
        ("apppw_plain", password.clone()),
        ("apppw_spaced", chunked),
        ("apppw_wrong", "abcd efgh ijkl mnop qrst uvwx".to_string()),
    ] {
        let body = call(
            "wp.getProfile",
            &[
                i(1),
                s("admin"),
                s(&pw),
                arr(&[s("user_id"), s("username")]),
            ],
        );
        both(&app, &srv, name, &body, &[]);
    }
}

/// `xmlrpc_enabled` → false: authenticated methods fail with 405 (also as HTTP status).
#[test]
fn xmlrpc_disabled() {
    let db = "rf_test_xmlrpc_disabled";
    let Some(app) = app_with(db, |b| {
        b.hooks
            .add_filter("xmlrpc_enabled", "__return_false", 10, |_, _, _| {
                serde_json::json!(false)
            });
    }) else {
        return;
    };
    let prepend = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/php/prepend_disabled.php"
    );
    let Some(srv) = PhpServer::start_with(db, prepend) else {
        return;
    };
    let [u, p] = admin();
    for (name, body) in [
        ("disabled_list", call("system.listMethods", &[])),
        (
            "disabled_users_blogs",
            call("wp.getUsersBlogs", &[u.clone(), p.clone()]),
        ),
        ("disabled_bad_method", call("wp.nope", &[])),
        ("disabled_parse_error", "<x".to_string()),
        (
            "disabled_pingback",
            call(
                "pingback.ping",
                &[
                    s("http://example.invalid/a"),
                    s("http://127.0.0.1:8081/?p=1"),
                ],
            ),
        ),
    ] {
        both(&app, &srv, name, &body, &[]);
    }
}

/// `wp.uploadFile` / `metaWeblog.newMediaObject` with a non-image file (no image
/// sub-sizes involved), uploads redirected to scratch directories on both sides.
#[test]
fn upload_file() {
    let (db_rs, db_php) = ("rf_test_xmlrpc_upload_rs", "rf_test_xmlrpc_upload_php");
    if app_copy(db_rs).is_none() || app_copy(db_php).is_none() {
        return;
    }
    let base = std::env::temp_dir().join(format!("rf-xmlrpc-uploads-{}", std::process::id()));
    for (db, side) in [(db_rs, "rs"), (db_php, "php")] {
        let dir = base.join(side);
        std::fs::create_dir_all(&dir).unwrap();
        let d = rf_core::db::Db::connect(&rf_core::testing::test_config(db)).unwrap();
        d.query(
            "UPDATE wp_options SET option_value = ? WHERE option_name = 'upload_path'",
            (dir.to_string_lossy().into_owned(),),
        )
        .unwrap();
        d.query("UPDATE wp_options SET option_value = 'http://127.0.0.1:8081/xr-uploads' WHERE option_name = 'upload_url_path'", ()).unwrap();
    }
    let Some(app) = app_on(db_rs) else { return };
    let Some(srv) = PhpServer::start(db_php) else {
        return;
    };
    let [u, p] = admin();
    let file = |name: &str, bits: &str| {
        st(&[
            ("name", s(name)),
            ("type", s("text/plain")),
            ("bits", format!("<base64>{bits}</base64>")),
            ("overwrite", b(false)),
        ])
    };
    let cases = [
        (
            "upload_txt",
            call(
                "wp.uploadFile",
                &[
                    i(1),
                    u.clone(),
                    p.clone(),
                    file("notes.txt", "aGVsbG8gd29ybGQK"),
                ],
            ),
        ),
        (
            "upload_txt_again",
            call(
                "metaWeblog.newMediaObject",
                &[
                    i(1),
                    u.clone(),
                    p.clone(),
                    file("notes.txt", "c2Vjb25kCg=="),
                ],
            ),
        ),
        (
            "upload_bad_ext",
            call(
                "wp.uploadFile",
                &[i(1), u.clone(), p.clone(), file("evil.php", "PD9waHAK")],
            ),
        ),
        (
            "media_item",
            call("wp.getMediaItem", &[i(1), u.clone(), p.clone(), i(5)]),
        ),
        (
            "media_library",
            call(
                "wp.getMediaLibrary",
                &[i(1), u.clone(), p.clone(), st(&[("mime_type", s("text"))])],
            ),
        ),
    ];
    let mut result = Ok(());
    for (name, body) in &cases {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            both(&app, &srv, name, body, NOW_RULES)
        }));
        if let Err(e) = r {
            result = Err(e);
            break;
        }
    }
    let rs_files: Vec<_> = walk(&base.join("rs"));
    let php_files: Vec<_> = walk(&base.join("php"));
    let _ = std::fs::remove_dir_all(&base);
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
    assert_eq!(rs_files, php_files);
    assert_eq!(rs_files.len(), 2, "{rs_files:?}");
}

/// Relative paths + contents of every file under `dir`.
fn walk(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((
                    p.strip_prefix(dir).unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&p).unwrap_or_default(),
                ));
            }
        }
    }
    out.sort();
    out
}
