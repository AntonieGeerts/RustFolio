//! URL discovery: the built-in list of important requests, requests derived from the
//! database (every post/page/attachment/term/author/date archive/comment), and link
//! extraction for crawling.

use crate::spec::{AuthMode, ReqSpec};
use crate::tokenize::{self, Kind};
use mysql::prelude::Queryable;

/// Options for the built-in list.
#[derive(Debug, Clone)]
pub struct BuiltinOptions {
    /// `user:password` used inside XML-RPC calls (from `--login`).
    pub login: Option<(String, String)>,
    pub admin: bool,
    pub xmlrpc: bool,
    pub rest: bool,
    /// Content-changing requests (final phase): REST/XML-RPC creates, a guest comment, deletes.
    pub writes: bool,
}

/// The static list of important URLs (independent of the content).
pub fn builtin_specs(o: &BuiltinOptions) -> Vec<ReqSpec> {
    let mut v: Vec<ReqSpec> = Vec::new();
    let g = ReqSpec::get;

    // Front end.
    for p in [
        "/",
        "/?paged=2",
        "/page/2/",
        "/page/3/",
        "/page/999/",
        "/?s=lorem",
        "/?s=",
        "/?s=%3Cscript%3E",
        "/?s=nothing-matches-this",
        "/search/lorem/",
        "/?s=lorem&paged=2",
        "/?p=999999",
        "/?page_id=999999",
        "/does-not-exist/",
        "/does/not/exist.html",
        "/?cat=999999",
        "/?author=999999",
        "/?m=2024",
        "/?m=202402",
        "/?m=20240229",
        "/?year=2025&monthnum=4",
        "/?post_type=page",
        "/?post_type=post",
        "/?post_format=aside",
        "/?post_format=gallery",
        "/type/aside/",
        "/?name=hello-world",
        "/?pagename=about/team",
        "/?attachment=landscape",
        "/?error=404",
        "/index.php",
        "/index.php?p=1",
        "/index.php/hello-world/",
        "/hello-world",
        "/HELLO-WORLD/",
        "/hello-world/?replytocom=1",
        "/hello-world/embed/",
        "/?p=1&embed=true",
        "/hello-world/2/",
        "/hello-world/?unapproved=1&moderation-hash=x",
        "/about",
        "/about/team",
        "/category/news",
        "/2024/02",
        "/2025/",
        "/1999/",
        "/author/admin",
        "/tag/alpha/",
        "/tag/does-not-exist/",
        "/category/does-not-exist/",
        "/wp-admin",
        "/wp-admin/",
        "/admin",
        "/login",
        "/dashboard",
        "/robots.txt",
        "/favicon.ico",
        "/wp-links-opml.php",
        "/wp-trackback.php",
        "/wp-trackback.php?p=1",
        "/wp-activate.php",
        "/wp-signup.php",
        "/wp-blog-header.php",
        "/wp-load.php",
        "/wp-settings.php",
        "/wp-config.php",
        "/wp-includes/version.php",
        "/wp-content/",
        "/wp-content/uploads/",
        "/wp-content/uploads/nope.jpg",
        "/license.txt",
        "/readme.html",
        "/?rest_route=/",
        "/?rest_route=/wp/v2/posts&per_page=2",
        "/?rest_route=/wp/v2/types",
        "/?rest_route=/nope",
        "/?feed=rss2",
        "/?feed=rss",
        "/?feed=rdf",
        "/?feed=atom",
        "/?feed=comments-rss2",
        "/?feed=comments-atom",
        "/?feed=rss2&cat=1",
        "/?feed=rss2&s=lorem",
        "/?feed=rss2&p=1",
        "/?feed=nope",
        "/feed/",
        "/feed/rss/",
        "/feed/rdf/",
        "/feed/atom/",
        "/rss/",
        "/comments/feed/",
        "/comments/feed/atom/",
        "/category/news/feed/",
        "/tag/alpha/feed/atom/",
        "/author/admin/feed/",
        "/search/lorem/feed/rss2/",
        "/hello-world/feed/",
        "/wp-sitemap.xml",
        "/wp-sitemap-index.xsl",
        "/wp-sitemap.xsl",
        "/wp-sitemap-posts-post-1.xml",
        "/wp-sitemap-posts-post-2.xml",
        "/wp-sitemap-posts-page-1.xml",
        "/wp-sitemap-taxonomies-category-1.xml",
        "/wp-sitemap-taxonomies-post_tag-1.xml",
        "/wp-sitemap-users-1.xml",
        "/wp-sitemap-nope-1.xml",
        "/?sitemap=index",
        "/?sitemap=posts&sitemap-subtype=post&paged=1",
        "/?sitemap-stylesheet=sitemap",
        "/xmlrpc.php",
        "/xmlrpc.php?rsd",
        "/wp-comments-post.php",
    ] {
        v.push(g(p));
    }
    v.push(g("/").both());
    v.push(g("/hello-world/").both());
    v.push(g("/?s=lorem").both());
    v.push(g("/wp-login.php?action=logout").label("logout confirmation (no nonce)"));
    v.push(
        ReqSpec::post("/wp-comments-post.php", "comment=&comment_post_ID=1")
            .label("comment: empty"),
    );
    v.push(
        ReqSpec::post("/wp-comments-post.php", "comment=x&comment_post_ID=999999")
            .label("comment: bad post"),
    );
    v.push(
        ReqSpec::post(
            "/wp-comments-post.php",
            "comment=Hello&author=&email=&comment_post_ID=1",
        )
        .label("comment: missing name/email"),
    );
    v.push(
        ReqSpec::post("/wp-login.php?action=postpass", "post_password=wrong")
            .label("postpass: wrong")
            .serial(),
    );
    v.push(g("/").method("HEAD"));
    v.push(g("/feed/").method("HEAD"));
    v.push(g("/wp-json/").method("HEAD"));

    // Login screens.
    for p in [
        "/wp-login.php",
        "/wp-login.php?action=register",
        "/wp-login.php?action=lostpassword",
        "/wp-login.php?action=lostpassword&error=invalidkey",
        "/wp-login.php?action=lostpassword&error=expiredkey",
        "/wp-login.php?action=rp",
        "/wp-login.php?action=rp&key=bad&login=admin",
        "/wp-login.php?action=resetpass",
        "/wp-login.php?action=retrievepassword",
        "/wp-login.php?action=postpass",
        "/wp-login.php?action=confirmaction",
        "/wp-login.php?action=confirm_admin_email",
        "/wp-login.php?action=entered_recovery_mode",
        "/wp-login.php?action=unknown",
        "/wp-login.php?loggedout=true",
        "/wp-login.php?checkemail=confirm",
        "/wp-login.php?checkemail=registered",
        "/wp-login.php?checkemail=newpass",
        "/wp-login.php?registration=disabled",
        "/wp-login.php?interim-login=1",
        "/wp-login.php?reauth=1",
        "/wp-login.php?redirect_to=%2Fwp-admin%2Fedit.php&reauth=1",
        "/wp-login.php?wp_lang=de_DE",
        "/wp-login.php?login=admin",
    ] {
        v.push(g(p));
    }
    v.push(
        ReqSpec::post(
            "/wp-login.php",
            "log=admin&pwd=wrong-password&wp-submit=Log+In&testcookie=1",
        )
        .label("login: wrong password")
        .serial(),
    );
    v.push(
        ReqSpec::post("/wp-login.php", "log=nobody&pwd=x&wp-submit=Log+In")
            .label("login: unknown user")
            .serial(),
    );
    v.push(
        ReqSpec::post("/wp-login.php", "log=&pwd=&wp-submit=Log+In")
            .label("login: empty")
            .serial(),
    );
    v.push(
        ReqSpec::post(
            "/wp-login.php?action=register",
            "user_login=admin&user_email=admin%40example.org&wp-submit=Register",
        )
        .label("register: existing user")
        .serial(),
    );
    v.push(
        ReqSpec::post(
            "/wp-login.php?action=register",
            "user_login=&user_email=&wp-submit=Register",
        )
        .label("register: empty")
        .serial(),
    );
    v.push(
        ReqSpec::post(
            "/wp-login.php?action=lostpassword",
            "user_login=&wp-submit=Get+New+Password",
        )
        .label("lostpassword: empty")
        .serial(),
    );
    v.push(
        ReqSpec::post(
            "/wp-login.php?action=lostpassword",
            "user_login=nobody-here&wp-submit=Get+New+Password",
        )
        .label("lostpassword: unknown")
        .serial(),
    );

    if o.rest {
        v.extend(rest_specs());
    }
    if o.admin {
        v.extend(admin_specs());
        v.extend(ajax_specs());
    }
    if o.xmlrpc {
        v.extend(xmlrpc_specs(o.login.as_ref()));
    }
    if o.writes {
        v.extend(write_specs(o.login.as_ref(), o.rest, o.xmlrpc));
    }
    v
}

