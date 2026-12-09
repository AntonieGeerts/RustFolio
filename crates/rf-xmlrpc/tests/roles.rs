//! Differential tests on a richer fixture (users of every role, drafts, private/future
//! posts, pending/spam/ping comments, term meta, sticky/format posts): permission faults,
//! filters and optional arguments of the API methods. Rust and PHP run on two identical
//! copies of `wp_ref` prepared by `tests/php/setup_roles.php`.

#[allow(unused_imports)]
use rustfolio::{bootstrap, dispatch, glue};
mod common;

use common::*;

const SETUP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/setup_roles.php");

/// Run the fixture through the reference WordPress on `db`.
fn fixture(db: &str) -> bool {
    let out = std::process::Command::new("/var/www/wprust/reference/wp-php")
        .arg(format!("require '{SETUP}';"))
        .env("RF_WP_DB", db)
        .output();
    match out {
        Ok(o) if String::from_utf8_lossy(&o.stdout).ends_with("ok") => true,
        Ok(o) => panic!(
            "fixture failed: {} {}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ),
        Err(_) => false,
    }
}

/// Both copies with the fixture, the Rust app and the PHP server; `None` = skip.
fn setup(name: &str) -> Option<(std::sync::Arc<rf_core::App>, PhpServer)> {
    let (db_rs, db_php) = (
        format!("rf_test_xmlrpc_{name}_rs"),
        format!("rf_test_xmlrpc_{name}_php"),
    );
    app_copy(&db_rs)?;
    app_copy(&db_php)?;
    if !php_available() || !fixture(&db_rs) || !fixture(&db_php) {
        return None;
    }
    let app = app_on(&db_rs)?;
    let srv = PhpServer::start(&db_php)?;
    Some((app, srv))
}

fn check(app: &std::sync::Arc<rf_core::App>, srv: &PhpServer, cases: &[(&str, String)], rules: &[(&str, &str)]) {
    let mut failures = Vec::new();
    for (name, body) in cases {
        let r = normalize(rust(app, "POST", "", body), rules);
        let p = normalize(php(&srv.base, "POST", "", body), rules);
        if std::env::var_os("RF_XMLRPC_DUMP").is_some() {
            let dir = std::env::temp_dir().join("rf-xmlrpc-dump");
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join(format!("{name}.xml")), &r.body);
        }
        if r != p {
            let res = std::panic::catch_unwind(|| assert_same(name, &r, &p));
            if let Err(e) = res {
                let msg = e
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_else(|| name.to_string());
                failures.push(msg);
            }
        }
    }
    assert!(failures.is_empty(), "{} mismatches:\n{}", failures.len(), failures.join("\n"));
}

const NOW_RULES: &[(&str, &str)] = &[(
    r"<dateTime\.iso8601>\d{8}T\d{2}:\d{2}:\d{2}</dateTime\.iso8601>",
    "<dateTime.iso8601>NOW</dateTime.iso8601>",
)];

fn cred(user: &str) -> [String; 2] {
    let pass = if user == "admin" { "admin" } else { "pass" };
    [s(user), s(pass)]
}

fn au(user: &str, extra: &[String]) -> Vec<String> {
    let [u, p] = cred(user);
    let mut v = vec![i(1), u, p];
    v.extend_from_slice(extra);
    v
}

