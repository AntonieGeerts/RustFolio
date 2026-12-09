//! Full-app parity with PHP for every controller of this crate: anonymous and admin reads,
//! OPTIONS, and write sequences (each test runs on its own fresh clones of `wp_ref`).
//! Only nonces and timestamps are normalized (see `common::normalize`).

mod common;
use common::*;

/// Parse `[admin ][METHOD ]path[ JSON-body]` lines.
fn reqs(spec: &str) -> Vec<Req> {
    let mut out = Vec::new();
    for line in spec.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (admin, mut rest) = match line.strip_prefix("admin ") {
            Some(r) => (true, r),
            None => (false, line),
        };
        let mut method = "GET";
        for m in ["POST ", "PUT ", "PATCH ", "DELETE ", "GET ", "OPTIONS "] {
            if let Some(r) = rest.strip_prefix(m) {
                method = m.trim();
                rest = r;
            }
        }
        let (path, body) = rest.split_once(' ').unwrap_or((rest, ""));
        let mut r = Req::get(path).method(method);
        if !body.is_empty() {
            r = r.json(body);
        }
        if admin {
            r = r.admin();
        }
        out.push(r);
    }
    out
}

/// Every request is sent as anonymous and as admin.
fn both_users(paths: &str) -> String {
    paths.lines().map(str::trim).filter(|l| !l.is_empty()).flat_map(|p| [p.to_string(), format!("admin {p}")]).collect::<Vec<_>>().join("\n")
}

#[test]
fn reads_anonymous_and_admin() {
    let Some(env) = env("rf_test_rrs_reads") else { return };
    let spec = both_users(
        r##"
        /?rest_route=/wp/v2/themes&status=active
        /?rest_route=/wp/v2/themes/twentytwentyfive
        /?rest_route=/wp/v2/themes/nope
        /?rest_route=/wp/v2/plugins
        /?rest_route=/wp/v2/plugins/hello
        /?rest_route=/wp/v2/block-patterns/patterns
        /?rest_route=/wp/v2/block-patterns/categories
        /?rest_route=/wp/v2/menus
        /?rest_route=/wp/v2/menu-items
        /?rest_route=/wp/v2/menu-locations
        /?rest_route=/wp/v2/sidebars
        /?rest_route=/wp/v2/widgets
        /?rest_route=/wp/v2/widget-types
        /?rest_route=/wp/v2/widget-types/block
        /?rest_route=/wp/v2/templates
        /?rest_route=/wp/v2/templates&context=edit
        /?rest_route=/wp/v2/templates/twentytwentyfive//index
        /?rest_route=/wp/v2/templates/lookup&slug=single
        /?rest_route=/wp/v2/template-parts
        /?rest_route=/wp/v2/template-parts/twentytwentyfive//header
        /?rest_route=/wp/v2/global-styles/themes/twentytwentyfive
        /?rest_route=/wp/v2/global-styles/themes/twentytwentyfive/variations
        /?rest_route=/wp/v2/global-styles/themes/nope
        /?rest_route=/wp/v2/font-families
        /?rest_route=/wp/v2/font-collections
        /?rest_route=/wp/v2/font-collections/google-fonts
        /?rest_route=/wp-site-health/v1/tests/https-status
        /?rest_route=/wp-site-health/v1/tests/authorization-header
        /?rest_route=/wp-site-health/v1/tests/dotorg-communication
        /?rest_route=/wp/v2/pattern-directory/patterns
        /?rest_route=/wp/v2/block-directory/search&term=foo
        /?rest_route=/wp-block-editor/v1/url-details&url=https://example.com
        /?rest_route=/wp-block-editor/v1/navigation-fallback
        /?rest_route=/wp/v2/view-config
        OPTIONS /?rest_route=/wp/v2/templates
        OPTIONS /?rest_route=/wp/v2/menus
        OPTIONS /?rest_route=/wp/v2/widgets
        OPTIONS /?rest_route=/wp/v2/font-families
        "##,
    );
    // Anonymous only: the admin theme list also contains RustFolio's own bundled theme.
    let anon = "/?rest_route=/wp/v2/themes";
    assert_all_same(&env, &reqs(&format!("{spec}\n{anon}")));
}