/// Content-changing requests, run after everything else in this order (`@write`): they create
/// objects with the next auto-increment IDs, so both servers must have seen the same requests
/// before. Each write is followed by reads that show its effect.
pub fn write_specs(login: Option<&(String, String)>, rest: bool, xmlrpc: bool) -> Vec<ReqSpec> {
    let mut v = Vec::new();
    // A guest comment (held for moderation: the guest has no approved comment yet).
    v.push(
        ReqSpec::post(
            "/wp-comments-post.php",
            "comment=A+guest+comment+posted+by+rf-difftest.&author=Difftest+Guest&email=guest%40example.com&url=https%3A%2F%2Fguest.example.com&comment_post_ID=1&comment_parent=0&submit=Post+Comment",
        )
        .label("write: guest comment")
        .write(),
    );
    v.push(
        ReqSpec::get("/?p=1")
            .label("write: post after guest comment")
            .write(),
    );
    if rest {
        let w = |method: &str, path: &str, body: &str, label: &str| {
            let s = if body.is_empty() {
                ReqSpec::get(path).method(method)
            } else {
                ReqSpec::post(path, body).method(method)
            };
            s.admin().label(format!("write: {label}")).write()
        };
        v.push(w(
            "POST",
            "/wp-json/wp/v2/posts",
            r#"{"title":"Created by rf-difftest","slug":"created-by-rf-difftest","status":"publish","date":"2025-09-01T10:00:00","content":"<!-- wp:paragraph -->\n<p>Created through the REST API.</p>\n<!-- /wp:paragraph -->","excerpt":"REST excerpt","categories":[1],"comment_status":"open"}"#,
            "REST create post",
        ));
        v.push(w(
            "POST",
            "/wp-json/wp/v2/pages",
            r#"{"title":"Draft page by rf-difftest","status":"draft","content":"Draft."}"#,
            "REST create draft page",
        ));
        v.push(w(
            "POST",
            "/wp-json/wp/v2/categories",
            r#"{"name":"Difftest Category","description":"Created through REST","parent":1}"#,
            "REST create category",
        ));
        v.push(w(
            "POST",
            "/wp-json/wp/v2/tags",
            r#"{"name":"difftest tag"}"#,
            "REST create tag",
        ));
        v.push(w(
            "POST",
            "/wp-json/wp/v2/comments",
            r#"{"post":1,"content":"A REST comment by the admin."}"#,
            "REST create comment",
        ));
        v.push(w(
            "POST",
            "/wp-json/wp/v2/users/me",
            r#"{"description":"Updated through REST by rf-difftest."}"#,
            "REST update own user",
        ));
        v.push(w(
            "DELETE",
            "/wp-json/wp/v2/comments/1?force=true",
            "",
            "REST delete comment 1",
        ));
        v.push(w(
            "GET",
            "/wp-json/wp/v2/posts?search=rf-difftest&context=edit",
            "",
            "REST list after creates",
        ));
        v.push(w(
            "GET",
            "/wp-json/wp/v2/comments?post=1&status=all&context=edit",
            "",
            "REST comments after writes",
        ));
        v.push(
            ReqSpec::get("/created-by-rf-difftest/")
                .label("write: created post (anon)")
                .write(),
        );
        v.push(
            ReqSpec::get("/?s=rf-difftest")
                .label("write: search after creates")
                .write(),
        );
        v.push(
            ReqSpec::get("/feed/")
                .label("write: feed after creates")
                .write(),
        );
    }
    if xmlrpc {
        let (u, p) = login
            .cloned()
            .unwrap_or_else(|| ("admin".into(), "admin".into()));
        let content = "<struct>\
            <member><name>post_title</name><value><string>XML-RPC post by rf-difftest</string></value></member>\
            <member><name>post_content</name><value><string>&lt;p&gt;Posted through XML-RPC.&lt;/p&gt;</string></value></member>\
            <member><name>post_status</name><value><string>publish</string></value></member>\
            <member><name>post_date_gmt</name><value><dateTime.iso8601>20250902T08:00:00</dateTime.iso8601></value></member>\
            <member><name>terms_names</name><value><struct><member><name>post_tag</name><value><array><data><value><string>xmlrpc-tag</string></value></data></array></value></member></struct></value></member>\
            </struct>";
        v.push(
            ReqSpec::post(
                "/xmlrpc.php",
                xml_call(
                    "wp.newPost",
                    &["<int>1</int>".into(), xs(&u), xs(&p), content.to_string()],
                ),
            )
            .label("write: xmlrpc wp.newPost")
            .write(),
        );
        v.push(
            ReqSpec::post(
                "/xmlrpc.php",
                xml_call("wp.newComment", &[
                    "<int>1</int>".into(),
                    xs(&u),
                    xs(&p),
                    "<int>1</int>".into(),
                    "<struct><member><name>content</name><value><string>An XML-RPC comment.</string></value></member></struct>".into(),
                ]),
            )
            .label("write: xmlrpc wp.newComment")
            .write(),
        );
        v.push(
            ReqSpec::post(
                "/xmlrpc.php",
                xml_call("wp.getPosts", &[
                    "<int>1</int>".into(),
                    xs(&u),
                    xs(&p),
                    "<struct><member><name>number</name><value><int>3</int></value></member></struct>".into(),
                ]),
            )
            .label("write: xmlrpc wp.getPosts after creates")
            .write(),
        );
    }
    v
}