/// Read calls as every role (no writes).
#[test]
fn role_reads() {
    let Some((app, srv)) = setup("rreads") else { return };
    let mut cases: Vec<(String, String)> = Vec::new();
    for user in ["admin", "editor_u", "author_u", "contrib_u", "sub_u"] {
        let c = |m: &str, extra: &[String]| call(m, &au(user, extra));
        let [u, p] = cred(user);
        let list: Vec<(&str, String)> = vec![
            ("getUsersBlogs", call("wp.getUsersBlogs", &[u.clone(), p.clone()])),
            ("getPost5", c("wp.getPost", &[i(5)])),
            ("getPost6", c("wp.getPost", &[i(6)])),
            ("getPost6_fields", c("wp.getPost", &[i(6), arr(&[s("post"), s("terms"), s("custom_fields"), s("enclosure")])])),
            ("getPost8", c("wp.getPost", &[i(8)])),
            ("getPost9", c("wp.getPost", &[i(9)])),
            ("getPosts", c("wp.getPosts", &[])),
            ("getPosts_any", c("wp.getPosts", &[st(&[("post_status", s("any")), ("number", i(20))])])),
            ("getPosts_page", c("wp.getPosts", &[st(&[("post_type", s("page")), ("orderby", s("title")), ("order", s("ASC"))])])),
            ("getPosts_s", c("wp.getPosts", &[st(&[("s", s("Author")), ("number", i(1)), ("offset", i(1))])])),
            ("getPosts_fields", c("wp.getPosts", &[st(&[("post_status", s("draft"))]), arr(&[s("post_title"), s("post_status")])])),
            ("getTerms_filter", c("wp.getTerms", &[s("category"), st(&[("hide_empty", b(true))])])),
            ("getTerms_search", c("wp.getTerms", &[s("post_tag"), st(&[("search", s("a")), ("number", i(2)), ("orderby", s("name")), ("order", s("DESC"))])])),
            ("getTerm_meta", c("wp.getTerm", &[s("category"), i(5)])),
            ("getTerm_bad", c("wp.getTerm", &[s("category"), i(999)])),
            ("getTaxonomy_bad", c("wp.getTaxonomy", &[s("nope")])),
            ("getTaxonomies_filter", c("wp.getTaxonomies", &[st(&[("public", b(true))]), arr(&[s("labels"), s("cap")])])),
            ("getUser2", c("wp.getUser", &[i(2)])),
            ("getUser3_fields", c("wp.getUser", &[i(3), arr(&[s("basic"), s("all")])])),
            ("getUser_bad", c("wp.getUser", &[i(99)])),
            ("getUsers", c("wp.getUsers", &[])),
            ("getUsers_role", c("wp.getUsers", &[st(&[("role", s("author"))])])),
            ("getUsers_badrole", c("wp.getUsers", &[st(&[("role", s("nope"))])])),
            ("getUsers_who", c("wp.getUsers", &[st(&[("who", s("authors")), ("orderby", s("display_name")), ("number", i(3))])])),
            ("getProfile", c("wp.getProfile", &[])),
            ("getPage9", call("wp.getPage", &[i(1), i(9), u.clone(), p.clone()])),
            ("getPage_bad", call("wp.getPage", &[i(1), i(6), u.clone(), p.clone()])),
            ("getPages", c("wp.getPages", &[i(2)])),
            ("getPageList", c("wp.getPageList", &[])),
            ("getAuthors", c("wp.getAuthors", &[])),
            ("getTags", c("wp.getTags", &[])),
            ("getCategories", c("wp.getCategories", &[])),
            ("suggestCategories", c("wp.suggestCategories", &[s("c")])),
            ("getComment1", c("wp.getComment", &[i(2)])),
            ("getComment_bad", c("wp.getComment", &[i(99)])),
            ("getComments", c("wp.getComments", &[])),
            ("getComments_hold", c("wp.getComments", &[st(&[("status", s("hold"))])])),
            ("getComments_spam", c("wp.getComments", &[st(&[("status", s("spam")), ("post_id", i(6))])])),
            ("getComments_number", c("wp.getComments", &[st(&[("number", i(2)), ("offset", i(1))])])),
            ("getComments_type", c("wp.getComments", &[st(&[("comment_type", s("pingback"))])])),
            ("getCommentCount", c("wp.getCommentCount", &[i(6)])),
            ("getCommentCount_all", c("wp.getCommentCount", &[])),
            ("getCommentStatusList", c("wp.getCommentStatusList", &[])),
            ("getPostStatusList", c("wp.getPostStatusList", &[])),
            ("getPageStatusList", c("wp.getPageStatusList", &[])),
            ("getOptions", c("wp.getOptions", &[])),
            ("getOptions_some", c("wp.getOptions", &[arr(&[s("blog_title"), s("nope"), s("software_version")])])),
            ("getMediaLibrary", c("wp.getMediaLibrary", &[st(&[("parent_id", i(6))])])),
            ("getMediaItem_bad", c("wp.getMediaItem", &[i(6)])),
            ("getPostFormats", c("wp.getPostFormats", &[])),
            ("getPostType_page", c("wp.getPostType", &[s("page"), arr(&[s("labels"), s("cap"), s("menu"), s("taxonomies")])])),
            ("getPostType_bad", c("wp.getPostType", &[s("nope")])),
            ("getPostTypes_filter", c("wp.getPostTypes", &[st(&[("hierarchical", b(true))]), arr(&[s("labels")])])),
            ("getRevisions6", c("wp.getRevisions", &[i(6)])),
            ("restoreRevision_bad", c("wp.restoreRevision", &[i(6)])),
            ("blogger_getRecentPosts", call("blogger.getRecentPosts", &[s("k"), i(1), u.clone(), p.clone(), i(3)])),
            ("blogger_getPost6", call("blogger.getPost", &[s("k"), i(6), u.clone(), p.clone()])),
            ("blogger_getPost5", call("blogger.getPost", &[s("k"), i(5), u.clone(), p.clone()])),
            ("blogger_getUserInfo", call("blogger.getUserInfo", &[s("k"), u.clone(), p.clone()])),
            ("mw_getPost6", call("metaWeblog.getPost", &[i(6), u.clone(), p.clone()])),
            ("mw_getPost9", call("metaWeblog.getPost", &[i(9), u.clone(), p.clone()])),
            ("mw_getPost5", call("metaWeblog.getPost", &[i(5), u.clone(), p.clone()])),
            ("mw_getRecentPosts", call("metaWeblog.getRecentPosts", &[i(1), u.clone(), p.clone(), i(10)])),
            ("mw_getCategories", call("metaWeblog.getCategories", &[i(1), u.clone(), p.clone()])),
            ("mt_getCategoryList", call("mt.getCategoryList", &[i(1), u.clone(), p.clone()])),
            ("mt_getPostCategories6", call("mt.getPostCategories", &[i(6), u.clone(), p.clone()])),
            ("mt_getPostCategories5", call("mt.getPostCategories", &[i(5), u.clone(), p.clone()])),
            ("mt_getRecentPostTitles", call("mt.getRecentPostTitles", &[i(1), u.clone(), p.clone(), i(5)])),
            ("mt_getTrackbackPings6", call("mt.getTrackbackPings", &[i(6)])),
            ("mt_getTrackbackPings_bad", call("mt.getTrackbackPings", &[i(99)])),
            ("getPingbacks6", call("pingback.extensions.getPingbacks", &[s("http://127.0.0.1:8081/?p=6")])),
            ("getPingbacks5", call("pingback.extensions.getPingbacks", &[s("http://127.0.0.1:8081/?p=5")])),
        ];
        for (n, body) in list {
            cases.push((format!("{user}_{n}"), body));
        }
    }
    let cases: Vec<(&str, String)> = cases.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    check(&app, &srv, &cases, &[]);
}

fn dt(v: &str) -> String {
    format!("<dateTime.iso8601>{v}</dateTime.iso8601>")
}

