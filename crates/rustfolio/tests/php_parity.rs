//! The fully wired application (every wave-1 crate + glue + per-request bootstrap) compared
//! with the reference PHP WordPress 7.1.5 running on the same database copy.
//!
//! Skipped (with a message) when the dev MySQL server or PHP is unavailable.

mod common;

use common::*;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::{Request, Value, json};

macro_rules! need {
    ($e:expr) => {
        match $e {
            Some(v) => v,
            None => return,
        }
    };
}

#[test]
fn get_option_blogname() {
    let db = "rf_test_rustfolio_option";
    let app = need!(app(db));
    let ctx = front_ctx(&app, "/");
    let rust = rf_core::options::get_option_str(&ctx, "blogname");
    let expected = need!(php(db, 0, "echo get_option('blogname');"));
    assert_same("get_option('blogname')", &rust, &expected);
}

#[test]
fn update_option_runs_sanitize_option() {
    let db = "rf_test_rustfolio_sanitize";
    let app = need!(app(db));
    let cases: &[(&str, &str)] = &[
        ("blogname", "  <b>My</b> \"Site\" & <script>x</script> "),
        ("blogdescription", "Just <em>another</em> site\\'s tagline"),
        ("admin_email", "not an email"),
        ("posts_per_page", "-7"),
        ("default_ping_status", "bogus"),
        ("siteurl", "http://127.0.0.1:8081/ "),
        ("date_format", "<b>F</b> j, Y"),
        ("timezone_string", "Mars/Olympus"),
        ("thumbnail_size_w", "abc"),
        ("WPLANG", "../evil"),
    ];
    // Rust writes through update_option() (→ sanitize_option filters), reads back raw.
    let mut rust = String::new();
    {
        let ctx = front_ctx(&app, "/");
        for (name, value) in cases {
            rf_core::options::update_option(&ctx, name, json!(value), None).unwrap();
        }
    }
    let ctx = front_ctx(&app, "/");
    for (name, _) in cases {
        let v = rf_core::options::get_option(&ctx, name);
        rust.push_str(&format!("{name}={}\n", rf_core::php::to_php_string(&v)));
    }
    // PHP does the same on the same database (after Rust: equal values are no-ops, so
    // PHP's output reflects Rust's stored value unless PHP sanitizes differently).
    let mut code = String::from("$cases = array(");
    for (name, value) in cases {
        code.push_str(&format!("array({}, {}),", php_str(name), php_str(value)));
    }
    code.push_str(
        "); foreach ($cases as $c) { $s = sanitize_option($c[0], $c[1]); echo $c[0], '=', (string) get_option($c[0]) === (string) $s ? $s : ('MISMATCH stored=' . get_option($c[0]) . ' php=' . $s), \"\\n\"; }",
    );
    let expected = need!(php(db, 0, &code));
    assert_same("update_option → sanitize_option", &rust, &expected);
}

/// RustFolio data is never slashed (ARCHITECTURE.md), so the Rust side gets the raw value
/// and PHP gets `wp_slash()`ed input with its output `wp_unslash()`ed.
const KSES_INPUT: &str = r#"<p onclick="evil()">Hi <script>alert(1)</script><a href="javascript:alert(1)" title='t'>x</a> <iframe src="//x"></iframe><img src="a.png" style="color:red;behavior:url(x)" alt="a\b"></p>"#;

fn php_slashed_filter(tag: &str, input: &str) -> String {
    format!("echo wp_unslash(apply_filters('{tag}', wp_slash({})));", php_str(input))
}

#[test]
fn content_save_pre_kses_logged_out_and_admin() {
    let db = "rf_test_rustfolio_kses";
    let app = need!(app(db));
    // Logged out: kses_init() on init → kses_init_filters().
    let ctx = front_ctx(&app, "/");
    let rust = apply_filters_str(&ctx, "content_save_pre", KSES_INPUT, &[]);
    let expected = need!(php(db, 0, &php_slashed_filter("content_save_pre", KSES_INPUT)));
    assert_same("content_save_pre (logged out)", &rust, &expected);

    // Administrator (unfiltered_html): set_current_user → kses_init() → no kses.
    let ctx = rf_core::Ctx::new(app.clone(), Request::get("/"));
    rf_core::hooks::add_filter(&ctx, "determine_current_user", "test", 99, |_, _, _| json!(1));
    rustfolio::bootstrap::bootstrap(&ctx, "index.php").unwrap();
    assert_eq!(ctx.current_user_id(), 1);
    let rust = apply_filters_str(&ctx, "content_save_pre", KSES_INPUT, &[]);
    let expected = need!(php(db, 1, &php_slashed_filter("content_save_pre", KSES_INPUT)));
    assert_same("content_save_pre (admin)", &rust, &expected);
}