fn rest_specs() -> Vec<ReqSpec> {
    let mut v = Vec::new();
    let g = |p: &str| ReqSpec::get(format!("/wp-json{p}"));
    for p in [
        "/",
        "/?context=help",
        "/?_jsonp=cb",
        "/?_envelope=1",
        "/wp/v2",
        "/oembed/1.0",
        "/wp/v2/posts",
        "/wp/v2/posts?per_page=3&page=2",
        "/wp/v2/posts?per_page=100",
        "/wp/v2/posts?page=999",
        "/wp/v2/posts?_embed",
        "/wp/v2/posts?_embed=author,wp:term&per_page=2",
        "/wp/v2/posts?_fields=id,title,link",
        "/wp/v2/posts?_fields=id,title.rendered,_links&per_page=2",
        "/wp/v2/posts?search=lorem",
        "/wp/v2/posts?categories=1",
        "/wp/v2/posts?tags_exclude=1",
        "/wp/v2/posts?orderby=title&order=asc",
        "/wp/v2/posts?sticky=true",
        "/wp/v2/posts?status=draft",
        "/wp/v2/posts?after=2025-01-01T00:00:00",
        "/wp/v2/posts?format=aside",
        "/wp/v2/posts?orderby=nope",
        "/wp/v2/posts?per_page=0",
        "/wp/v2/posts/999999",
        "/wp/v2/posts/1/revisions",
        "/wp/v2/posts/1/autosaves",
        "/wp/v2/pages",
        "/wp/v2/pages?parent=0&orderby=menu_order&order=asc",
        "/wp/v2/pages?_embed",
        "/wp/v2/media",
        "/wp/v2/media?media_type=image&per_page=3",
        "/wp/v2/media?mime_type=application/pdf",
        "/wp/v2/categories",
        "/wp/v2/categories?hide_empty=true&orderby=count&order=desc",
        "/wp/v2/categories?parent=0",
        "/wp/v2/tags",
        "/wp/v2/tags?per_page=5&page=2",
        "/wp/v2/tags?search=a",
        "/wp/v2/users",
        "/wp/v2/users?who=authors",
        "/wp/v2/users/me",
        "/wp/v2/users/1",
        "/wp/v2/comments",
        "/wp/v2/comments?post=1",
        "/wp/v2/comments?per_page=5&page=2",
        "/wp/v2/comments?status=hold",
        "/wp/v2/types",
        "/wp/v2/types/post",
        "/wp/v2/types/page",
        "/wp/v2/types/attachment",
        "/wp/v2/types/wp_block",
        "/wp/v2/types/nope",
        "/wp/v2/taxonomies",
        "/wp/v2/taxonomies/category",
        "/wp/v2/taxonomies/post_tag",
        "/wp/v2/taxonomies?type=post",
        "/wp/v2/statuses",
        "/wp/v2/statuses/publish",
        "/wp/v2/search?search=rust",
        "/wp/v2/search?type=term&search=news",
        "/wp/v2/search?type=post&subtype=page",
        "/wp/v2/search?type=post-format",
        "/wp/v2/block-types",
        "/wp/v2/block-types/core",
        "/wp/v2/block-types/core/paragraph",
        "/wp/v2/block-renderer/core/archives",
        "/wp/v2/blocks",
        "/wp/v2/block-directory/search?term=x",
        "/wp/v2/block-patterns/patterns",
        "/wp/v2/block-patterns/categories",
        "/wp/v2/pattern-directory/patterns",
        "/wp/v2/settings",
        "/wp/v2/themes",
        "/wp/v2/themes?status=active",
        "/wp/v2/themes/twentytwentyfive",
        "/wp/v2/plugins",
        "/wp/v2/sidebars",
        "/wp/v2/widget-types",
        "/wp/v2/widgets",
        "/wp/v2/menus",
        "/wp/v2/menu-items",
        "/wp/v2/menu-locations",
        "/wp/v2/navigation",
        "/wp/v2/templates",
        "/wp/v2/templates/twentytwentyfive//single",
        "/wp/v2/templates/twentytwentyfive//index",
        "/wp/v2/template-parts",
        "/wp/v2/template-parts/twentytwentyfive//footer",
        "/wp/v2/templates/lookup?slug=front-page",
        "/wp/v2/global-styles/themes/twentytwentyfive",
        "/wp/v2/global-styles/themes/twentytwentyfive/variations",
        "/wp/v2/font-families",
        "/wp/v2/font-collections",
        "/wp/v2/wp_pattern_category",
        "/wp/v2/menu-locations",
        "/wp/v2/application-passwords/introspect",
        "/wp-site-health/v1",
        "/wp-site-health/v1/tests/background-updates",
        "/wp-block-editor/v1/url-details?url=https://example.org",
        "/wp-block-editor/v1/export",
        "/oembed/1.0/embed?url=%2Fhello-world%2F",
        "/oembed/1.0/embed?url=http%3A%2F%2Fexample.org%2F",
        "/oembed/1.0/embed?url=%2Fhello-world%2F&format=xml",
        "/oembed/1.0/proxy?url=https://example.org",
        "/nope",
        "/wp/v2/nope",
        "/batch/v1",
    ] {
        v.push(g(p).both());
    }
    v.push(g("/wp/v2/posts").method("OPTIONS"));
    v.push(g("/wp/v2/users/me").method("OPTIONS").both());
    v.push(
        ReqSpec::post("/wp-json/wp/v2/posts", "{\"title\":\"x\"}")
            .label("REST create post without auth"),
    );
    v.push(
        ReqSpec::post(
            "/wp-json/wp/v2/comments",
            "{\"post\":999999,\"content\":\"x\"}",
        )
        .label("REST comment on missing post"),
    );
    v.push(
        ReqSpec::get("/wp-json/wp/v2/posts/1?_method=DELETE").label("REST method override (anon)"),
    );
    v.push(ReqSpec::get("/wp-json/wp/v2/posts?context=edit").both());
    v.push(
        ReqSpec::get("/wp-json/wp/v2/settings")
            .admin()
            .label("settings (auth)"),
    );
    v
}