/// Writes as the lower roles (permission faults and the allowed paths) and the optional
/// arguments of the write methods.
#[test]
fn role_writes() {
    let Some((app, srv)) = setup("rwrites") else { return };
    let c = |user: &str, m: &str, extra: &[String]| call(m, &au(user, extra));
    let bl = |user: &str, m: &str, extra: &[String]| {
        let [u, p] = cred(user);
        let mut v = vec![s("k")];
        v.extend_from_slice(extra);
        v.push(u);
        v.push(p);
        call(m, &v)
    };
    let mw = |user: &str, m: &str, id: i64, extra: &[String]| {
        let [u, p] = cred(user);
        let mut v = vec![i(id), u, p];
        v.extend_from_slice(extra);
        call(m, &v)
    };
    let cases: Vec<(&str, String)> = vec![
        // wp.newPost
        ("contrib_publish", c("contrib_u", "wp.newPost", &[st(&[("post_title", s("C")), ("post_status", s("publish"))])])),
        ("contrib_pending", c("contrib_u", "wp.newPost", &[st(&[("post_title", s("C pending")), ("post_status", s("pending")), ("post_date", dt("20240401T00:00:00"))])])),
        ("contrib_sticky", c("contrib_u", "wp.newPost", &[st(&[("post_title", s("C")), ("sticky", b(true))])])),
        ("author_other_author", c("author_u", "wp.newPost", &[st(&[("post_title", s("A")), ("post_author", i(2))])])),
        ("author_private", c("author_u", "wp.newPost", &[st(&[("post_title", s("A")), ("post_status", s("private"))])])),
        ("sub_newPost", c("sub_u", "wp.newPost", &[st(&[("post_title", s("S"))])])),
        ("author_bad_type", c("author_u", "wp.newPost", &[st(&[("post_type", s("nope"))])])),
        ("author_page", c("author_u", "wp.newPost", &[st(&[("post_type", s("page")), ("post_title", s("P"))])])),
        ("editor_page_sticky", c("editor_u", "wp.newPost", &[st(&[("post_type", s("page")), ("post_title", s("P")), ("sticky", b(true))])])),
        ("author_bad_format", c("author_u", "wp.newPost", &[st(&[("post_title", s("F")), ("post_format", s("nope")), ("post_date", dt("20240402T00:00:00"))])])),
        ("author_bad_thumb", c("author_u", "wp.newPost", &[st(&[("post_title", s("T")), ("post_thumbnail", i(6))])])),
        ("author_terms_noassign", c("author_u", "wp.newPost", &[st(&[("post_title", s("T")), ("terms", st(&[("category", arr(&[i(999)]))]))])])),
        ("author_terms_badtax", c("author_u", "wp.newPost", &[st(&[("post_title", s("T")), ("terms", st(&[("nope", arr(&[i(1)]))]))])])),
        ("author_terms_names_newcat", c("author_u", "wp.newPost", &[st(&[("post_title", s("T")), ("terms_names", st(&[("category", arr(&[s("Brand new")]))]))])])),
        ("editor_full", c("editor_u", "wp.newPost", &[st(&[
            ("post_title", s("Full")),
            ("post_content", s("Body")),
            ("post_status", s("publish")),
            ("post_date_gmt", dt("20240403T05:06:07")),
            ("post_format", s("gallery")),
            ("post_password", s("pw")),
            ("post_name", s("full slug")),
            ("comment_status", s("closed")),
            ("ping_status", s("closed")),
            ("post_parent", i(0)),
            ("terms", st(&[("category", arr(&[i(5)])), ("post_tag", arr(&[i(3)]))])),
            ("terms_names", st(&[("post_tag", arr(&[s("gamma"), s("alpha")]))])),
            ("custom_fields", arr(&[st(&[("key", s("k1")), ("value", s("v'1"))]), st(&[("key", s("_prot")), ("value", s("x"))])])),
            ("enclosure", st(&[("url", s("http://example.invalid/b.mp3")), ("length", i(99)), ("type", s("audio/mpeg"))])),
        ])])),
        ("getPost_full", c("editor_u", "wp.getPost", &[i(25)])),
        ("author_getPost_full", c("author_u", "wp.getPost", &[i(25)])),
        // wp.editPost
        ("author_edit_others", c("author_u", "wp.editPost", &[i(7), st(&[("post_title", s("X"))])])),
        ("author_edit_own", c("author_u", "wp.editPost", &[i(6), st(&[("post_title", s("Author pub edited")), ("sticky", b(false)), ("custom_fields", arr(&[st(&[("id", i(5)), ("key", s("color")), ("value", s("blue"))])]))])])),
        ("author_edit_own_ok", c("author_u", "wp.editPost", &[i(6), st(&[("post_title", s("Author pub edited")), ("post_excerpt", s("New excerpt")), ("terms_names", st(&[("post_tag", arr(&[s("alpha"), s("Zeta")]))])), ("custom_fields", arr(&[st(&[("id", i(5)), ("key", s("color")), ("value", s("blue"))]), st(&[("id", i(6))]), st(&[("key", s("added")), ("value", s("v"))])])), ("enclosure", st(&[("url", s("http://example.invalid/a.mp3")), ("length", i(1)), ("type", s("audio/mpeg"))]))])])),
        ("author_edit_conflict", c("author_u", "wp.editPost", &[i(6), st(&[("post_title", s("Y")), ("if_not_modified_since", dt("20000101T00:00:00"))])])),
        ("author_edit_missing", c("author_u", "wp.editPost", &[i(999), st(&[("post_title", s("Y"))])])),
        ("author_edit_type", c("author_u", "wp.editPost", &[i(6), st(&[("post_type", s("page"))])])),
        ("contrib_edit_own_pending", c("contrib_u", "wp.editPost", &[i(10), st(&[("post_content", s("more"))])])),
        ("getPost6_after", c("admin", "wp.getPost", &[i(6)])),
        // wp.deletePost
        ("contrib_delete_other", c("contrib_u", "wp.deletePost", &[i(6)])),
        ("author_delete_missing", c("author_u", "wp.deletePost", &[i(999)])),
        ("author_delete_draft", c("author_u", "wp.deletePost", &[i(5)])),
        // terms
        ("author_newTerm", c("author_u", "wp.newTerm", &[st(&[("taxonomy", s("category")), ("name", s("N"))])])),
        ("editor_newTerm_badparent", c("editor_u", "wp.newTerm", &[st(&[("taxonomy", s("category")), ("name", s("N")), ("parent", i(999))])])),
        ("editor_newTerm_tagparent", c("editor_u", "wp.newTerm", &[st(&[("taxonomy", s("post_tag")), ("name", s("N")), ("parent", i(3))])])),
        ("editor_newTerm_empty", c("editor_u", "wp.newTerm", &[st(&[("taxonomy", s("category")), ("name", s(""))])])),
        ("editor_newTerm_dup", c("editor_u", "wp.newTerm", &[st(&[("taxonomy", s("category")), ("name", s("Child cat")), ("parent", i(1))])])),
        ("editor_newTerm_meta", c("editor_u", "wp.newTerm", &[st(&[("taxonomy", s("post_tag")), ("name", s("Meta tag")), ("slug", s("mt")), ("description", s("<i>d</i>")), ("custom_fields", arr(&[st(&[("key", s("a")), ("value", s("b"))])]))])])),
        ("editor_editTerm_self_parent", c("editor_u", "wp.editTerm", &[i(5), st(&[("taxonomy", s("category")), ("parent", i(5))])])),
        ("editor_editTerm_missing", c("editor_u", "wp.editTerm", &[i(999), st(&[("taxonomy", s("category"))])])),
        ("editor_editTerm_wrongtax", c("editor_u", "wp.editTerm", &[i(5), st(&[("taxonomy", s("post_tag")), ("name", s("x"))])])),
        ("editor_editTerm_meta", c("editor_u", "wp.editTerm", &[i(5), st(&[("taxonomy", s("category")), ("name", s("Child cat 2")), ("custom_fields", arr(&[st(&[("id", i(1)), ("key", s("tm")), ("value", s("v2"))])]))])])),
        ("editor_getTerm4", c("editor_u", "wp.getTerm", &[s("category"), i(5)])),
        ("editor_getTerm_tag", c("editor_u", "wp.getTerm", &[s("post_tag"), i(2)])),
        ("author_deleteTerm", c("author_u", "wp.deleteTerm", &[s("category"), i(5)])),
        ("editor_deleteTerm_wrongtax", c("editor_u", "wp.deleteTerm", &[s("post_tag"), i(5)])),
        ("editor_deleteTerm_tag", c("editor_u", "wp.deleteTerm", &[s("post_tag"), i(6)])),
        ("editor_deleteTerm_missing", c("editor_u", "wp.deleteTerm", &[s("category"), i(999)])),
        ("author_newCategory", c("author_u", "wp.newCategory", &[st(&[("name", s("NC"))])])),
        ("editor_newCategory_dup", c("editor_u", "wp.newCategory", &[st(&[("name", s("Uncategorized"))])])),
        ("editor_newCategory_full", c("editor_u", "wp.newCategory", &[st(&[("name", s("NC2")), ("slug", s("nc-two")), ("parent_id", i(1)), ("description", s("D"))])])),
        ("author_deleteCategory", c("author_u", "wp.deleteCategory", &[i(1)])),
        // comments
        ("sub_newComment", c("sub_u", "wp.newComment", &[i(6), st(&[("content", s("Sub says"))])])),
        ("sub_newComment_closed", c("sub_u", "wp.newComment", &[i(9), st(&[("content", s("closed"))])])),
        ("sub_newComment_empty", c("sub_u", "wp.newComment", &[i(6), st(&[("content", s(""))])])),
        ("sub_newComment_missing", c("sub_u", "wp.newComment", &[i(999), st(&[("content", s("x"))])])),
        ("sub_newComment_draft", c("sub_u", "wp.newComment", &[i(5), st(&[("content", s("x"))])])),
        ("anon_newComment", call("wp.newComment", &[i(1), s(""), s(""), i(6), st(&[("content", s("anon")), ("author", s("Anon")), ("author_email", s("a@example.com"))])])),
        ("sub_editComment", c("sub_u", "wp.editComment", &[i(6), st(&[("content", s("edited"))])])),
        ("sub_deleteComment", c("sub_u", "wp.deleteComment", &[i(1)])),
        ("editor_editComment", c("editor_u", "wp.editComment", &[i(1), st(&[("status", s("hold")), ("content", s("Edited by editor")), ("author", s("Bobby")), ("author_url", s("http://bobby.example")), ("author_email", s("bobby@example.com")), ("date_created_gmt", dt("20240210T00:00:00"))])])),
        ("editor_editComment_badstatus", c("editor_u", "wp.editComment", &[i(1), st(&[("status", s("nope"))])])),
        ("editor_editComment_missing", c("editor_u", "wp.editComment", &[i(999), st(&[("status", s("hold"))])])),
        ("editor_getComment1", c("editor_u", "wp.getComment", &[i(1)])),
        ("author_getComments", c("author_u", "wp.getComments", &[st(&[("post_id", i(6)), ("status", s("approve"))])])),
        ("editor_deleteComment_missing", c("editor_u", "wp.deleteComment", &[i(999)])),
        ("editor_deleteComment", c("editor_u", "wp.deleteComment", &[i(2)])),
        // options / profile
        ("editor_setOptions", c("editor_u", "wp.setOptions", &[st(&[("blog_title", s("x"))])])),
        ("admin_setOptions_ro", c("admin", "wp.setOptions", &[st(&[("software_version", s("1")), ("blog_tagline", s("New <b>tag</b> 'line'")), ("time_zone", s("2"))])])),
        ("sub_editProfile", c("sub_u", "wp.editProfile", &[st(&[("first_name", s("Sub")), ("last_name", s("Scriber")), ("url", s("http://sub.example")), ("display_name", s("Subby")), ("nickname", s("subn")), ("nicename", s("sub-nice")), ("bio", s("New bio"))])])),
        ("sub_getProfile", c("sub_u", "wp.getProfile", &[arr(&[s("basic"), s("all")])])),
        // pages
        ("contrib_newPage", call("wp.newPage", &[i(1), s("contrib_u"), s("pass"), st(&[("title", s("CP"))]), b(true)])),
        ("author_deletePage", call("wp.deletePage", &[i(1), s("author_u"), s("pass"), i(9)])),
        ("editor_editPage", call("wp.editPage", &[i(1), i(9), s("editor_u"), s("pass"), st(&[("title", s("Child page edited")), ("wp_page_order", i(7)), ("wp_page_template", s("page-no-title"))]), b(true)])),
        ("editor_editPage_notpage", call("wp.editPage", &[i(1), i(6), s("editor_u"), s("pass"), st(&[("title", s("x"))]), b(true)])),
        ("editor_getPage9", call("wp.getPage", &[i(1), i(9), s("editor_u"), s("pass")])),
        // legacy
        ("contrib_blogger_newPost_publish", bl("contrib_u", "blogger.newPost", &[i(1)]).replace("</params>", "<param><value><boolean>1</boolean></value></param></params>").replace("<param><value><string>contrib_u", "<param><value><string><title>BT</title>x</string></value></param><param><value><string>contrib_u")),
        ("author_blogger_editPost_other", call("blogger.editPost", &[s("k"), i(7), s("author_u"), s("pass"), s("<title>t</title>c"), b(true)])),
        ("author_blogger_deletePost_other", call("blogger.deletePost", &[s("k"), i(7), s("author_u"), s("pass")])),
        ("sub_blogger_getRecentPosts", call("blogger.getRecentPosts", &[s("k"), i(1), s("sub_u"), s("pass"), i(5)])),
        ("contrib_mw_newPost_publish", mw("contrib_u", "metaWeblog.newPost", 1, &[st(&[("title", s("MW"))]), b(true)])),
        ("author_mw_newPost_full", mw("author_u", "metaWeblog.newPost", 1, &[st(&[
            ("title", s("MW full")),
            ("description", s("Main")),
            ("mt_text_more", s("More")),
            ("mt_excerpt", s("Ex")),
            ("mt_keywords", s("k1, k2")),
            ("categories", arr(&[s("Uncategorized"), s("Nope")])),
            ("mt_allow_comments", s("closed")),
            ("mt_allow_pings", i(0)),
            ("wp_slug", s("mw-full")),
            ("wp_password", s("pw")),
            ("dateCreated", dt("20240405T01:02:03")),
            ("post_type", s("post")),
            ("wp_post_format", s("link")),
            ("custom_fields", arr(&[st(&[("key", s("ck")), ("value", s("cv"))])])),
            ("enclosure", st(&[("url", s("http://example.invalid/c.mp3")), ("length", i(5)), ("type", s("audio/mpeg"))])),
        ]), b(false)])),
        ("author_mw_getPost_full", mw("author_u", "metaWeblog.getPost", 31, &[])),
        ("author_wp_getPost_mwfull", c("author_u", "wp.getPost", &[i(31), arr(&[s("post"), s("terms"), s("custom_fields"), s("enclosure")])])),
        ("author_mt_getPostCategories_full", mw("author_u", "mt.getPostCategories", 31, &[])),
        ("author_mw_newPost_page", mw("author_u", "metaWeblog.newPost", 1, &[st(&[("title", s("MWP")), ("post_type", s("page")), ("wp_page_parent_id", i(2)), ("wp_page_order", i(5))]), b(true)])),
        ("author_mw_newPost_badtype", mw("author_u", "metaWeblog.newPost", 1, &[st(&[("title", s("MWP")), ("post_type", s("nope"))]), b(true)])),
        ("author_mw_editPost_other", mw("author_u", "metaWeblog.editPost", 7, &[st(&[("title", s("x"))]), b(true)])),
        ("author_mw_editPost_own", mw("author_u", "metaWeblog.editPost", 6, &[st(&[("title", s("MW edited")), ("mt_keywords", s("")), ("categories", arr(&[s("Uncategorized")])), ("mt_allow_comments", i(2)), ("wp_author_id", i(3)), ("dateCreated", dt("20240406T00:00:00"))]), b(true)])),
        ("author_mw_getPost6", mw("author_u", "metaWeblog.getPost", 6, &[])),
        ("contrib_mt_publishPost", mw("contrib_u", "mt.publishPost", 10, &[])),
        ("author_mt_setPostCategories_other", mw("author_u", "mt.setPostCategories", 7, &[arr(&[st(&[("categoryId", s("1"))])])])),
        ("author_mt_setPostCategories", mw("author_u", "mt.setPostCategories", 6, &[arr(&[st(&[("categoryId", s("1"))]), st(&[("categoryId", s("3"))])])])),
        ("author_mt_getPostCategories", mw("author_u", "mt.getPostCategories", 6, &[])),
        // media
        ("sub_uploadFile", c("sub_u", "wp.uploadFile", &[st(&[("name", s("a.txt")), ("type", s("text/plain")), ("bits", "<base64>aGVsbG8=</base64>".into())])])),
        ("author_uploadFile_badtype", c("author_u", "wp.uploadFile", &[st(&[("name", s("a.exe")), ("type", s("application/x-msdownload")), ("bits", "<base64>aGVsbG8=</base64>".into())])])),
        // revisions
        ("author_getRevisions6", c("author_u", "wp.getRevisions", &[i(6)])),
        ("author_getRevisions7", c("author_u", "wp.getRevisions", &[i(7)])),
        ("author_restoreRevision_bad", c("author_u", "wp.restoreRevision", &[i(9999)])),
        ("author_restoreRevision_notrev", c("author_u", "wp.restoreRevision", &[i(6)])),
        ("author_restoreRevision_ok", c("author_u", "wp.restoreRevision", &[i(27)])),
        ("author_getPost6_restored", c("author_u", "wp.getPost", &[i(6), arr(&[s("post")])])),
        ("contrib_restoreRevision", c("contrib_u", "wp.restoreRevision", &[i(33)])),
        ("author_getRevisions6_after", c("author_u", "wp.getRevisions", &[i(6), arr(&[s("post_title"), s("post_date")])])),
        ("admin_getRevisions9", c("admin", "wp.getRevisions", &[i(9)])),
    ];
    check(&app, &srv, &cases, NOW_RULES);
    assert_same_db("rf_test_xmlrpc_rwrites_rs", "rf_test_xmlrpc_rwrites_php");
}