const BLOCK_CONTENT: &str = "<!-- wp:paragraph -->\n<p>Hello \"world\" -- it's (c) wordpress... see http://example.com</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:heading -->\n<h2 class=\"wp-block-heading\">A heading</h2>\n<!-- /wp:heading -->\n\n<!-- wp:list -->\n<ul class=\"wp-block-list\"><!-- wp:list-item -->\n<li>One</li>\n<!-- /wp:list-item -->\n\n<!-- wp:list-item -->\n<li>Two</li>\n<!-- /wp:list-item --></ul>\n<!-- /wp:list -->\n\n<!-- wp:separator -->\n<hr class=\"wp-block-separator has-alpha-channel-opacity\"/>\n<!-- /wp:separator -->\n\n<!-- wp:quote -->\n<blockquote class=\"wp-block-quote\"><!-- wp:paragraph -->\n<p>Quoted :-)</p>\n<!-- /wp:paragraph --></blockquote>\n<!-- /wp:quote -->\n\n<!-- wp:shortcode -->\n[unknown_shortcode]\n<!-- /wp:shortcode -->\n\n<!-- wp:html -->\n<div>raw\n\nhtml</div>\n<!-- /wp:html -->";

const CLASSIC_CONTENT: &str = "First paragraph -- with \"quotes\" and Wordpress.\n\nSecond line\nwith a break :)\n\n<ul><li>item</li></ul>\n[gallery ids=\"\"]\nhttp://example.com/x";

/// Every crate is wired, including the wave-3 block library (`core/shortcode` render
/// callback, `block_core_paragraph_add_class`): no PHP behaviour is switched off.
#[test]
fn the_content_blocks_and_classic() {
    let db = "rf_test_rustfolio_content";
    let app = need!(app(db));
    for (name, input) in [("blocks", BLOCK_CONTENT), ("classic", CLASSIC_CONTENT)] {
        let ctx = front_ctx(&app, "/");
        let rust = apply_filters_str(&ctx, "the_content", input, &[]);
        let expected = need!(php(db, 0, &format!("echo apply_filters('the_content', {});", php_str(input))));
        assert_same(&format!("the_content ({name})"), &rust, &expected);
    }
}

#[test]
fn the_title_and_comment_text() {
    let db = "rf_test_rustfolio_title";
    let app = need!(app(db));
    let title = "  \"Hello\" -- it's Wordpress's 2nd... <b>post</b> & more  ";
    let ctx = front_ctx(&app, "/");
    let rust = apply_filters_str(&ctx, "the_title", title, &[json!(1)]);
    let expected = need!(php(db, 0, &format!("echo apply_filters('the_title', {}, 1);", php_str(title))));
    assert_same("the_title", &rust, &expected);

    let comment = "Nice post :) see http://example.com/page and www.example.org\n\nSecond <b>para</b> with <i>unclosed\n-- wordpress";
    let ctx = front_ctx(&app, "/");
    let rust = apply_filters_str(&ctx, "comment_text", comment, &[Value::Null, json!([])]);
    let expected = need!(php(db, 0, &format!("echo apply_filters('comment_text', {}, null, array());", php_str(comment))));
    assert_same("comment_text", &rust, &expected);

    let raw = "<a href=\"http://x\" onclick=\"y\">link</a> <script>bad()</script> <b>ok</b>";
    let ctx = front_ctx(&app, "/");
    let rust = apply_filters_str(&ctx, "pre_comment_content", raw, &[]);
    let expected = need!(php(db, 0, &php_slashed_filter("pre_comment_content", raw)));
    assert_same("pre_comment_content", &rust, &expected);
}