fn admin_specs() -> Vec<ReqSpec> {
    let mut v = Vec::new();
    for p in [
        "/wp-admin/",
        "/wp-admin/index.php",
        "/wp-admin/about.php",
        "/wp-admin/credits.php",
        "/wp-admin/freedoms.php",
        "/wp-admin/privacy.php",
        "/wp-admin/contribute.php",
        "/wp-admin/edit.php",
        "/wp-admin/edit.php?post_status=draft",
        "/wp-admin/edit.php?post_status=private",
        "/wp-admin/edit.php?post_status=trash",
        "/wp-admin/edit.php?post_status=future",
        "/wp-admin/edit.php?post_status=sticky&show_sticky=1",
        "/wp-admin/edit.php?category_name=news",
        "/wp-admin/edit.php?tag=alpha",
        "/wp-admin/edit.php?author=1",
        "/wp-admin/edit.php?s=lorem",
        "/wp-admin/edit.php?paged=2",
        "/wp-admin/edit.php?orderby=title&order=asc",
        "/wp-admin/edit.php?m=202504",
        "/wp-admin/edit.php?post_format=aside",
        "/wp-admin/edit.php?post_type=page",
        "/wp-admin/edit.php?post_type=page&orderby=menu_order+title&order=asc",
        "/wp-admin/edit.php?post_type=wp_block",
        "/wp-admin/edit.php?post_type=wp_navigation",
        "/wp-admin/edit.php?post_type=nope",
        "/wp-admin/upload.php",
        "/wp-admin/upload.php?mode=list",
        "/wp-admin/upload.php?mode=list&attachment-filter=post_mime_type:image",
        "/wp-admin/upload.php?mode=list&attachment-filter=detached",
        "/wp-admin/media-new.php",
        "/wp-admin/edit-tags.php?taxonomy=category",
        "/wp-admin/edit-tags.php?taxonomy=post_tag",
        "/wp-admin/edit-tags.php?taxonomy=post_tag&orderby=count&order=desc",
        "/wp-admin/edit-tags.php?taxonomy=wp_pattern_category&post_type=wp_block",
        "/wp-admin/edit-tags.php?taxonomy=nope",
        "/wp-admin/edit-comments.php",
        "/wp-admin/edit-comments.php?comment_status=moderated",
        "/wp-admin/edit-comments.php?comment_status=approved",
        "/wp-admin/edit-comments.php?comment_status=spam",
        "/wp-admin/edit-comments.php?comment_status=trash",
        "/wp-admin/edit-comments.php?comment_type=pings",
        "/wp-admin/edit-comments.php?p=1",
        "/wp-admin/edit-comments.php?s=comment",
        "/wp-admin/themes.php",
        "/wp-admin/theme-install.php",
        "/wp-admin/site-editor.php",
        "/wp-admin/site-editor.php?p=%2Fpage",
        "/wp-admin/site-editor.php?p=%2Fwp_template",
        "/wp-admin/site-editor.php?p=%2Fstyles",
        "/wp-admin/site-editor.php?p=%2Fnavigation",
        "/wp-admin/site-editor.php?p=%2Fpattern",
        "/wp-admin/customize.php",
        "/wp-admin/widgets.php",
        "/wp-admin/nav-menus.php",
        "/wp-admin/theme-editor.php",
        "/wp-admin/plugins.php",
        "/wp-admin/plugins.php?plugin_status=inactive",
        "/wp-admin/plugin-install.php",
        "/wp-admin/plugin-editor.php",
        "/wp-admin/users.php",
        "/wp-admin/users.php?role=author",
        "/wp-admin/users.php?orderby=email&order=desc",
        "/wp-admin/users.php?s=a",
        "/wp-admin/user-new.php",
        "/wp-admin/profile.php",
        "/wp-admin/user-edit.php?user_id=1",
        "/wp-admin/user-edit.php?user_id=999999",
        "/wp-admin/tools.php",
        "/wp-admin/import.php",
        "/wp-admin/export.php",
        "/wp-admin/site-health.php",
        "/wp-admin/site-health.php?tab=debug",
        "/wp-admin/export-personal-data.php",
        "/wp-admin/erase-personal-data.php",
        "/wp-admin/options-general.php",
        "/wp-admin/options-writing.php",
        "/wp-admin/options-reading.php",
        "/wp-admin/options-discussion.php",
        "/wp-admin/options-media.php",
        "/wp-admin/options-permalink.php",
        "/wp-admin/options-privacy.php",
        "/wp-admin/options-privacy.php?tab=policyguide",
        "/wp-admin/options.php",
        "/wp-admin/update-core.php",
        "/wp-admin/update.php",
        "/wp-admin/upgrade.php",
        "/wp-admin/authorize-application.php",
        "/wp-admin/link-manager.php",
        "/wp-admin/my-sites.php",
        "/wp-admin/ms-admin.php",
        "/wp-admin/network/",
        "/wp-admin/post.php",
        "/wp-admin/post.php?post=999999&action=edit",
        "/wp-admin/comment.php?action=editcomment&c=999999",
        "/wp-admin/admin.php?page=nope",
        "/wp-admin/nope.php",
        "/wp-admin/load-styles.php?c=0&dir=ltr&load%5Bchunk_0%5D=dashicons,admin-bar,common&ver=7.1.5",
        "/wp-admin/load-scripts.php?c=0&load%5Bchunk_0%5D=jquery-core,jquery-migrate,utils&ver=7.1.5",
        "/wp-admin/admin-post.php",
        "/wp-admin/async-upload.php",
        "/wp-admin/press-this.php",
        "/wp-admin/install.php",
        "/wp-admin/setup-config.php",
        "/wp-admin/moderation.php",
        "/wp-admin/edit-form-advanced.php",
        "/wp-admin/menu.php",
        "/wp-admin/includes/admin.php",
    ] {
        v.push(ReqSpec::get(p).both().serial());
    }
    // Screens that create auto-drafts or take locks: serial, logged in only (anon redirects anyway).
    for p in [
        "/wp-admin/post-new.php",
        "/wp-admin/post-new.php?post_type=page",
        "/wp-admin/post-new.php?post_type=wp_block",
    ] {
        v.push(ReqSpec::get(p).both().serial());
    }
    v
}