#[test]
fn menus_writes() {
    let Some(env) = env("rf_test_rrs_menus") else { return };
    assert_all_same(
        &env,
        &reqs(
            r##"
            admin POST /?rest_route=/wp/v2/menus {"name":"Main","description":"d","auto_add":true}
            admin POST /?rest_route=/wp/v2/menus {"name":"Main"}
            admin /?rest_route=/wp/v2/menus&context=edit
            admin POST /?rest_route=/wp/v2/menu-items {"title":"Home","url":"http://127.0.0.1:8081/","menus":2,"status":"publish"}
            admin POST /?rest_route=/wp/v2/menu-items {"title":"Bad","url":"javascript:alert(1)","menus":2}
            admin /?rest_route=/wp/v2/menu-items&menus=2&context=edit
            /?rest_route=/wp/v2/menu-items&menus=2
            admin DELETE /?rest_route=/wp/v2/menus/2&force=true
            admin /?rest_route=/wp/v2/menus
            "##,
        ),
    );
}

#[test]
fn widgets_writes() {
    let Some(env) = env("rf_test_rrs_widgets") else { return };
    assert_all_same(
        &env,
        &reqs(
            r##"
            admin /?rest_route=/wp/v2/sidebars&context=edit
            admin POST /?rest_route=/wp/v2/widget-types/block/encode {"instance":{},"form_data":"widget-block[1][content]=<p>x</p>"}
            admin /?rest_route=/wp/v2/widgets&context=edit
            "##,
        ),
    );
}

#[test]
fn templates_writes() {
    let Some(env) = env("rf_test_rrs_templates") else { return };
    assert_all_same(
        &env,
        &reqs(
            r##"
            admin POST /?rest_route=/wp/v2/templates {"slug":"my-tpl","title":"Mine","content":"<!-- wp:paragraph --><p>x</p><!-- /wp:paragraph -->"}
            admin /?rest_route=/wp/v2/templates/twentytwentyfive//my-tpl&context=edit
            admin POST /?rest_route=/wp/v2/templates/twentytwentyfive//my-tpl {"title":"Mine 2"}
            admin /?rest_route=/wp/v2/templates/twentytwentyfive//my-tpl/revisions
            admin /?rest_route=/wp/v2/templates/twentytwentyfive//my-tpl/autosaves
            admin DELETE /?rest_route=/wp/v2/templates/twentytwentyfive//my-tpl&force=true
            admin /?rest_route=/wp/v2/templates/twentytwentyfive//my-tpl
            "##,
        ),
    );
}

#[test]
fn global_styles_writes() {
    let Some(env) = env("rf_test_rrs_gs") else { return };
    assert_all_same(
        &env,
        &reqs(
            r##"
            admin /?rest_route=/wp/v2/themes&status=active&_fields=_links
            admin /?rest_route=/wp/v2/global-styles/5
            admin /?rest_route=/wp/v2/global-styles/5&context=edit
            /?rest_route=/wp/v2/global-styles/5
            admin POST /?rest_route=/wp/v2/global-styles/5 {"styles":{"color":{"background":"#ff0000"},"css":"p{color:red}"},"title":"Custom"}
            admin POST /?rest_route=/wp/v2/global-styles/5 {"settings":{"color":{"custom":false}}}
            admin POST /?rest_route=/wp/v2/global-styles/5 {"styles":{"css":"p{}</style>"}}
            admin POST /?rest_route=/wp/v2/global-styles/5 {"styles":{"css":"p{}</sty"}}
            admin /?rest_route=/wp/v2/global-styles/5/revisions
            admin /?rest_route=/wp/v2/global-styles/5/revisions&per_page=1&page=3
            admin /?rest_route=/wp/v2/global-styles/5/revisions/6
            /?rest_route=/wp/v2/global-styles/5/revisions
            admin OPTIONS /?rest_route=/wp/v2/global-styles/5
            "##,
        ),
    );
}

