//! Differential tests: social-link(s), search, loginout, site-logo vs PHP on the same DB
//! copy.

mod common;
use common::*;

fn cases(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn social_links(attrs: &str, inner: &str) -> String {
    format!("<!-- wp:social-links {attrs} --><ul class=\"wp-block-social-links\">{inner}</ul><!-- /wp:social-links -->")
}

#[test]
fn social_link_all_services() {
    let db = "rf_test_blsite_social";
    let Some(app) = app(db, &[]) else { return };
    let mut c: Vec<String> = rf_blocklib_site::social_services::SERVICES
        .iter()
        .map(|(slug, _, _)| format!("<!-- wp:social-link {{\"url\":\"https://example.com/{slug}\",\"service\":\"{slug}\"}} /-->"))
        .collect();
    c.extend(cases(&[
        "<!-- wp:social-link {\"service\":\"wordpress\"} /-->",
        "<!-- wp:social-link {\"url\":\"\",\"service\":\"wordpress\"} /-->",
        "<!-- wp:social-link {\"url\":\"example.com/x\",\"service\":\"unknown-service\"} /-->",
        "<!-- wp:social-link {\"url\":\"//example.com/x\",\"service\":\"github\",\"label\":\"  My <b>Git</b>  \"} /-->",
        "<!-- wp:social-link {\"url\":\"#top\",\"service\":\"chain\",\"rel\":\"me\"} /-->",
        "<!-- wp:social-link {\"url\":\"mailto:someone\",\"service\":\"mail\"} /-->",
        "<!-- wp:social-link {\"url\":\"https://x.com/a?b=c&d=e\",\"service\":\"x\",\"className\":\"extra\"} /-->",
        "<!-- wp:social-link {\"url\":\"https://wordpress.org\"} /-->",
    ]));
    c.push(social_links(
        "{\"openInNewTab\":true,\"showLabels\":true,\"iconColor\":\"contrast\",\"iconColorValue\":\"#111\",\"iconBackgroundColor\":\"base\",\"iconBackgroundColorValue\":\"#fff\",\"className\":\"is-style-logos-only\"}",
        "<!-- wp:social-link {\"url\":\"https://wordpress.org\",\"service\":\"wordpress\"} /--><!-- wp:social-link {\"url\":\"https://github.com\",\"service\":\"github\",\"rel\":\"me\"} /-->",
    ));
    c.push(social_links(
        "{\"size\":\"has-large-icon-size\",\"layout\":{\"type\":\"flex\",\"justifyContent\":\"center\"}}",
        "<!-- wp:social-link {\"url\":\"https://wordpress.org\",\"service\":\"wordpress\",\"label\":\"WP\"} /--><!-- wp:social-link {\"service\":\"github\"} /-->",
    ));
    compare_request("social", &app, db, "/", 0, false, &c);
}

#[test]
fn search_combinations() {
    let db = "rf_test_blsite_search";
    let Some(app) = app(db, &[]) else { return };
    let c = cases(&[
        "<!-- wp:search /-->",
        "<!-- wp:search {\"label\":\"Find\",\"buttonText\":\"Go\",\"placeholder\":\"Type…\"} /-->",
        "<!-- wp:search {\"label\":\"\",\"buttonText\":\"\",\"showLabel\":false} /-->",
        "<!-- wp:search {\"buttonPosition\":\"button-inside\",\"buttonUseIcon\":true} /-->",
        "<!-- wp:search {\"buttonPosition\":\"no-button\",\"buttonUseIcon\":false,\"style\":{\"color\":{\"text\":\"#f00\",\"background\":\"#0f0\"}},\"textColor\":\"contrast\",\"backgroundColor\":\"base\"} /-->",
        "<!-- wp:search {\"buttonPosition\":\"button-only\",\"buttonUseIcon\":true} /-->",
        "<!-- wp:search {\"buttonPosition\":\"button-only\",\"buttonText\":\"Open\",\"label\":\"L\"} /-->",
        "<!-- wp:search {\"width\":50,\"widthUnit\":\"%\",\"query\":{\"post_type\":\"page\",\"x\":\"a\\\"b\"}} /-->",
        "<!-- wp:search {\"width\":250.7,\"widthUnit\":\"px\",\"buttonPosition\":\"button-inside\",\"style\":{\"border\":{\"radius\":\"10px\",\"width\":\"2px\",\"color\":\"#333\",\"style\":\"dashed\"}},\"borderColor\":\"accent-1\"} /-->",
        "<!-- wp:search {\"buttonPosition\":\"button-outside\",\"style\":{\"border\":{\"radius\":{\"topLeft\":\"4px\",\"topRight\":\"var:preset|border-radius|small\",\"bottomLeft\":null,\"bottomRight\":\"0\"},\"top\":{\"color\":\"var:preset|color|contrast\",\"width\":\"1px\"},\"left\":{\"style\":\"solid\"}}}} /-->",
        "<!-- wp:search {\"buttonPosition\":\"button-inside\",\"style\":{\"border\":{\"radius\":{\"topLeft\":\"4px\",\"topRight\":\"var:preset|border-radius|small\",\"bottomRight\":\"0\"}}}} /-->",
        "<!-- wp:search {\"buttonPosition\":\"button-inside\",\"style\":{\"border\":{\"radius\":12}}} /-->",
        "<!-- wp:search {\"style\":{\"typography\":{\"fontSize\":\"20px\",\"fontFamily\":\"serif\",\"letterSpacing\":\"1px\",\"fontWeight\":\"700\",\"fontStyle\":\"italic\",\"lineHeight\":\"1.5\",\"textTransform\":\"uppercase\",\"textDecoration\":\"underline\"}},\"fontSize\":\"large\",\"fontFamily\":\"manrope\"} /-->",
        "<!-- wp:search {\"showLabel\":false,\"style\":{\"typography\":{\"textDecoration\":\"line-through\",\"fontSize\":\"clamp(1rem, 2vw, 3rem)\"}}} /-->",
        "<!-- wp:search {\"gradient\":\"x-grad\",\"style\":{\"color\":{\"gradient\":\"linear-gradient(red,blue)\"}}} /-->",
        "<!-- wp:search {\"tagName\":\"search\"} /-->",
        "<!-- wp:search {\"tagName\":\"div\",\"label\":\"<em>Em</em>\",\"buttonText\":\"<strong>B</strong>\"} /-->",
        "<!-- wp:search {\"className\":\"c1\",\"align\":\"right\",\"style\":{\"spacing\":{\"margin\":{\"top\":\"1em\"}}}} /-->",
    ]);
    compare_request("search /", &app, db, "/", 0, false, &c);
    compare_request("search ?s=", &app, db, "/?s=hello%20%22world%22%20%3Cb%3E", 0, true, &c);
}

#[test]
fn loginout_states() {
    let db = "rf_test_blsite_loginout";
    let Some(app) = app(db, &[]) else { return };
    let c = cases(&[
        "<!-- wp:loginout /-->",
        "<!-- wp:loginout {\"redirectToCurrent\":false} /-->",
        "<!-- wp:loginout {\"displayLoginAsForm\":true} /-->",
        "<!-- wp:loginout {\"displayLoginAsForm\":true,\"redirectToCurrent\":false,\"className\":\"c\"} /-->",
    ]);
    compare_request("loginout logged out", &app, db, "/some/path/?a=b", 0, false, &c);
    compare_request("loginout logged in", &app, db, "/some/path/?a=b", 1, false, &c);
}

const LOGO_SEED: &str = r#"
$id = wp_insert_attachment( array( 'post_title' => 'Logo', 'post_mime_type' => 'image/png', 'post_status' => 'inherit', 'guid' => 'http://127.0.0.1:8081/wp-content/uploads/2024/01/logo.png' ), '2024/01/logo.png' );
update_post_meta( $id, '_wp_attachment_metadata', array( 'width' => 400, 'height' => 200, 'file' => '2024/01/logo.png', 'sizes' => array( 'medium' => array( 'file' => 'logo-300x150.png', 'width' => 300, 'height' => 150, 'mime-type' => 'image/png' ) ), 'image_meta' => array() ) );
update_post_meta( $id, '_wp_attachment_image_alt', 'Alt "text"' );
update_option( 'site_logo', $id );
"#;

#[test]
fn site_logo_with_attachment() {
    let db = "rf_test_blsite_logo";
    let Some(app) = app_seeded(db, &[], LOGO_SEED) else { return };
    let c = cases(&[
        "<!-- wp:site-logo /-->",
        "<!-- wp:site-logo {\"width\":120} /-->",
        "<!-- wp:site-logo {\"width\":120,\"isLink\":false,\"align\":\"center\"} /-->",
        "<!-- wp:site-logo {\"linkTarget\":\"_blank\",\"className\":\"is-style-rounded\"} /-->",
        "<!-- wp:site-logo {\"shouldSyncIcon\":true,\"width\":64} /-->",
    ]);
    compare_request("site-logo /", &app, db, "/", 0, false, &c);
    compare_request("site-logo front", &app, db, "/", 0, true, &c);
}

#[test]
fn site_logo_custom_logo_sync() {
    let db = "rf_test_blsite_logosync";
    let Some(app) = app_seeded(db, &[], LOGO_SEED) else { return };
    let ctx = front_ctx(&app, "/", 0);
    // theme_mod_custom_logo: custom_logo mirrors site_logo.
    let rust = rf_core::php::to_php_string(&rf_theme::get_theme_mod(&ctx, "custom_logo", rf_core::Value::Bool(false)));
    let php = php_eval(db, 0, "echo get_theme_mod( 'custom_logo' );");
    assert_same("get_theme_mod custom_logo", &rust, &php);
    assert!(!rust.is_empty());

    // pre_set_theme_mod_custom_logo: setting custom_logo updates site_logo (Rust writes,
    // PHP reads the same database).
    let ctx = front_ctx(&app, "/", 1);
    rf_theme::set_theme_mod(&ctx, "custom_logo", rf_core::Value::from(12345)).unwrap();
    let php = php_eval(db, 0, "echo get_option( 'site_logo' ), '|', get_theme_mod( 'custom_logo' );");
    assert_eq!(php, "12345|12345");

    // Removing the custom_logo theme mod deletes site_logo (setup_theme hook +
    // update_option_theme_mods_{theme}).
    let ctx = front_ctx(&app, "/", 1);
    rf_theme::remove_theme_mod(&ctx, "custom_logo").unwrap();
    let php = php_eval(db, 0, "var_export( get_option( 'site_logo' ) );");
    assert_eq!(php, "false");

    // And the PHP side agrees when PHP does the same on a fresh value.
    php_eval(db, 1, "set_theme_mod( 'custom_logo', 777 ); remove_theme_mod( 'custom_logo' );");
    let ctx = front_ctx(&app, "/", 0);
    assert_eq!(rf_core::options::get_option(&ctx, "site_logo"), rf_core::Value::Bool(false));
}