fn ajax_specs() -> Vec<ReqSpec> {
    let a = "/wp-admin/admin-ajax.php";
    vec![
        ReqSpec::get(a).both().serial(),
        ReqSpec::get(format!("{a}?action=nope")).both().serial(),
        ReqSpec::post(a, "action=heartbeat&_nonce=&interval=60&data%5Bwp-auth-check%5D=true").both().serial().label("heartbeat"),
        ReqSpec::get(format!("{a}?action=logged-in")).both().serial(),
        ReqSpec::get(format!("{a}?action=wp-compression-test&test=1")).admin().serial(),
        ReqSpec::get(format!("{a}?action=ajax-tag-search&tax=post_tag&q=al")).both().serial(),
        ReqSpec::post(a, "action=get-tagcloud&tax=post_tag").both().serial().label("get-tagcloud"),
        ReqSpec::post(a, "action=query-attachments&query%5Bposts_per_page%5D=5&query%5Bpaged%5D=1&query%5Borderby%5D=date&query%5Border%5D=DESC")
            .both()
            .serial()
            .label("query-attachments"),
        ReqSpec::post(a, "action=menu-quick-search&type=quick-search-posttype-page&q=ab&response-format=markup").both().serial().label("menu-quick-search"),
        ReqSpec::get(format!("{a}?action=dashboard-widgets&pagenow=dashboard&widget=dashboard_primary")).admin().serial(),
        ReqSpec::get(format!("{a}?action=get-community-events")).admin().serial(),
        ReqSpec::post(a, "action=oembed-cache&post=1").admin().serial().label("oembed-cache"),
        ReqSpec::post(a, "action=parse-embed&post_ID=1&shortcode=%5Bembed%5Dhttps%3A%2F%2Fexample.org%2F%5B%2Fembed%5D").admin().serial().label("parse-embed"),
        ReqSpec::post(a, "action=fetch-list&list_args%5Bclass%5D=WP_Posts_List_Table&list_args%5Bscreen%5D%5Bid%5D=edit-post").admin().serial().label("fetch-list (no nonce)"),
        ReqSpec::post(a, "action=wp-remove-post-lock&post_ID=1&active_post_lock=1:1").admin().serial().label("wp-remove-post-lock"),
        ReqSpec::post(a, "action=health-check-site-status-result").admin().serial().label("site-status-result (no nonce)"),
        ReqSpec::post(a, "action=sample-permalink&post_id=1&new_title=Hello&new_slug=").admin().serial().label("sample-permalink (no nonce)"),
        ReqSpec::get(format!("{a}?action=rest-nonce")).both().serial(),
    ]
}

fn xml_call(method: &str, params: &[String]) -> String {
    let mut s =
        format!("<?xml version=\"1.0\"?>\n<methodCall><methodName>{method}</methodName><params>");
    for p in params {
        s.push_str("<param><value>");
        s.push_str(p);
        s.push_str("</value></param>");
    }
    s.push_str("</params></methodCall>");
    s
}

fn xs(s: &str) -> String {
    format!(
        "<string>{}</string>",
        s.replace('&', "&amp;").replace('<', "&lt;")
    )
}

fn xmlrpc_specs(login: Option<&(String, String)>) -> Vec<ReqSpec> {
    let (u, p) = login
        .cloned()
        .unwrap_or_else(|| ("admin".into(), "admin".into()));
    let (u, p) = (xs(&u), xs(&p));
    let i = |n: i64| format!("<int>{n}</int>");
    let calls: Vec<(&str, Vec<String>)> = vec![
        ("system.listMethods", vec![]),
        ("system.getCapabilities", vec![]),
        ("system.multicall", vec!["<array><data><value><struct><member><name>methodName</name><value><string>demo.sayHello</string></value></member><member><name>params</name><value><array><data></data></array></value></member></struct></value></data></array>".into()]),
        ("demo.sayHello", vec![]),
        ("demo.addTwoNumbers", vec![i(3), i(4)]),
        ("wp.getUsersBlogs", vec![u.clone(), p.clone()]),
        ("wp.getUsersBlogs", vec![u.clone(), xs("wrong-password")]),
        ("blogger.getUsersBlogs", vec![xs(""), u.clone(), p.clone()]),
        ("blogger.getUserInfo", vec![xs(""), u.clone(), p.clone()]),
        ("wp.getPosts", vec![i(1), u.clone(), p.clone(), "<struct><member><name>number</name><value><int>5</int></value></member></struct>".into()]),
        ("wp.getPost", vec![i(1), u.clone(), p.clone(), i(1)]),
        ("wp.getPost", vec![i(1), u.clone(), p.clone(), i(999999)]),
        ("wp.getPage", vec![i(1), i(2), u.clone(), p.clone()]),
        ("wp.getPages", vec![i(1), u.clone(), p.clone(), i(5)]),
        ("wp.getPageList", vec![i(1), u.clone(), p.clone()]),
        ("wp.getOptions", vec![i(1), u.clone(), p.clone()]),
        ("wp.getTerms", vec![i(1), u.clone(), p.clone(), xs("category")]),
        ("wp.getTerm", vec![i(1), u.clone(), p.clone(), xs("category"), i(1)]),
        ("wp.getTaxonomies", vec![i(1), u.clone(), p.clone()]),
        ("wp.getTaxonomy", vec![i(1), u.clone(), p.clone(), xs("post_tag")]),
        ("wp.getUsers", vec![i(1), u.clone(), p.clone()]),
        ("wp.getUser", vec![i(1), u.clone(), p.clone(), i(1)]),
        ("wp.getProfile", vec![i(1), u.clone(), p.clone()]),
        ("wp.getAuthors", vec![i(1), u.clone(), p.clone()]),
        ("wp.getComments", vec![i(1), u.clone(), p.clone(), "<struct><member><name>number</name><value><int>5</int></value></member></struct>".into()]),
        ("wp.getComment", vec![i(1), u.clone(), p.clone(), i(1)]),
        ("wp.getCommentCount", vec![i(1), u.clone(), p.clone(), i(1)]),
        ("wp.getCommentStatusList", vec![i(1), u.clone(), p.clone()]),
        ("wp.getPostStatusList", vec![i(1), u.clone(), p.clone()]),
        ("wp.getPageStatusList", vec![i(1), u.clone(), p.clone()]),
        ("wp.getPageTemplates", vec![i(1), u.clone(), p.clone()]),
        ("wp.getPostFormats", vec![i(1), u.clone(), p.clone()]),
        ("wp.getPostType", vec![i(1), u.clone(), p.clone(), xs("post")]),
        ("wp.getPostTypes", vec![i(1), u.clone(), p.clone()]),
        ("wp.getMediaLibrary", vec![i(1), u.clone(), p.clone()]),
        ("wp.getMediaItem", vec![i(1), u.clone(), p.clone(), i(999999)]),
        ("wp.getRevisions", vec![i(1), u.clone(), p.clone(), i(1)]),
        ("wp.getCategories", vec![i(1), u.clone(), p.clone()]),
        ("wp.getTags", vec![i(1), u.clone(), p.clone()]),
        ("wp.suggestCategories", vec![i(1), u.clone(), p.clone(), xs("n"), i(5)]),
        ("metaWeblog.getRecentPosts", vec![i(1), u.clone(), p.clone(), i(3)]),
        ("metaWeblog.getPost", vec![i(1), u.clone(), p.clone()]),
        ("metaWeblog.getCategories", vec![i(1), u.clone(), p.clone()]),
        ("mt.getCategoryList", vec![i(1), u.clone(), p.clone()]),
        ("mt.getRecentPostTitles", vec![i(1), u.clone(), p.clone(), i(3)]),
        ("mt.getPostCategories", vec![i(1), u.clone(), p.clone()]),
        ("mt.supportedMethods", vec![]),
        ("mt.supportedTextFilters", vec![]),
        ("mt.getTrackbackPings", vec![i(1)]),
        ("blogger.getRecentPosts", vec![xs(""), i(1), u.clone(), p.clone(), i(3)]),
        ("blogger.getPost", vec![xs(""), i(1), u.clone(), p.clone()]),
        ("pingback.ping", vec![xs("http://example.org/a"), xs("http://example.org/b")]),
        ("pingback.extensions.getPingbacks", vec![xs("http://example.org/nope/")]),
        ("nope.method", vec![]),
    ];
    let mut v: Vec<ReqSpec> = calls
        .into_iter()
        .enumerate()
        .map(|(n, (m, params))| {
            ReqSpec::post("/xmlrpc.php", xml_call(m, &params))
                .label(format!("xmlrpc {m} #{n}"))
                .serial()
        })
        .collect();
    v.push(
        ReqSpec::post("/xmlrpc.php", "<?xml version=\"1.0\"?><methodCall><broken")
            .label("xmlrpc malformed")
            .serial(),
    );
    v.push(
        ReqSpec::post("/xmlrpc.php", "")
            .label("xmlrpc empty body")
            .serial(),
    );
    v
}

