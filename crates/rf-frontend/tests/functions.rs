//! Individual front-end functions against PHP (wp-php CLI on the same database): the
//! generator tags, speculative loading, `WP_URL_Pattern_Prefixer`, `locate_template()`,
//! the template-tag helpers of comment-template.php, and the hook order helpers.

mod common;
use common::*;
use rf_core::{Ctx, Request};
use serde_json::{Value, json};

fn ctx(site: &Site, uri: &str) -> Ctx {
    Ctx::new(site.app.clone(), Request::get(uri))
}

#[test]
fn functions_match_php() {
    let Some(site) = site("rf_test_frontend_functions", TT5_PRETTY) else {
        return;
    };
    let c = ctx(&site, "/");

    // get_the_generator() for every type.
    let created = regex::Regex::new(r#"created="[^"]*""#).unwrap();
    for ty in [
        "html", "xhtml", "atom", "rss2", "rdf", "comment", "export", "unknown",
    ] {
        let php = wp_php(&site.db, &format!("echo get_the_generator( '{ty}' );"));
        let rs = rf_frontend::head::get_the_generator(&c, ty).unwrap_or_default();
        // `created` is gmdate( 'Y-m-d H:i' ): equal unless a minute boundary passes in between.
        assert_eq!(
            created.replace(&rs, "created=\"T\""),
            created.replace(&php, "created=\"T\""),
            "get_the_generator({ty})"
        );
        assert!(
            ty != "export"
                || rs.contains(&format!(
                    "created=\"{}",
                    &php[php.find("created=\"").unwrap() + 9..][..10]
                ))
        );
    }

    // Speculative loading (logged out): configuration and rules.
    let php: Value = serde_json::from_str(&wp_php(
        &site.db,
        "echo wp_json_encode( wp_get_speculation_rules() );",
    ))
    .expect("json");
    let rs = rf_frontend::head::wp_get_speculation_rules(&c).unwrap_or(Value::Null);
    assert_eq!(rs, php, "wp_get_speculation_rules()");
    let php = wp_php(
        &site.db,
        "$c = wp_get_speculation_rules_configuration(); echo $c ? $c['mode'] . '/' . $c['eagerness'] : 'null';",
    );
    let rs = rf_frontend::head::wp_get_speculation_rules_configuration(&c)
        .map(|(m, e)| format!("{m}/{e}"))
        .unwrap_or("null".into());
    assert_eq!(rs, php, "wp_get_speculation_rules_configuration()");

    // WP_URL_Pattern_Prefixer.
    let prefixer = rf_frontend::head::UrlPatternPrefixer::new(&c);
    for (pattern, context) in [
        ("/wp-admin/*", "site"),
        ("/*\\?(.+)", "home"),
        ("*.php", "content"),
        ("/*", "uploads"),
        ("/*", "plugins"),
        ("/*", "template"),
        ("/*", "stylesheet"),
        ("/x", "nope"),
    ] {
        let php = wp_php(
            &site.db,
            &format!(
                "$p = new WP_URL_Pattern_Prefixer(); echo $p->prefix_path_pattern( '{pattern}', '{context}' );"
            ),
        );
        assert_eq!(
            prefixer.prefix_path_pattern(pattern, context),
            php,
            "prefix_path_pattern({pattern}, {context})"
        );
    }

    // locate_template(): theme files, theme-compat fallback, nothing.
    let web_root = site
        .app
        .cfg
        .web_root
        .to_string_lossy()
        .trim_end_matches('/')
        .to_string();
    for names in [
        vec!["embed.php"],
        vec!["index.php"],
        vec!["nonexistent.php", "header-embed.php"],
        vec!["style.css"],
        vec!["nope.php"],
    ] {
        let list = names
            .iter()
            .map(|n| format!("'{n}'"))
            .collect::<Vec<_>>()
            .join(",");
        let php = wp_php(
            &site.db,
            &format!(
                "echo str_replace( untrailingslashit( ABSPATH ), '', locate_template( array( {list} ) ) );"
            ),
        );
        let names: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        let rs = rf_frontend::resolver::locate_template(&c, &names).replacen(&web_root, "", 1);
        assert_eq!(rs, php, "locate_template({list})");
    }

    // comment-template.php tags on a post with comments, without and with replytocom.
    let post_ctx = |uri: &str| {
        let c = ctx(&site, uri);
        rf_frontend::controller::wp(&c, &json!("")).expect("wp()");
        c
    };
    let c = post_ctx("/busy-discussion/");
    let tags = |c: &Ctx| {
        use rf_frontend::comments::*;
        format!(
            "{}|{}|{}|{}|{}|{}",
            get_comments_number_text(c, None, None, None, 0),
            get_comments_number_text(c, Some("none"), Some("one"), Some("% replies"), 0),
            get_comments_link(c, 0),
            get_post_reply_link(c, &json!({"before": "<p>", "after": "</p>"}), 0)
                .unwrap_or_default(),
            wp_required_field_message(c),
            get_comment_reply_link(
                c,
                &json!({"depth": 1, "max_depth": 3}),
                &get_comment(c, 3).unwrap(),
                None
            )
            .unwrap_or_default(),
        )
    };
    let php_tags = "the_post(); echo get_comments_number_text() . '|' . get_comments_number_text( 'none', 'one', '% replies' ) . '|' . get_comments_link() . '|' . get_post_reply_link( array( 'before' => '<p>', 'after' => '</p>' ) ) . '|' . wp_required_field_message() . '|' . get_comment_reply_link( array( 'depth' => 1, 'max_depth' => 3 ), 3 );";
    let php = wp_php(
        &site.db,
        &format!("$_SERVER['REQUEST_URI'] = '/busy-discussion/'; wp( 'p=76' ); {php_tags}"),
    );
    rf_query::conditionals::the_post(&c);
    assert_eq!(tags(&c), php, "comment template tags");
}

/// comment-template.php tags without a page caller: `get_comment_author_email_link()`,
/// `get_comment_author_IP()`, `get_comment_author_url_link()`, `get_trackback_url()`,
/// `trackback_rdf()`, `comments_popup_link()` on posts with comments, without comments, with
/// comments closed and password protected, for pretty and plain permalinks.
/// `_set_preview()`'s filters: `_wp_preview_terms_filter` (`$_REQUEST['post_format']`),
/// `_wp_preview_post_thumbnail_filter` (`$_REQUEST['_thumbnail_id']`) and
/// `_wp_preview_meta_filter`.
#[test]
fn preview_filters_match_php() {
    let Some(site) = site("rf_test_frontend_pvfilters", TT5_PRETTY) else {
        return;
    };
    // An autosave of post 1 (by another user than the current one: `_set_preview()` takes the
    // latest autosave of any author).
    wp_php(
        &site.db,
        "$p = get_post( 1, ARRAY_A ); $p['post_title'] = 'Autosaved'; $p['post_content'] = 'New content'; $p['post_excerpt'] = 'New excerpt'; $p['post_author'] = 2; $r = _wp_put_post_revision( $p, true ); update_metadata( 'post', $r, 'footnotes', '[{\"id\":\"x\",\"content\":\"note\"}]' );",
    );
    for (query, id) in [
        ("post_format=aside&_thumbnail_id=6&preview_id=1", 1),
        ("post_format=standard&_thumbnail_id=0&preview_id=1", 1),
        ("post_format=quote&_thumbnail_id=7&preview_id=2", 1),
        ("post_format=aside&_thumbnail_id=6&preview_id=34", 34),
        ("_thumbnail_id=6", 34),
    ] {
        let c = ctx(&site, &format!("/?p={id}&{query}"));
        rf_frontend::controller::wp(&c, &json!("")).expect("wp()");
        rf_query::conditionals::the_post(&c);
        let post = rf_query::global_post(&c).unwrap();
        let previewed = rf_frontend::head::_set_preview(&c, post.to_value());
        let fields: Vec<String> = ["post_title", "post_content", "post_excerpt"]
            .iter()
            .map(|k| rf_core::php::to_php_string(&previewed[*k]))
            .collect();
        let terms = rf_models::terms::get_the_terms(&c, id, "post_format")
            .unwrap()
            .unwrap()
            .unwrap_or_default();
        let slugs: Vec<String> = terms.iter().map(|t| t.slug.clone()).collect();
        let thumb = rf_core::php::to_php_string(
            &rf_models::meta::get_post_meta(&c, id, "_thumbnail_id", true).unwrap(),
        );
        let foot = rf_models::meta::get_post_meta(&c, id, "footnotes", false).unwrap();
        let rust = format!(
            "{}|{thumb}|{}|{}",
            serde_json::to_string(&slugs).unwrap(),
            serde_json::to_string(&foot).unwrap(),
            fields.join("|")
        );
        let mut set = String::new();
        for kv in query.split('&') {
            let (k, v) = kv.split_once('=').unwrap();
            set.push_str(&format!("$_REQUEST['{k}'] = '{v}'; $_GET['{k}'] = '{v}';"));
        }
        let php = wp_php(
            &site.db,
            &format!(
                "{set} $_SERVER['REQUEST_URI'] = '/?p={id}&{query}'; wp( 'p={id}' ); the_post(); $pv = _set_preview( get_post() ); $t = get_the_terms( {id}, 'post_format' ); echo json_encode( $t ? wp_list_pluck( $t, 'slug' ) : array() ), '|', get_post_meta( {id}, '_thumbnail_id', true ), '|', json_encode( get_post_meta( {id}, 'footnotes', false ) ), '|', $pv->post_title, '|', $pv->post_content, '|', $pv->post_excerpt;"
            ),
        );
        assert_eq!(rust, php, "{query}");
    }
}

fn decode_numeric_entities(s: &str) -> String {
    regex::Regex::new(r"&#(\d+);")
        .unwrap()
        .replace_all(s, |c: &regex::Captures| {
            char::from_u32(c[1].parse().unwrap())
                .map(String::from)
                .unwrap_or_default()
        })
        .into_owned()
}

#[test]
fn comment_template_tags_match_php() {
    let Some(site) = site("rf_test_frontend_ctags", TT5_PRETTY) else {
        return;
    };
    let php_code = "the_post(); $c = get_comment( 1 ); $d = get_comment( 3 ); ob_start(); trackback_rdf(); $rdf = ob_get_clean(); \
        ob_start(); comments_popup_link(); echo '|'; comments_popup_link( 'z', 'o', '% m', 'cls', 'n' ); $pop = ob_get_clean(); \
        echo get_comment_author_email_link( '', '<b>', '</b>', $c ) . '|' . get_comment_author_email_link( 'Mail', '', '', $d ) . '|' \
        . get_comment_author_IP( $d ) . '|' . get_comment_author_url_link( '', '[', ']', $c ) . '|' . get_comment_author_url_link( 'Site', '', '', $d ) . '|' \
        . get_trackback_url() . '|' . $rdf . '|' . $pop;";
    let rust = |c: &Ctx| {
        use rf_frontend::comments::*;
        let a = get_comment(c, 1).unwrap();
        let d = get_comment(c, 3).unwrap();
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}",
            get_comment_author_email_link(c, "", "<b>", "</b>", &a),
            get_comment_author_email_link(c, "Mail", "", "", &d),
            get_comment_author_ip(c, &d),
            get_comment_author_url_link(c, "", "[", "]", &a),
            get_comment_author_url_link(c, "Site", "", "", &d),
            get_trackback_url(c),
            trackback_rdf(c),
            comments_popup_link(c, None, None, None, "", None),
            comments_popup_link(c, Some("z"), Some("o"), Some("% m"), "cls", Some("n")),
        )
    };
    let check = |site: &Site, label: &str| {
        for (uri, id) in [
            ("/busy-discussion/", 76),
            ("/hello-world/", 1),
            ("/filler-post-02/", 19),
            ("/comments-closed/", 54),
            ("/protected-post/", 46),
        ] {
            let uri = if label == "plain" {
                format!("/?p={id}")
            } else {
                uri.to_string()
            };
            let c = ctx(site, &uri);
            rf_frontend::controller::wp(&c, &json!("")).expect("wp()");
            rf_query::conditionals::the_post(&c);
            let php = wp_php(
                &site.db,
                &format!("$_SERVER['REQUEST_URI'] = '{uri}'; wp( 'p={id}' ); {php_code}"),
            );
            // `comment_email` → antispambot() encodes characters at random: compare decoded.
            assert_eq!(
                decode_numeric_entities(&rust(&c)),
                decode_numeric_entities(&php),
                "{label} {uri}"
            );
        }
    };
    check(&site, "pretty");
    wp_php(
        &site.db,
        "global $wp_rewrite; $wp_rewrite->set_permalink_structure(''); flush_rewrite_rules();",
    );
    let site2 = Site {
        db: site.db.clone(),
        app: build_app(&site.db, Default::default()),
        php: PhpServer::start(&site.db, &[]),
        mask: Vec::new(),
    };
    check(&site2, "plain");
}

#[test]
fn front_hook_order_sorting() {
    let mut h = rf_core::hooks::Hooks::new();
    h.add_action("wp_head", "b", 10, |_, _| {});
    h.add_action("wp_head", "a", 10, |_, _| {});
    h.add_action("wp_head", "z", 1, |_, _| {});
    h.add_action("wp_head", "unknown", 10, |_, _| {});
    rf_frontend::order::sort_hook(&mut h, "wp_head", &["a", "b@10"]);
    let ids: Vec<String> = h
        .callback_ids("wp_head")
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids, ["z", "a", "b", "unknown"]);
}