/// `pingback.ping` success path: the source is the pristine reference home page
/// (http://127.0.0.1:8081/, same host and port as the copies' home, so
/// `wp_http_validate_url()` lets it through), which links to `?p=1`. Read-only on wp_ref.
#[test]
fn pingback_success() {
    if std::net::TcpStream::connect_timeout(
        &"127.0.0.1:8081".parse().unwrap(),
        std::time::Duration::from_millis(300),
    )
    .is_err()
    {
        eprintln!("SKIP: reference WordPress on :8081 not running");
        return;
    }
    let Some((app, srv)) = setup("pbok") else { return };
    let src = "http://127.0.0.1:8081/";
    let cases: Vec<(&str, String)> = vec![
        ("pb_ok", call("pingback.ping", &[s(src), s("http://127.0.0.1:8081/?p=1")])),
        ("pb_dup", call("pingback.ping", &[s(src), s("http://127.0.0.1:8081/?p=1")])),
        ("pb_nolink", call("pingback.ping", &[s(src), s("http://127.0.0.1:8081/?p=6")])),
        ("pb_closed", call("pingback.ping", &[s(src), s("http://127.0.0.1:8081/?page_id=9")])),
        ("pb_getPingbacks", call("pingback.extensions.getPingbacks", &[s("http://127.0.0.1:8081/?p=1")])),
        ("pb_comments", call("wp.getComments", &au("admin", &[st(&[("post_id", i(1))])]))),
    ];
    check(&app, &srv, &cases, NOW_RULES);    assert_same_db("rf_test_xmlrpc_pbok_rs", "rf_test_xmlrpc_pbok_php");
}