#[test]
fn translations_path() {
    let db = "rf_test_rustfolio_l10n";
    let app = need!(app(db));
    let ctx = front_ctx(&app, "/");
    // A gettext filter (like a plugin's) must run exactly once per call, with the domain.
    for tag in ["gettext", "gettext_with_context", "ngettext", "ngettext_with_context"] {
        rf_core::hooks::add_filter(&ctx, tag, "test", 10, move |_, v, a| {
            let domain = a.last().map(rf_core::php::to_php_string).unwrap_or_default();
            json!(format!("{}[{tag}:{domain}]", rf_core::php::to_php_string(&v)))
        });
    }
    let rust = [
        rf_l10n::__(&ctx, "Maintenance", "default"),
        rf_l10n::_x(&ctx, "Post", "post type singular name", "default"),
        rf_l10n::_n(&ctx, "%s item", "%s items", 2, "default"),
        rf_l10n::__(&ctx, "Hello", "my-plugin"),
        rf_l10n::get_locale(&ctx),
        rf_l10n::determine_locale(&ctx),
        rf_l10n::is_rtl(&ctx).to_string(),
        rf_formatting::util::__(&ctx, "Read more"),
    ]
    .join("\n");
    let expected = need!(php(
        db,
        0,
        r#"foreach (array('gettext','gettext_with_context','ngettext','ngettext_with_context') as $tag) {
            add_filter($tag, function () use ($tag) { $a = func_get_args(); return $a[0] . '[' . $tag . ':' . end($a) . ']'; }, 10, 5);
        }
        echo implode("\n", array(__('Maintenance'), _x('Post', 'post type singular name'), _n('%s item', '%s items', 2),
            __('Hello', 'my-plugin'), get_locale(), determine_locale(), is_rtl() ? 'true' : 'false', __('Read more')));"#
    ));
    assert_same("gettext path", &rust, &expected);
}

#[test]
fn print_styles_and_scripts_front_end() {
    let db = "rf_test_rustfolio_assets";
    let app = need!(app(db));
    let ctx = front_ctx(&app, "/");
    use rf_assets::{scripts, styles};
    styles::wp_enqueue_style_handle(&ctx, "wp-block-library");
    styles::wp_enqueue_style(&ctx, "my-style", "http://127.0.0.1:8081/wp-content/plugins/x/style.css", &["dashicons"], json!("1.2"), "all");
    styles::wp_add_inline_style(&ctx, "my-style", ".x{color:red}");
    scripts::wp_enqueue_script_handle(&ctx, "jquery");
    scripts::wp_enqueue_script_handle(&ctx, "comment-reply");
    scripts::wp_enqueue_script(
        &ctx,
        "my-script",
        "http://127.0.0.1:8081/wp-content/plugins/x/app.js",
        &["wp-i18n", "jquery"],
        json!("3"),
        scripts::ScriptArgs { strategy: Some("defer".into()), ..Default::default() },
    );
    scripts::wp_localize_script(&ctx, "my-script", "myData", json!({"ajaxUrl": "http://127.0.0.1:8081/wp-admin/admin-ajax.php", "n": 3}));
    scripts::wp_add_inline_script(&ctx, "my-script", "console.log(1);", "after");
    let _ = styles::wp_print_styles(&ctx, None);
    let _ = scripts::wp_print_scripts(&ctx, None);
    let rust = ctx.take_output();
    let expected = need!(php(
        db,
        0,
        r#"wp_enqueue_style('wp-block-library');
        wp_enqueue_style('my-style', 'http://127.0.0.1:8081/wp-content/plugins/x/style.css', array('dashicons'), '1.2', 'all');
        wp_add_inline_style('my-style', '.x{color:red}');
        wp_enqueue_script('jquery'); wp_enqueue_script('comment-reply');
        wp_enqueue_script('my-script', 'http://127.0.0.1:8081/wp-content/plugins/x/app.js', array('wp-i18n', 'jquery'), '3', array('strategy' => 'defer'));
        wp_localize_script('my-script', 'myData', array('ajaxUrl' => 'http://127.0.0.1:8081/wp-admin/admin-ajax.php', 'n' => 3));
        wp_add_inline_script('my-script', 'console.log(1);', 'after');
        wp_print_styles(); wp_print_scripts();"#
    ));
    assert_same("wp_print_styles + wp_print_scripts", &normalize_paths(&rust), &normalize_paths(&expected));
}

fn normalize_paths(s: &str) -> String {
    s.replace("127.0.0.1:8082", "127.0.0.1:8081")
}

#[test]
fn global_stylesheet() {
    let db = "rf_test_rustfolio_gstyles";
    let app = need!(app(db));
    let ctx = front_ctx(&app, "/");
    let rust = rf_themejson::wp_get_global_stylesheet(&ctx, &[]);
    let expected = need!(php(db, 0, "echo wp_get_global_stylesheet();"));
    assert_same("wp_get_global_stylesheet()", &rust, &expected);
}