#[test]
fn fonts_writes() {
    let Some(env) = env("rf_test_rrs_fonts") else { return };
    assert_all_same(
        &env,
        &reqs(
            r##"
            admin POST /?rest_route=/wp/v2/font-families {"font_family_settings":"{\"name\":\"My Font\",\"slug\":\"my-font\",\"fontFamily\":\"My Font, sans-serif\",\"preview\":\"http://example.com/p.png\"}"}
            admin POST /?rest_route=/wp/v2/font-families {"font_family_settings":"{\"name\":\"My Font\",\"slug\":\"my-font\",\"fontFamily\":\"My Font\"}"}
            admin POST /?rest_route=/wp/v2/font-families {"font_family_settings":"{\"name\":\"\",\"slug\":\"x\",\"fontFamily\":\"x\"}"}
            admin POST /?rest_route=/wp/v2/font-families {"font_family_settings":"nojson"}
            admin POST /?rest_route=/wp/v2/font-families/5/font-faces {"font_face_settings":"{\"fontFamily\":\"My Font\",\"fontWeight\":\"bold\",\"fontStyle\":\"italic\",\"src\":\"http://127.0.0.1:8081/f.woff2\"}"}
            admin POST /?rest_route=/wp/v2/font-families/5/font-faces {"font_face_settings":"{\"fontFamily\":\"My Font\",\"src\":\"relative.woff\"}"}
            admin POST /?rest_route=/wp/v2/font-families/5/font-faces {"font_face_settings":"{\"fontFamily\":\"My Font\",\"fontWeight\":400,\"src\":[\"http://127.0.0.1:8081/g.woff2\"]}"}
            admin /?rest_route=/wp/v2/font-families&_embed=1
            admin /?rest_route=/wp/v2/font-families/5/font-faces
            admin /?rest_route=/wp/v2/font-families/99/font-faces/6
            admin POST /?rest_route=/wp/v2/font-families/5 {"font_family_settings":"{\"name\":\"Renamed\"}"}
            admin POST /?rest_route=/wp/v2/font-families/5 {"font_family_settings":"{\"slug\":\"new\"}"}
            admin DELETE /?rest_route=/wp/v2/font-families/5/font-faces/6
            admin DELETE /?rest_route=/wp/v2/font-families/5/font-faces/6&force=true
            admin DELETE /?rest_route=/wp/v2/font-families/5&force=true
            admin /?rest_route=/wp/v2/font-families/5/font-faces
            "##,
        ),
    );
}