/// IXR value round trip (parser + encoder) through a plugin method (`xmlrpc_methods` +
/// [`rf_xmlrpc::XmlrpcFunctions`]) that returns its arguments.
#[test]
fn ixr_echo() {
    let db = "rf_test_xmlrpc_echo";
    let Some(app) = app_with(db, |b| {
        b.registry::<rf_xmlrpc::XmlrpcFunctions>()
            .add("rf_echo", std::sync::Arc::new(|_, _, args| Ok(args)));
        b.hooks.add_filter("xmlrpc_methods", "rf_echo_methods", 10, |_, mut v, _| {
            if let Some(m) = v.as_object_mut() {
                m.insert("rf.echo".into(), serde_json::json!("rf_echo"));
            }
            v
        });
    }) else {
        return;
    };
    let prepend = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/php/prepend_echo.php");
    let Some(srv) = PhpServer::start_with(db, prepend) else { return };
    let raw = |params: &str| format!("<?xml version=\"1.0\"?><methodCall><methodName>rf.echo</methodName><params>{params}</params></methodCall>");
    let p = |v: &str| format!("<param><value>{v}</value></param>");
    let cases: Vec<(&str, String)> = vec![
        ("one_string", call("rf.echo", &[s("a & b < c > d \" ' é ☃")])),
        ("two", call("rf.echo", &[s("x"), i(-5)])),
        ("none", raw("")),
        ("no_params", "<?xml version=\"1.0\"?><methodCall><methodName>rf.echo</methodName></methodCall>".into()),
        ("untyped", raw(&p("  plain text  "))),
        ("empty_value", raw("<param><value></value></param><param><value/></param>")),
        ("empty_string", raw(&p("<string></string>"))),
        ("ints", raw(&[p("<int>+7</int>"), p("<i4>-0</i4>"), p("<int> 12 </int>"), p("<int>abc</int>"), p("<int>2147483648</int>"), p("<int>99999999999999999999</int>"), p("<i8>5</i8>")].concat())),
        ("doubles", raw(&[p("<double>1.5</double>"), p("<double>-0.0</double>"), p("<double>1e3</double>"), p("<double>x</double>"), p("<double>3</double>"), p("<double>0.1</double>"), p("<double>123456789012345678</double>")].concat())),
        ("booleans", raw(&[p("<boolean>1</boolean>"), p("<boolean>0</boolean>"), p("<boolean>true</boolean>"), p("<boolean> 1</boolean>")].concat())),
        ("dates", raw(&[p("<dateTime.iso8601>20240102T03:04:05</dateTime.iso8601>"), p("<dateTime.iso8601>2024-01-02T03:04:05Z</dateTime.iso8601>"), p("<dateTime.iso8601>bogus</dateTime.iso8601>"), p("<dateTime.iso8601>20240102T03:04:05+0200</dateTime.iso8601>")].concat())),
        ("base64", raw(&[p("<base64>aGVsbG8gd29ybGQ=</base64>"), p("<base64>\n aGVs\n bG8=\n</base64>"), p("<base64>!!!</base64>"), p("<base64>/w==</base64>")].concat())),
        ("struct", raw(&p("<struct><member><name>a</name><value><int>1</int></value></member><member><name>b</name><value><array><data><value>x</value><value><struct></struct></value></data></array></value></member><member><name>a</name><value>dup</value></member><member><name>0</name><value>zero</value></member><member><name></name><value>empty</value></member></struct>"))),
        ("array_nested", raw(&p("<array><data><value><array><data/></array></value><value><array><data><value><int>1</int></value></data></array></value></data></array>"))),
        ("numeric_keys", raw(&p("<struct><member><name>1</name><value>a</value></member><member><name>0</name><value>b</value></member></struct>"))),
        ("list_struct", raw(&p("<struct><member><name>0</name><value>a</value></member><member><name>1</name><value>b</value></member></struct>"))),
        ("cdata", raw(&p("<string><![CDATA[<b>x</b> & y]]></string>"))),
        ("entities", raw(&p("<string>&#233;&#x263A;&amp;amp;&lt;&apos;&quot;</string>"))),
        ("whitespace", "<?xml version=\"1.0\"?>\n<methodCall>\n  <methodName>rf.echo</methodName>\n  <params>\n    <param>\n      <value>\n        <string>s</string>\n      </value>\n    </param>\n  </params>\n</methodCall>\n".into()),
        ("whitespace_untyped", "<?xml version=\"1.0\"?>\n<methodCall><methodName>rf.echo</methodName><params><param><value>\n  text\n</value></param></params></methodCall>".into()),
        ("nil", raw(&p("<nil/>"))),
        ("unknown_type", raw(&p("<foo>bar</foo>"))),
        ("leading_ws", format!("   \n{}", call("rf.echo", &[s("x")]))),
        ("no_decl", "<methodCall><methodName>rf.echo</methodName><params><param><value>ok</value></param></params></methodCall>".into()),
        ("latin1", "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><methodCall><methodName>rf.echo</methodName><params><param><value><string>caf\u{e9}</string></value></param></params></methodCall>".into()),
        ("doctype", "<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"b\">]><methodCall><methodName>rf.echo</methodName><params><param><value>&a;</value></param></params></methodCall>".into()),
        ("unclosed", raw("<param><value><string>x</value></param>")),
        ("trailing_garbage", format!("{}junk", call("rf.echo", &[s("x")]))),
        ("comment", raw("<!-- c --><param><value><!-- d -->x</value></param>")),
        ("method_ws", "<?xml version=\"1.0\"?><methodCall><methodName> rf.echo </methodName><params/></methodCall>".into()),
        ("multicall_echo", call("system.multicall", &[arr(&[st(&[("methodName", s("rf.echo")), ("params", arr(&[s("a"), i(1)]))]), st(&[("methodName", s("rf.echo")), ("params", arr(&[]))]), st(&[("params", arr(&[]))]), i(5), st(&[("methodName", s("no.such"))])])])),
        ("multicall_struct_params", call("system.multicall", &[arr(&[st(&[("methodName", s("rf.echo")), ("params", st(&[("k", s("v"))]))]), st(&[("methodName", s("rf.echo")), ("params", st(&[("0", s("zero"))]))])])])),
        ("multicall_no_params", call("system.multicall", &[arr(&[st(&[("methodName", s("rf.echo"))])])])),
        ("multicall_string_params", call("system.multicall", &[arr(&[st(&[("methodName", s("demo.sayHello")), ("params", s("x"))])])])),
        ("multicall_string_call", call("system.multicall", &[arr(&[s("str")])])),
        ("multicall_date_call", call("system.multicall", &[arr(&["<dateTime.iso8601>20240102T03:04:05</dateTime.iso8601>".into()])])),
        ("response_doc", "<?xml version=\"1.0\"?><methodResponse><params><param><value>x</value></param></params></methodResponse>".into()),
        ("fault_doc", "<?xml version=\"1.0\"?><methodResponse><fault><value><struct><member><name>faultCode</name><value><int>4</int></value></member><member><name>faultString</name><value>x</value></member></struct></value></fault></methodResponse>".into()),
    ];
    check(&app, &srv, &cases, &[]);
}