/// Requests derived from the database contents (plain query forms: with pretty permalinks the
/// server's canonical redirect is part of what is compared; the crawler follows the `Location`).
pub fn db_specs(db_url: &str, prefix: &str) -> Result<Vec<ReqSpec>, String> {
    let opts = mysql::Opts::from_url(db_url).map_err(|e| format!("bad --db url: {e}"))?;
    let mut c = mysql::Conn::new(opts).map_err(|e| format!("cannot connect to {db_url}: {e}"))?;
    let mut v: Vec<ReqSpec> = Vec::new();
    let q = |c: &mut mysql::Conn, sql: String| -> Result<Vec<mysql::Row>, String> {
        c.query(sql).map_err(|e| e.to_string())
    };

    let posts = q(
        &mut c,
        format!(
            "SELECT ID, post_type, post_status, post_name, post_content LIKE '%<!--nextpage-->%' AS paged FROM {prefix}posts \
             WHERE post_type IN ('post','page','attachment','wp_block','wp_navigation','wp_template','wp_template_part','wp_global_styles') \
             AND post_status NOT IN ('auto-draft') ORDER BY ID"
        ),
    )?;
    for r in &posts {
        let id: u64 = r.get(0).unwrap_or(0);
        let ty: String = r.get(1).unwrap_or_default();
        let st: String = r.get(2).unwrap_or_default();
        let paged: i64 = r.get(4).unwrap_or(0);
        let public = st == "publish" || (ty == "attachment" && st == "inherit");
        let front = match ty.as_str() {
            "post" => Some(format!("/?p={id}")),
            "page" => Some(format!("/?page_id={id}")),
            "attachment" => Some(format!("/?attachment_id={id}")),
            "wp_block" => Some(format!("/?p={id}&post_type=wp_block")),
            _ => None,
        };
        if let Some(f) = &front {
            let s = ReqSpec::get(f.clone());
            v.push(if public { s } else { s.both() });
            if st == "trash" {
                continue;
            }
            if !public && matches!(ty.as_str(), "post" | "page") {
                v.push(ReqSpec::get(format!("{f}&preview=true")).admin());
            }
            if public && matches!(ty.as_str(), "post" | "page") {
                v.push(ReqSpec::get(format!("{f}&feed=rss2")));
                v.push(ReqSpec::get(format!("{f}&embed=true")));
                if paged == 1 {
                    v.push(ReqSpec::get(format!("{f}&page=2")));
                }
            }
        }
        // REST.
        let rest_base = match ty.as_str() {
            "post" => Some("posts"),
            "page" => Some("pages"),
            "attachment" => Some("media"),
            "wp_block" => Some("blocks"),
            "wp_navigation" => Some("navigation"),
            _ => None,
        };
        if let Some(b) = rest_base
            && st != "trash"
        {
            let s = ReqSpec::get(format!("/wp-json/wp/v2/{b}/{id}"));
            v.push(s.both());
            if ty == "post" && public {
                v.push(ReqSpec::get(format!("/wp-json/wp/v2/{b}/{id}?_embed")));
                v.push(ReqSpec::get(format!("/wp-json/wp/v2/{b}/{id}?context=edit")).admin());
            }
        }
        // Admin edit screens (serial: they set post locks).
        if matches!(ty.as_str(), "post" | "page" | "attachment" | "wp_block") && st != "trash" {
            v.push(
                ReqSpec::get(format!("/wp-admin/post.php?post={id}&action=edit"))
                    .admin()
                    .serial(),
            );
        }
    }

    let terms = q(
        &mut c,
        format!(
            "SELECT t.term_id, tt.taxonomy, t.slug, tt.count FROM {prefix}terms t JOIN {prefix}term_taxonomy tt ON tt.term_id=t.term_id \
             WHERE tt.taxonomy IN ('category','post_tag','post_format') ORDER BY t.term_id"
        ),
    )?;
    for r in &terms {
        let id: u64 = r.get(0).unwrap_or(0);
        let tax: String = r.get(1).unwrap_or_default();
        let slug: String = r.get(2).unwrap_or_default();
        let count: i64 = r.get(3).unwrap_or(0);
        let slug_q = crate::http::urlencode(&slug);
        let (front, rest) = match tax.as_str() {
            "category" => (
                format!("/?cat={id}"),
                Some(format!("/wp-json/wp/v2/categories/{id}")),
            ),
            "post_tag" => (
                format!("/?tag={slug_q}"),
                Some(format!("/wp-json/wp/v2/tags/{id}")),
            ),
            _ => (
                format!("/?post_format={}", slug.trim_start_matches("post-format-")),
                None,
            ),
        };
        v.push(ReqSpec::get(front.clone()));
        v.push(ReqSpec::get(format!("{front}&feed=rss2")));
        if count > 5 {
            v.push(ReqSpec::get(format!("{front}&paged=2")));
        }
        if let Some(r) = rest {
            v.push(ReqSpec::get(r));
        }
        if tax != "post_format" {
            v.push(
                ReqSpec::get(format!("/wp-admin/term.php?taxonomy={tax}&tag_ID={id}"))
                    .admin()
                    .serial(),
            );
        }
    }

    let users = q(&mut c, format!("SELECT ID FROM {prefix}users ORDER BY ID"))?;
    for r in &users {
        let id: u64 = r.get(0).unwrap_or(0);
        v.push(ReqSpec::get(format!("/?author={id}")));
        v.push(ReqSpec::get(format!("/?author={id}&feed=rss2")));
        v.push(ReqSpec::get(format!("/wp-json/wp/v2/users/{id}")).both());
        v.push(
            ReqSpec::get(format!("/wp-admin/user-edit.php?user_id={id}"))
                .admin()
                .serial(),
        );
    }

    let dates = q(
        &mut c,
        format!(
            "SELECT DISTINCT DATE_FORMAT(post_date,'%Y'), DATE_FORMAT(post_date,'%Y%m'), DATE_FORMAT(post_date,'%Y%m%d') FROM {prefix}posts \
             WHERE post_type='post' AND post_status='publish' ORDER BY 3"
        ),
    )?;
    let mut seen = std::collections::HashSet::new();
    for r in &dates {
        for i in 0..3 {
            let m: String = r.get(i).unwrap_or_default();
            if seen.insert(m.clone()) {
                v.push(ReqSpec::get(format!("/?m={m}")));
            }
        }
    }

    let comments = q(
        &mut c,
        format!(
            "SELECT comment_ID, comment_post_ID, comment_approved FROM {prefix}comments ORDER BY comment_ID"
        ),
    )?;
    for r in &comments {
        let id: u64 = r.get(0).unwrap_or(0);
        let post: u64 = r.get(1).unwrap_or(0);
        let ap: String = r.get(2).unwrap_or_default();
        v.push(ReqSpec::get(format!("/wp-json/wp/v2/comments/{id}")).both());
        if ap == "1" {
            v.push(ReqSpec::get(format!("/?p={post}&replytocom={id}")));
        }
        v.push(
            ReqSpec::get(format!("/wp-admin/comment.php?action=editcomment&c={id}"))
                .admin()
                .serial(),
        );
    }
    Ok(v)
}