#[test]
fn abilities_icons_view_config() {
    let Some(env) = env("rf_test_rrs_abilities") else { return };
    let spec = both_users(
        r##"
        /?rest_route=/wp-abilities/v1/categories
        /?rest_route=/wp-abilities/v1/categories&per_page=1&page=2
        /?rest_route=/wp-abilities/v1/categories/site
        /?rest_route=/wp-abilities/v1/categories/nope
        /?rest_route=/wp-abilities/v1/abilities
        /?rest_route=/wp-abilities/v1/abilities&context=embed
        /?rest_route=/wp-abilities/v1/abilities&category=SITE&per_page=1&page=2
        /?rest_route=/wp-abilities/v1/abilities&namespace=core/
        /?rest_route=/wp-abilities/v1/abilities&meta[annotations][readonly]=true
        /?rest_route=/wp-abilities/v1/abilities&meta[public]=1
        /?rest_route=/wp-abilities/v1/abilities&meta=x
        /?rest_route=/wp-abilities/v1/abilities&page=9
        /?rest_route=/wp-abilities/v1/abilities&_fields=name,label
        /?rest_route=/wp-abilities/v1/abilities/core/get-user-info
        /?rest_route=/wp-abilities/v1/abilities/core/get-site-info&context=edit&_embed=1
        /?rest_route=/wp-abilities/v1/abilities/core/nope
        /?rest_route=/wp-abilities/v1/abilities/core/get-site-info/run
        /?rest_route=/wp-abilities/v1/abilities/core/get-site-info/run&input[fields][]=language&input[fields][]=name&input[fields][]=name
        /?rest_route=/wp-abilities/v1/abilities/core/get-site-info/run&input[fields][]=bogus
        /?rest_route=/wp-abilities/v1/abilities/core/get-site-info/run&input[other]=1
        /?rest_route=/wp-abilities/v1/abilities/core/get-site-info/run&input=abc
        /?rest_route=/wp-abilities/v1/abilities/core/get-user-info/run
        /?rest_route=/wp-abilities/v1/abilities/core/get-user-info/run&input[fields][]=roles&input[fields][]=id
        /?rest_route=/wp-abilities/v1/abilities/core/get-environment-info/run
        /?rest_route=/wp-abilities/v1/abilities/core/nope/run
        /?rest_route=/wp/v2/icons
        /?rest_route=/wp/v2/icons&search=ARROW-down
        /?rest_route=/wp/v2/icons/core
        /?rest_route=/wp/v2/icons/nope
        /?rest_route=/wp/v2/icons/core/arrow-down-left
        /?rest_route=/wp/v2/icons/core/nope
        /?rest_route=/wp/v2/icon-collections
        /?rest_route=/wp/v2/icon-collections/core
        /?rest_route=/wp/v2/icon-collections/nope
        /?rest_route=/wp/v2/view-config&kind=postType&name=page
        /?rest_route=/wp/v2/view-config&kind=postType&name=post
        /?rest_route=/wp/v2/view-config&kind=postType&name=wp_block
        /?rest_route=/wp/v2/view-config&kind=postType&name=wp_template_part
        /?rest_route=/wp/v2/view-config&kind=postType&name=wp_template
        /?rest_route=/wp/v2/view-config&kind=postType&name=nope
        /?rest_route=/wp/v2/view-config&kind=taxonomy&name=category
        /?rest_route=/wp/v2/view-config&kind=root&name=site
        /?rest_route=/wp/v2/view-config&kind=root
        /?rest_route=/wp/v2/view-config&kind=foo&name=bar
        "##,
    );
    let admin = r##"
        admin POST /?rest_route=/wp-abilities/v1/abilities/core/get-site-info/run {"input":{}}
        admin DELETE /?rest_route=/wp-abilities/v1/abilities/core/get-site-info/run
        admin PUT /?rest_route=/wp-abilities/v1/abilities/core/get-site-info/run {"input":{"fields":["name"]}}
        "##;
    assert_all_same(&env, &reqs(&format!("{spec}\n{admin}")));
}

#[test]
fn menus_pagination_and_items() {
    let Some(env) = env("rf_test_rrs_menupage") else { return };
    assert_all_same(
        &env,
        &reqs(
            r##"
            admin POST /?rest_route=/wp/v2/menus {"name":"One"}
            admin POST /?rest_route=/wp/v2/menus {"name":"Two"}
            admin POST /?rest_route=/wp/v2/menus {"name":"Three"}
            admin /?rest_route=/wp/v2/menus&per_page=1&page=2
            admin /?rest_route=/wp/v2/menus&per_page=2&page=1&orderby=name
            admin POST /?rest_route=/wp/v2/menu-items {"title":"Pages","type":"post_type_archive","object":"page","menus":2,"status":"publish"}
            admin POST /?rest_route=/wp/v2/menu-items {"title":"Posts","type":"post_type_archive","object":"post","menus":2,"status":"publish"}
            admin POST /?rest_route=/wp/v2/menu-items {"title":"Link","url":"http://example.com/","menus":2,"status":"publish","menu_order":0}
            admin POST /?rest_route=/wp/v2/menu-items {"title":"Draft","url":"http://example.com/d","menus":2}
            admin /?rest_route=/wp/v2/menu-items&menus=2&context=edit
            admin /?rest_route=/wp/v2/menu-items&menus=2&per_page=1&page=2
            /?rest_route=/wp/v2/menu-items&menus=2
            admin /?rest_route=/wp/v2/menus/2&context=edit
            "##,
        ),
    );
}