/// Every method called with malformed parameter lists (none, one scalar, one struct, one
/// date, wrong types after valid credentials): faults, PHP warnings-as-null and PHP 8
/// fatal errors must match.
#[test]
fn malformed_args() {
    let db = "rf_test_xmlrpc_malformed";
    let Some(app) = app(db) else { return };
    let Some(srv) = PhpServer::start(db) else { return };
    let mut cases: Vec<(String, String)> = Vec::new();
    for (name, _) in rf_xmlrpc::server::METHODS {
        let raw = |params: &str| {
            format!("<?xml version=\"1.0\"?><methodCall><methodName>{name}</methodName><params>{params}</params></methodCall>")
        };
        let p = |v: &str| format!("<param><value>{v}</value></param>");
        cases.push((format!("{name}_none"), raw("")));
        cases.push((format!("{name}_str"), raw(&p("<string>x</string>"))));
        cases.push((format!("{name}_int"), raw(&p("<int>1</int>"))));
        cases.push((format!("{name}_struct"), raw(&p("<struct></struct>"))));
        cases.push((format!("{name}_date"), raw(&p("<dateTime.iso8601>20240102T03:04:05</dateTime.iso8601>"))));
        cases.push((format!("{name}_two"), raw(&[p("<int>1</int>"), p("<string>x</string>")].concat())));
        // Valid credentials in the usual positions, garbage elsewhere (read-only methods
        // only: writes with garbage are covered by the method tests).
        if name.contains(".get") || name.starts_with("wp.suggest") || name.starts_with("mt.supported") {
            let cred = [p("<int>1</int>"), p("<string>admin</string>"), p("<string>admin</string>")].concat();
            cases.push((format!("{name}_cred_struct"), raw(&[cred.clone(), p("<struct><member><name>x</name><value><array><data/></array></value></member></struct>"), p("<string>y</string>")].concat())));
            cases.push((format!("{name}_cred_arr"), raw(&[cred.clone(), p("<array><data><value>a</value></data></array>"), p("<array><data/></array>")].concat())));
            cases.push((format!("{name}_cred_str"), raw(&[cred.clone(), p("<string>abc</string>"), p("<string>post</string>")].concat())));
            cases.push((format!("{name}_blogger_cred"), raw(&[p("<string>k</string>"), p("<int>1</int>"), p("<string>admin</string>"), p("<string>admin</string>"), p("<int>-1</int>")].concat())));
        }
    }
    let cases: Vec<(&str, String)> = cases.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    check(&app, &srv, &cases, &[]);
}