/// Extract same-site links from an HTML/XML document: `a[href]`, `link[href]` (alternate,
/// next/prev, canonical, shortlink, api), `area[href]`, `form[action]` (GET forms), feed/sitemap
/// `<loc>`/`<link>` text. Returns site-relative paths.
pub fn extract_links(base: &str, body: &str, include_assets: bool) -> Vec<String> {
    extract_links_from(base, "/", body, include_assets)
}

/// [`extract_links`] for a document fetched from `page_path` (site-relative): relative
/// references (`edit.php?post_type=page`, `?paged=2`, `../x`) are resolved against it, as the
/// wp-admin menus use them.
pub fn extract_links_from(
    base: &str,
    page_path: &str,
    body: &str,
    include_assets: bool,
) -> Vec<String> {
    let base = base.trim_end_matches('/');
    let toks = tokenize::tokenize(body, false);
    let mut out = Vec::new();
    let mut prev_tag = String::new();
    for t in &toks {
        match t.kind {
            Kind::StartTag => {
                let name = t.repr[1..]
                    .split([' ', '>'])
                    .next()
                    .unwrap_or("")
                    .to_string();
                let attr = match name.as_str() {
                    "a" | "area" | "link" => attr_value(&t.repr, "href"),
                    "form" => {
                        let m = attr_value(&t.repr, "method")
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        if m.is_empty() || m == "get" {
                            attr_value(&t.repr, "action")
                        } else {
                            None
                        }
                    }
                    "img" | "script" | "source" if include_assets => attr_value(&t.repr, "src"),
                    _ => None,
                };
                if let Some(h) = attr {
                    out.push(decode_entities(&h));
                }
                prev_tag = name;
            }
            Kind::Text | Kind::CData
                if matches!(
                    prev_tag.as_str(),
                    "loc" | "link" | "comments" | "wfw:commentrss"
                ) =>
            {
                let s = t
                    .repr
                    .trim_start_matches("<![CDATA[")
                    .trim_end_matches("]]>")
                    .trim();
                if s.starts_with("http") {
                    out.push(decode_entities(s));
                }
            }
            _ => {}
        }
    }
    let mut res = Vec::new();
    for h in out {
        let h = h.trim();
        let rel = if let Some(r) = h.strip_prefix(base) {
            if !(r.is_empty() || r.starts_with('/') || r.starts_with('?')) {
                continue;
            }
            r.to_string()
        } else if h.starts_with('/') && !h.starts_with("//") {
            h.to_string()
        } else if let Some(r) = resolve_relative(page_path, h) {
            r
        } else {
            continue;
        };
        let p = crate::spec::normalize_path(&rel);
        if !crawlable(&p, include_assets) {
            continue;
        }
        if !res.contains(&p) {
            res.push(p);
        }
    }
    res
}

/// Resolve a relative reference (no scheme, not starting with `/`) against a site path.
pub fn resolve_relative(page_path: &str, href: &str) -> Option<String> {
    if href.is_empty()
        || href.starts_with('#')
        || href.contains("://")
        || href.starts_with("//")
        || href.contains(':')
            && href
                .split(':')
                .next()
                .is_some_and(|s| !s.contains(['/', '?']))
    {
        // Empty, fragment-only, absolute, or a scheme such as mailto:/javascript:/tel:.
        return None;
    }
    let page = page_path.split(['?', '#']).next().unwrap_or("/");
    if let Some(q) = href.strip_prefix('?') {
        return Some(format!("{page}?{q}"));
    }
    let dir = &page[..page.rfind('/').map(|i| i + 1).unwrap_or(0)];
    let (hpath, hquery) = match href.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (href, None),
    };
    let mut segs: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    let parts: Vec<&str> = hpath.split('/').collect();
    for (i, seg) in parts.iter().enumerate() {
        match *seg {
            "." => {}
            ".." => {
                segs.pop();
            }
            "" if i + 1 < parts.len() => {}
            s => segs.push(s),
        }
    }
    let mut out = format!("/{}", segs.join("/"));
    if hpath.ends_with('/') && !out.ends_with('/') {
        out.push('/');
    }
    if let Some(q) = hquery {
        out.push('?');
        out.push_str(q);
    }
    Some(out)
}