#[test]
fn widgets_order_and_fresh_site() {
    let Some(env) = env("rf_test_rrs_widgetorder") else { return };
    env.set_option("fresh_site", "1");
    assert_all_same(
        &env,
        &reqs(
            r##"
            admin POST /?rest_route=/wp/v2/widgets {"id_base":"block","sidebar":"wp_inactive_widgets","instance":{"raw":{"content":"<p>a</p>"}}}
            admin POST /?rest_route=/wp/v2/widgets {"id_base":"block","sidebar":"wp_inactive_widgets","instance":{"raw":{"content":"<p>b</p>"}}}
            admin /?rest_route=/wp/v2/sidebars/wp_inactive_widgets&context=edit
            admin /?rest_route=/wp/v2/widgets&context=edit
            "##,
        ),
    );
    let sql = "SELECT option_value FROM wp_options WHERE option_name IN ('fresh_site', 'sidebars_widgets', 'widget_block') ORDER BY option_name";
    let (p, x) = env.col_both(sql);
    assert_eq!(p, x);
    assert_eq!(p.first().map(String::as_str), Some("0"));
}

#[test]
fn pretty_permalinks_twentytwentyfour() {
    let opts = [("permalink_structure", "/%postname%/"), ("template", "twentytwentyfour"), ("stylesheet", "twentytwentyfour")];
    let Some(env) = env_with("rf_test_rrs_pretty", &opts) else { return };
    let spec = both_users(
        r##"
        /wp-json/wp/v2/templates
        /wp-json/wp/v2/templates/twentytwentyfour//home
        /wp-json/wp/v2/template-parts?area=header
        /wp-json/wp/v2/global-styles/themes/twentytwentyfour/variations
        /wp-json/wp/v2/block-patterns/patterns
        /wp-json/wp/v2/menu-locations
        /wp-json/wp-abilities/v1/abilities?per_page=1&page=2
        "##,
    );
    assert_all_same(&env, &reqs(&spec));
}

#[test]
fn collection_pagination_links() {
    let Some(env) = env("rf_test_rrs_paging") else { return };
    assert_all_same(
        &env,
        &reqs(
            r##"
            admin POST /?rest_route=/wp/v2/font-families {"font_family_settings":"{\"name\":\"A\",\"slug\":\"a\",\"fontFamily\":\"A\"}"}
            admin POST /?rest_route=/wp/v2/font-families {"font_family_settings":"{\"name\":\"B\",\"slug\":\"b\",\"fontFamily\":\"B\"}"}
            admin /?rest_route=/wp/v2/font-families&per_page=1&page=2
            admin /?rest_route=/wp/v2/font-families&per_page=1&slug[]=a&slug[]=b&_fields=id,name
            admin POST /?rest_route=/wp/v2/templates {"slug":"pg","title":"Pg","content":"<p>1</p>"}
            admin POST /?rest_route=/wp/v2/templates/twentytwentyfive//pg {"content":"<p>2</p>"}
            admin POST /?rest_route=/wp/v2/templates/twentytwentyfive//pg {"content":"<p>3</p>"}
            admin /?rest_route=/wp/v2/templates/twentytwentyfive//pg/revisions&per_page=1&page=2
            "##,
        ),
    );
}