/// Write methods with valid credentials and mistyped content (strings for structs, structs
/// for strings, dates, lists): faults / PHP fatal errors and the database effects must
/// match.
#[test]
fn malformed_writes() {
    let Some((app, srv)) = setup("mwrites") else { return };
    let p = |v: &str| format!("<param><value>{v}</value></param>");
    let raw = |name: &str, params: &[String]| {
        format!(
            "<?xml version=\"1.0\"?><methodCall><methodName>{name}</methodName><params>{}</params></methodCall>",
            params.iter().map(|v| p(v)).collect::<String>()
        )
    };
    let c = |name: &str, extra: &[String]| {
        let mut v = vec![i(1), s("admin"), s("admin")];
        v.extend_from_slice(extra);
        raw(name, &v)
    };
    let date = "<dateTime.iso8601>20240102T03:04:05</dateTime.iso8601>".to_string();
    let list = arr(&[s("a"), s("b")]);
    let mut cases: Vec<(String, String)> = Vec::new();
    let garbage = [("str", s("x")), ("int", i(7)), ("date", date.clone()), ("list", list.clone()), ("empty", st(&[]))];
    for (gn, g) in &garbage {
        for (m, args) in [
            ("wp.newPost", vec![g.clone()]),
            ("wp.newPost_fields", vec![st(&[("post_title", g.clone()), ("post_content", g.clone()), ("post_status", g.clone()), ("terms", g.clone()), ("terms_names", g.clone()), ("custom_fields", g.clone()), ("enclosure", g.clone()), ("post_date", g.clone()), ("sticky", g.clone()), ("post_format", g.clone())])]),
            ("wp.editPost", vec![i(6), g.clone()]),
            ("wp.newTerm", vec![g.clone()]),
            ("wp.newTerm_fields", vec![st(&[("taxonomy", s("post_tag")), ("name", g.clone()), ("slug", g.clone()), ("description", g.clone()), ("parent", g.clone())])]),
            ("wp.editTerm", vec![i(5), g.clone()]),
            ("wp.deleteTerm", vec![g.clone(), i(5)]),
            ("wp.newComment", vec![i(6), g.clone()]),
            ("wp.editComment", vec![i(1), g.clone()]),
            ("wp.newCategory", vec![g.clone()]),
            ("wp.setOptions", vec![g.clone()]),
            ("wp.editProfile", vec![g.clone()]),
            ("wp.uploadFile", vec![g.clone()]),
            ("wp.deletePost", vec![g.clone()]),
        ] {
            let name = m.split('_').next().unwrap();
            cases.push((format!("{m}_{gn}"), c(name, &args)));
        }
        let cred = || vec![s("admin"), s("admin")];
        cases.push((format!("mw_newPost_{gn}"), raw("metaWeblog.newPost", &[vec![i(1)], cred(), vec![g.clone(), b(false)]].concat())));
        cases.push((format!("mw_newPost_fields_{gn}"), raw("metaWeblog.newPost", &[vec![i(1)], cred(), vec![st(&[("title", g.clone()), ("description", g.clone()), ("categories", g.clone()), ("mt_keywords", g.clone()), ("custom_fields", g.clone()), ("dateCreated", g.clone()), ("enclosure", g.clone()), ("mt_allow_comments", g.clone())]), b(false)]].concat())));
        cases.push((format!("mw_editPost_{gn}"), raw("metaWeblog.editPost", &[vec![i(6)], cred(), vec![g.clone(), b(false)]].concat())));
        cases.push((format!("mt_setPostCategories_{gn}"), raw("mt.setPostCategories", &[vec![i(6)], cred(), vec![g.clone()]].concat())));
        cases.push((format!("blogger_newPost_{gn}"), raw("blogger.newPost", &[vec![s("k"), i(1)], cred(), vec![g.clone(), b(false)]].concat())));
        cases.push((format!("blogger_editPost_{gn}"), raw("blogger.editPost", &[vec![s("k"), i(6)], cred(), vec![g.clone(), b(false)]].concat())));
        cases.push((format!("mw_newMediaObject_{gn}"), raw("metaWeblog.newMediaObject", &[vec![i(1)], cred(), vec![g.clone()]].concat())));
        cases.push((format!("wp_newPage_{gn}"), raw("wp.newPage", &[vec![i(1)], cred(), vec![g.clone(), b(false)]].concat())));
        cases.push((format!("wp_editPage_{gn}"), raw("wp.editPage", &[vec![i(1), i(9)], cred(), vec![g.clone(), b(false)]].concat())));
    }
    let cases: Vec<(&str, String)> = cases.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    check(&app, &srv, &cases, NOW_RULES);
    assert_same_db("rf_test_xmlrpc_mwrites_rs", "rf_test_xmlrpc_mwrites_php");
}