#[test]
fn php_auth_cookie_is_accepted() {
    let db = "rf_test_rustfolio_cookie";
    let app = need!(app(db));
    let out = need!(php(
        db,
        0,
        r#"$exp = time() + 3600;
        echo LOGGED_IN_COOKIE, "\n", wp_generate_auth_cookie(1, $exp, 'logged_in'), "\n", AUTH_COOKIE, "\n", wp_generate_auth_cookie(1, $exp, 'auth');"#
    ));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 4, "{out}");
    let consts = {
        let ctx = rf_core::Ctx::new(app.clone(), Request::get("/"));
        rf_auth::constants::cookie_constants(&ctx)
    };
    assert_eq!(consts.logged_in_cookie, lines[0], "LOGGED_IN_COOKIE");
    assert_eq!(consts.auth_cookie, lines[2], "AUTH_COOKIE");

    // Front end: the logged_in cookie.
    let mut req = Request::get("/");
    req.cookies.insert(lines[0].to_string(), lines[1].to_string());
    let ctx = ctx_for(&app, req, "index.php");
    assert_eq!(ctx.current_user_id(), 1, "front end with PHP logged_in cookie");
    assert_eq!(rf_core::hooks::did_action(&ctx, "set_current_user"), 1);

    // Admin: the auth cookie (wp_validate_auth_cookie() with the 'auth' scheme over http).
    let mut req = Request::get("/wp-admin/");
    req.cookies.insert(lines[2].to_string(), lines[3].to_string());
    let ctx = ctx_for(&app, req, "wp-admin/index.php");
    assert!(ctx.is_admin());
    assert_eq!(ctx.current_user_id(), 1, "admin with PHP auth cookie");

    // A tampered cookie is rejected.
    let mut req = Request::get("/");
    req.cookies.insert(lines[0].to_string(), lines[1].replace('|', "|x"));
    let ctx = ctx_for(&app, req, "index.php");
    assert_eq!(ctx.current_user_id(), 0);
    let _ = apply_filters(&ctx, "noop", Value::Null, &[]);
}

/// Real translations: a `.l10n.php` file loaded into `default` on both sides. Exercises
/// the gettext bridge (crates that translate through the `gettext*` filters, like
/// rf-formatting's `__()`, must get rf-l10n's translation exactly once, and plugin filters
/// must see the translated text).
#[test]
fn translations_loaded_from_file() {
    let db = "rf_test_rustfolio_l10nfile";
    let app = need!(app(db));
    let dir = std::env::temp_dir().join(format!("rustfolio-l10n-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let php_file = r#"<?php
return ['domain' => 'default', 'plural-forms' => 'nplurals=2; plural=(n != 1);', 'language' => 'de_DE', 'messages' => [
  'Read more' => 'Weiterlesen',
  'Maintenance' => 'Wartung',
  "post type singular name\4Post" => 'Beitrag',
  '%s item' => "%s Element\0%s Elemente",
]];
"#;
    std::fs::write(dir.join("de_DE.l10n.php"), php_file).unwrap();
    let mofile = dir.join("de_DE.mo").to_string_lossy().into_owned();

    let ctx = front_ctx(&app, "/");
    assert!(rf_l10n::load_textdomain(&ctx, "default", &mofile, None), "load_textdomain");
    rf_core::hooks::add_filter(&ctx, "gettext", "test", 10, |_, v, a| {
        json!(format!("{}<{}>", rf_core::php::to_php_string(&v), a.first().map(rf_core::php::to_php_string).unwrap_or_default()))
    });
    let rust = [
        rf_l10n::__(&ctx, "Maintenance", "default"),
        rf_formatting::util::__(&ctx, "Read more"),
        rf_l10n::_x(&ctx, "Post", "post type singular name", "default"),
        rf_l10n::_n(&ctx, "%s item", "%s items", 1, "default"),
        rf_l10n::_n(&ctx, "%s item", "%s items", 5, "default"),
        rf_l10n::__(&ctx, "Untranslated", "default"),
    ]
    .join("\n");
    let code = format!(
        r#"load_textdomain('default', {});
        add_filter('gettext', function ($t, $text) {{ return $t . '<' . $text . '>'; }}, 10, 2);
        echo implode("\n", array(__('Maintenance'), __('Read more'), _x('Post', 'post type singular name'),
            _n('%s item', '%s items', 1), _n('%s item', '%s items', 5), __('Untranslated')));"#,
        php_str(&mofile)
    );
    let expected = php(db, 0, &code);
    let _ = std::fs::remove_dir_all(&dir);
    let expected = need!(expected);
    assert_same("translations from a .l10n.php file", &rust, &expected);
}