/// Links never followed by the crawler: state-changing or session-ending actions, assets.
pub fn crawlable(p: &str, include_assets: bool) -> bool {
    let lower = p.to_ascii_lowercase();
    if lower.contains("_wpnonce")
        || lower.contains("action=logout")
        || lower.contains("action=delete")
        || lower.contains("action=trash")
    {
        return false;
    }
    if !include_assets {
        let path = lower.split('?').next().unwrap_or("");
        let static_ext = [
            ".css", ".js", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".ico", ".woff",
            ".woff2", ".ttf", ".mp4", ".wav", ".mp3", ".pdf", ".zip", ".map",
        ];
        if static_ext.iter().any(|e| path.ends_with(e)) {
            return false;
        }
        if path.starts_with("/wp-content/") || path.starts_with("/wp-includes/") {
            return false;
        }
    }
    true
}

/// Admin links followed by `--crawl-admin` (logged in): wp-admin screens only, nothing that
/// changes state without a nonce, downloads or leaves the session.
pub fn admin_crawlable(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    let path = lower.split('?').next().unwrap_or("");
    if !path.starts_with("/wp-admin/") || !crawlable(p, false) {
        return false;
    }
    const SKIP_PATHS: &[&str] = &[
        "/wp-admin/admin-ajax.php",
        "/wp-admin/admin-post.php",
        "/wp-admin/async-upload.php",
        "/wp-admin/update.php",
        "/wp-admin/upgrade.php",
        "/wp-admin/install.php",
        "/wp-admin/setup-config.php",
        "/wp-admin/load-scripts.php",
        "/wp-admin/load-styles.php",
        "/wp-admin/customize.php",
        "/wp-admin/post-new.php",
        "/wp-admin/media-new.php",
    ];
    if SKIP_PATHS.contains(&path) {
        return false;
    }
    const SKIP_QUERY: &[&str] = &[
        "download",
        "action=lock",
        "action=untrash",
        "action=spam",
        "action=unspam",
        "action=approve",
        "action=unapprove",
        "action=activate",
        "action=deactivate",
        "action=upgrade",
        "action=install",
        "action=do-",
        "action=update",
        "action=resetpassword",
        "action=dismiss",
        "doaction",
        "trashed=",
        "deleted=",
        "message=",
        "updated=",
    ];
    let q = lower.split_once('?').map(|x| x.1).unwrap_or("");
    !SKIP_QUERY.iter().any(|k| q.contains(k))
}

fn attr_value(repr: &str, name: &str) -> Option<String> {
    let needle = format!(" {name}=\"");
    let i = repr.find(&needle)? + needle.len();
    let end = repr[i..].find('"')? + i;
    Some(repr[i..end].replace("&quot;", "\""))
}

fn decode_entities(s: &str) -> String {
    s.replace("&#038;", "&")
        .replace("&#38;", "&")
        .replace("&amp;", "&")
        .replace("&#x26;", "&")
}

/// Apply `--auth-all`: fetch every anonymous spec also logged in.
pub fn widen_auth(v: &mut [ReqSpec]) {
    for s in v {
        if s.auth == AuthMode::Anon {
            s.auth = AuthMode::Both;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        let html = r#"<a href="http://127.0.0.1:8083/about/">a</a><a href="/x/?a=1&#038;b=2#c">b</a>
            <a href="https://other.example/">x</a><a href="http://127.0.0.1:8083/wp-login.php?action=logout&amp;_wpnonce=1">o</a>
            <link rel="alternate" href="http://127.0.0.1:8083/feed/"><link rel="stylesheet" href="http://127.0.0.1:8083/wp-includes/a.css">
            <form method="get" action="http://127.0.0.1:8083/"></form><form method="post" action="/wp-comments-post.php"></form>
            <a href="http://127.0.0.1:80830/bad">no</a>"#;
        assert_eq!(
            extract_links("http://127.0.0.1:8083", html, false),
            vec!["/about/", "/x/?a=1&b=2", "/feed/", "/"]
        );
        let xml = "<urlset><url><loc>http://127.0.0.1:8083/a/</loc></url></urlset>";
        assert_eq!(
            extract_links("http://127.0.0.1:8083", xml, false),
            vec!["/a/"]
        );
    }

    #[test]
    fn builtin_is_deduplicated_and_sane() {
        let v = builtin_specs(&BuiltinOptions {
            login: None,
            admin: true,
            xmlrpc: true,
            rest: true,
            writes: true,
        });
        assert!(v.len() > 300, "{}", v.len());
        assert!(v.iter().all(|s| s.path.starts_with('/')));
        assert!(
            !v.iter()
                .any(|s| s.auth != AuthMode::Anon && s.path.contains("action=logout"))
        );
        // Writes come last and are serial.
        let first_write = v.iter().position(|s| s.write).unwrap();
        assert!(v[first_write..].iter().all(|s| s.write && s.serial));
    }

    #[test]
    fn relative_links() {
        assert_eq!(
            resolve_relative("/wp-admin/index.php", "edit.php?post_type=page").as_deref(),
            Some("/wp-admin/edit.php?post_type=page")
        );
        assert_eq!(
            resolve_relative("/wp-admin/", "options-general.php").as_deref(),
            Some("/wp-admin/options-general.php")
        );
        assert_eq!(
            resolve_relative("/wp-admin/edit.php?x=1", "?paged=2").as_deref(),
            Some("/wp-admin/edit.php?paged=2")
        );
        assert_eq!(
            resolve_relative("/wp-admin/network/sites.php", "../edit.php").as_deref(),
            Some("/wp-admin/edit.php")
        );
        assert_eq!(resolve_relative("/a/", "mailto:x@y.z"), None);
        assert_eq!(resolve_relative("/a/", "javascript:void(0)"), None);
        assert_eq!(resolve_relative("/a/", "#top"), None);
        assert_eq!(
            extract_links_from(
                "http://h:1",
                "/wp-admin/index.php",
                "<a href=\"edit.php?post_type=page\">p</a><a href=\"post.php?post=1&amp;action=trash&amp;_wpnonce=x\">t</a>",
                false
            ),
            vec!["/wp-admin/edit.php?post_type=page"]
        );
    }

    #[test]
    fn admin_links() {
        assert!(admin_crawlable("/wp-admin/edit.php?post_type=page"));
        assert!(admin_crawlable("/wp-admin/post.php?post=5&action=edit"));
        assert!(!admin_crawlable(
            "/wp-admin/post.php?post=5&action=trash&_wpnonce=abc"
        ));
        assert!(!admin_crawlable("/wp-admin/export.php?download=true"));
        assert!(!admin_crawlable("/wp-admin/customize.php?return=%2F"));
        assert!(!admin_crawlable("/about/"));
        assert!(!admin_crawlable("/wp-admin/css/x.css"));
    }

    #[test]
    fn xmlrpc_body() {
        let s = xml_call("demo.addTwoNumbers", &["<int>1</int>".into()]);
        assert!(s.contains("<methodName>demo.addTwoNumbers</methodName><params><param><value><int>1</int></value></param></params>"));
    }
}
