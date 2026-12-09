//! Compare rf-assets output with the reference PHP WordPress 7.1.5.
//!
//! The PHP side runs `/var/www/wprust/reference/wp-eval` (siteurl `127.0.0.1:8082`, database
//! `wp_eval`) through `php -r`; the Rust side runs on a clone of `wp_ref` (siteurl
//! `127.0.0.1:8081`). Hosts, nonces and timestamps are normalized before comparing.
//! Tests are skipped (with a message) when PHP, the reference install or MySQL is missing.

use rf_assets::{env, loader, output, script_modules, scripts, styles};
use rf_core::http::Request;
use rf_core::{App, Ctx, Value, json};
use std::process::Command;
use std::sync::Arc;

const REF_LOAD: &str = "/var/www/wprust/reference/wp-eval/wp-load.php";

fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(
        &"127.0.0.1:3307".parse().unwrap(),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

/// Run PHP inside the reference install. `admin` defines `WP_ADMIN` (post-new.php).
fn php(admin: bool, code: &str) -> Option<String> {
    if !std::path::Path::new(REF_LOAD).exists() {
        return None;
    }
    php_as(admin, 0, code)
}

/// [`php`] as the given user (0 = logged out).
fn php_as(admin: bool, user: u64, code: &str) -> Option<String> {
    if !std::path::Path::new(REF_LOAD).exists() {
        return None;
    }
    // Pre-initialized hook: the user is known before `$wp_scripts` is built during init.
    let user_def = if user > 0 {
        format!(
            "$GLOBALS[\"wp_filter\"][\"determine_current_user\"][99][\"rf\"] = array(\"function\" => function() {{ return {user}; }}, \"accepted_args\" => 1);"
        )
    } else {
        String::new()
    };
    let (uri, admin_def) = if admin {
        ("/wp-admin/post-new.php", "define(\"WP_ADMIN\", true);")
    } else {
        ("/", "define(\"WP_USE_THEMES\", false);")
    };
    let prog = format!(
        "$_SERVER[\"HTTP_HOST\"]=\"127.0.0.1:8082\"; $_SERVER[\"REQUEST_URI\"]=\"{uri}\"; $_SERVER[\"SERVER_NAME\"]=\"127.0.0.1\"; $_SERVER[\"PHP_SELF\"]=\"{uri}\";\n{admin_def}\n{user_def}\nrequire \"{REF_LOAD}\";\neval($argv[1]);"
    );
    let out = Command::new("php")
        .args(["-d", "display_errors=stderr", "-r", &prog, "--", code])
        .output()
        .ok()?;
    if !out.status.success() {
        eprintln!("php failed: {}", String::from_utf8_lossy(&out.stderr));
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn normalize(s: &str) -> String {
    let s = s.replace("127.0.0.1:8082", "127.0.0.1:8081");
    let s = s.replace("/var/www/wprust/reference/wp-eval/", "ABSPATH/");
    let web = rf_core::testing::web_root().to_string_lossy().into_owned();
    let s = s.replace(&format!("{web}/"), "ABSPATH/");
    let nonce = regex::Regex::new(r#"(\\*")[0-9a-f]{10}(\\*")"#).unwrap();
    let s = nonce.replace_all(&s, "${1}NONCE${2}");
    let time = regex::Regex::new(r#"(time\\*"\s*:\s*\\*")\d+"#).unwrap();
    time.replace_all(&s, "${1}TIME").into_owned()
}

fn app(name: &str) -> Option<Arc<App>> {
    app_with(name, |_| {})
}

fn app_with(name: &str, extra: impl FnOnce(&mut rf_core::AppBuilder)) -> Option<Arc<App>> {
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return None;
    }
    let mut b = rf_core::testing::test_builder(&format!("rf_test_assets_{name}"));
    rf_assets::register(&mut b);
    {
        let p = env::providers_mut(&mut b);
        p.create_nonce = Some(Arc::new(|_, _| "0123456789".into()));
        p.is_block_theme = Some(Arc::new(|_| true));
        p.theme_has_theme_json = Some(Arc::new(|_| true));
    }
    // `_add_default_theme_supports()` for block themes.
    b.hooks.add_filter(
        "should_load_separate_core_block_assets",
        "__return_true",
        10,
        |_, _, _| json!(true),
    );
    b.hooks.add_filter(
        "should_load_block_assets_on_demand",
        "__return_true",
        10,
        |_, _, _| json!(true),
    );
    extra(&mut b);
    Some(b.build())
}

fn ctx(app: &Arc<App>, path: &str) -> Ctx {
    let ctx = Ctx::new(app.clone(), Request::get(path));
    rf_core::hooks::do_action(&ctx, "init", &[]);
    ctx
}

fn diff(php_out: &str, rust_out: &str) {
    let a = normalize(php_out);
    let b = normalize(rust_out);
    if std::env::var("RF_ASSETS_DUMP").is_ok() {
        eprintln!(
            "----- php ({} bytes) -----\n{a}\n----- rust ({} bytes) -----\n{b}",
            a.len(),
            b.len()
        );
    }
    if a != b {
        let al: Vec<&str> = a.lines().collect();
        let bl: Vec<&str> = b.lines().collect();
        for i in 0..al.len().max(bl.len()) {
            let x = al.get(i).copied().unwrap_or("<none>");
            let y = bl.get(i).copied().unwrap_or("<none>");
            if x != y {
                panic!(
                    "first difference at line {}:\nphp : {}\nrust: {}",
                    i + 1,
                    &x[..x.len().min(600)],
                    &y[..y.len().min(600)]
                );
            }
        }
    }
}

const DUMP_PHP: &str = r#"
$o = array();
foreach ( $deps->registered as $h => $d ) {
    $o[ $h ] = array( $d->src, array_values( $d->deps ), $d->ver, $d->args, (object) $d->extra, $d->textdomain, $d->translations_path );
}
echo json_encode( $o, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE );
"#;

fn dump(
    reg: &indexmap::IndexMap<String, Arc<rf_assets::dependencies::Dependency>>,
) -> serde_json::Map<String, Value> {
    reg.iter()
        .map(|(h, d)| {
            let extra: serde_json::Map<String, Value> = d
                .extra
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            (
                h.clone(),
                json!([
                    d.src,
                    d.deps,
                    d.ver,
                    d.args,
                    extra,
                    d.textdomain,
                    d.translations_path
                ]),
            )
        })
        .collect()
}

/// Handles PHP registers through other subsystems (block types, theme, widgets).
/// Per-block style handles are ours (`register_core_block_style_handles`), except the ones
/// `register_block_style_handle()` creates while rf-blocks registers the block types.
fn foreign_handle(h: &str) -> bool {
    matches!(
        h,
        "wp-block-page-list-item"
            | "wp-block-page-list-item-editor"
            | "wp-block-post-comments-form"
    ) || h.contains("-view")
        || h.contains("-editor-script")
        || h.contains("-editor-style")
        || h.starts_with("twentytwentyfive")
}

fn compare_registered(php_json: &str, rust: serde_json::Map<String, Value>) {
    let php_map: serde_json::Map<String, Value> =
        serde_json::from_str(&normalize(php_json)).expect("php json");
    let rust: serde_json::Map<String, Value> =
        serde_json::from_str(&normalize(&serde_json::to_string(&rust).unwrap())).unwrap();
    let mut errors = Vec::new();
    for (h, v) in &rust {
        match php_map.get(h) {
            None => errors.push(format!("{h}: registered in Rust only")),
            Some(p) if p != v => {
                errors.push(format!("{h}:\n  php : {}\n  rust: {}", p, v));
            }
            _ => {}
        }
    }
    for h in php_map.keys() {
        if !rust.contains_key(h) && !foreign_handle(h) {
            errors.push(format!("{h}: registered in PHP only"));
        }
    }
    let rust_keys: Vec<&String> = rust.keys().collect();
    let php_keys: Vec<&String> = php_map.keys().filter(|k| rust.contains_key(*k)).collect();
    if rust_keys != php_keys {
        let first = rust_keys
            .iter()
            .zip(php_keys.iter())
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        errors.push(format!(
            "registration order differs at {first}:\n  php : {:?}\n  rust: {:?}",
            &php_keys[first..(first + 8).min(php_keys.len())],
            &rust_keys[first..(first + 8).min(rust_keys.len())]
        ));
    }
    assert!(
        errors.is_empty(),
        "{} differences:\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn registered_scripts_front() {
    let Some(app) = app("reg_front") else { return };
    let Some(p) = php(false, &format!("$deps = wp_scripts();{DUMP_PHP}")) else {
        return;
    };
    let c = ctx(&app, "/");
    let rc = scripts::wp_scripts(&c);
    let r = dump(&rc.borrow().deps.registered);
    compare_registered(&p, r);
}

#[test]
fn registered_scripts_admin() {
    let Some(app) = app("reg_admin") else { return };
    let Some(p) = php(true, &format!("$deps = wp_scripts();{DUMP_PHP}")) else {
        return;
    };
    let c = ctx(&app, "/wp-admin/post-new.php");
    let rc = scripts::wp_scripts(&c);
    let r = dump(&rc.borrow().deps.registered);
    compare_registered(&p, r);
}

#[test]
fn registered_styles_front() {
    let Some(app) = app("reg_styles") else { return };
    let Some(p) = php(false, &format!("$deps = wp_styles();{DUMP_PHP}")) else {
        return;
    };
    let c = ctx(&app, "/");
    let rc = styles::wp_styles(&c);
    let r = dump(&rc.borrow().deps.registered);
    compare_registered(&p, r);
}

#[test]
fn registered_styles_admin() {
    let Some(app) = app("reg_styles_admin") else {
        return;
    };
    let Some(p) = php(true, &format!("$deps = wp_styles();{DUMP_PHP}")) else {
        return;
    };
    let c = ctx(&app, "/wp-admin/post-new.php");
    let rc = styles::wp_styles(&c);
    let r = dump(&rc.borrow().deps.registered);
    compare_registered(&p, r);
}

const FRONT_ENQUEUE_PHP: &str = r#"
wp_enqueue_script( 'wp-api-fetch' ); wp_enqueue_script( 'comment-reply' ); wp_enqueue_style( 'wp-block-library' );
wp_enqueue_script( 'jquery-ui-datepicker' ); wp_enqueue_style( 'dashicons' ); wp_enqueue_script( 'moment' );
wp_enqueue_script( 'wp-date' ); wp_enqueue_script( 'wp-preferences' ); wp_enqueue_script( 'mediaelement' );
wp_enqueue_script( 'wp-embed' ); wp_enqueue_script( 'heartbeat' ); wp_enqueue_script( 'password-strength-meter' );
wp_enqueue_style( 'wp-block-paragraph' ); wp_enqueue_style( 'wp-block-button' );
wp_add_inline_style( 'dashicons', '.x{color:red}' );
wp_add_inline_script( 'moment', 'console.log("before");', 'before' );
wp_localize_script( 'comment-reply', 'myL10n', array( 'a' => 'b</script>', 'n' => 1 ) );
"#;

fn front_enqueue_rust(c: &Ctx) {
    for h in [
        "wp-api-fetch",
        "comment-reply",
        "jquery-ui-datepicker",
        "moment",
        "wp-date",
        "wp-preferences",
        "mediaelement",
        "wp-embed",
        "heartbeat",
        "password-strength-meter",
    ] {
        scripts::wp_enqueue_script_handle(c, h);
    }
    // Same order as the PHP snippet (styles and scripts are independent queues).
    for h in [
        "wp-block-library",
        "dashicons",
        "wp-block-paragraph",
        "wp-block-button",
    ] {
        styles::wp_enqueue_style_handle(c, h);
    }
    styles::wp_add_inline_style(c, "dashicons", ".x{color:red}");
    scripts::wp_add_inline_script(c, "moment", "console.log(\"before\");", "before");
    scripts::wp_localize_script(
        c,
        "comment-reply",
        "myL10n",
        json!({"a": "b</script>", "n": 1}),
    );
}

#[test]
fn front_head_and_footer() {
    let Some(app) = app("front_print") else {
        return;
    };
    let code = format!(
        "{FRONT_ENQUEUE_PHP} ob_start(); wp_print_styles(); print_head_scripts(); echo \"=====FOOTER=====\\n\"; _wp_footer_scripts(); echo ob_get_clean();"
    );
    let Some(p) = php(false, &code) else { return };
    let c = ctx(&app, "/");
    front_enqueue_rust(&c);
    let out = output::capture(&c, || {
        styles::wp_print_styles(&c, None);
        loader::print_head_scripts(&c);
        output::echo(&c, "=====FOOTER=====\n");
        loader::_wp_footer_scripts(&c);
    });
    diff(&p, &out);
}

#[test]
fn front_maybe_inline_styles() {
    let Some(app) = app("front_inline") else {
        return;
    };
    let code = format!(
        "{FRONT_ENQUEUE_PHP} ob_start(); wp_maybe_inline_styles(); wp_print_styles(); echo ob_get_clean();"
    );
    let Some(p) = php(false, &code) else { return };
    let c = ctx(&app, "/");
    front_enqueue_rust(&c);
    let out = output::capture(&c, || {
        loader::wp_maybe_inline_styles(&c);
        styles::wp_print_styles(&c, None);
    });
    diff(&p, &out);
}

const ADMIN_ENQUEUE_PHP: &str = r#"
wp_enqueue_script( 'wp-edit-post' ); wp_enqueue_style( 'wp-edit-post' ); wp_enqueue_script( 'common' );
wp_enqueue_style( 'common' ); wp_enqueue_style( 'forms' ); wp_enqueue_script( 'utils' ); wp_enqueue_script( 'heartbeat' );
wp_enqueue_script( 'wp-format-library' ); wp_enqueue_style( 'wp-format-library' ); wp_enqueue_script( 'media-upload' );
"#;

#[test]
fn admin_concatenated_printing() {
    let Some(app) = app("admin_print") else {
        return;
    };
    let code = format!(
        "{ADMIN_ENQUEUE_PHP} ob_start(); print_admin_styles(); print_head_scripts(); echo \"=====FOOTER=====\\n\"; _wp_footer_scripts(); echo ob_get_clean();"
    );
    let Some(p) = php(true, &code) else { return };
    let c = ctx(&app, "/wp-admin/post-new.php");
    for h in [
        "wp-edit-post",
        "common",
        "utils",
        "heartbeat",
        "wp-format-library",
        "media-upload",
    ] {
        scripts::wp_enqueue_script_handle(&c, h);
    }
    for h in ["wp-edit-post", "common", "forms", "wp-format-library"] {
        styles::wp_enqueue_style_handle(&c, h);
    }
    let out = output::capture(&c, || {
        loader::print_admin_styles(&c);
        loader::print_head_scripts(&c);
        output::echo(&c, "=====FOOTER=====\n");
        loader::_wp_footer_scripts(&c);
    });
    diff(&p, &out);
}

#[test]
fn script_modules_front() {
    let Some(app) = app("modules") else { return };
    let code = r#"
        wp_scripts();
        wp_enqueue_script_module( '@wordpress/block-library/navigation/view' );
        wp_enqueue_script_module( '@wordpress/block-library/image/view' );
        wp_register_script_module( 'my/mod', 'http://x.test/mod.js', array( '@wordpress/interactivity', array( 'id' => '@wordpress/a11y', 'import' => 'dynamic' ) ), '1.0' );
        wp_enqueue_script_module( 'my/mod' );
        $m = wp_script_modules();
        ob_start(); $m->print_import_map(); $m->print_script_module_preloads(); echo "=====\n"; $m->print_enqueued_script_modules(); $m->print_script_module_data(); $m->print_a11y_script_module_html(); echo ob_get_clean();
    "#;
    let Some(p) = php(false, code) else { return };
    let c = ctx(&app, "/");
    scripts::wp_scripts(&c);
    script_modules::wp_enqueue_script_module_id(&c, "@wordpress/block-library/navigation/view");
    script_modules::wp_enqueue_script_module_id(&c, "@wordpress/block-library/image/view");
    script_modules::wp_register_script_module(
        &c,
        "my/mod",
        "http://x.test/mod.js",
        vec![
            script_modules::ModuleDependency::static_("@wordpress/interactivity"),
            script_modules::ModuleDependency::dynamic("@wordpress/a11y"),
        ],
        json!("1.0"),
        Default::default(),
    );
    script_modules::wp_enqueue_script_module_id(&c, "my/mod");
    let out = output::capture(&c, || {
        script_modules::with_script_modules(&c, (), |m| {
            m.print_import_map(&c);
            m.print_script_module_preloads(&c);
        });
        output::echo(&c, "=====\n");
        script_modules::with_script_modules(&c, (), |m| {
            m.print_enqueued_script_modules(&c);
            m.print_script_module_data(&c);
            m.print_a11y_script_module_html(&c);
        });
    });
    diff(&p, &out);
}

#[test]
fn emoji_detection_script() {
    let Some(app) = app("emoji") else { return };
    let Some(p) = php(
        false,
        "ob_start(); _print_emoji_detection_script(); echo ob_get_clean();",
    ) else {
        return;
    };
    let c = ctx(&app, "/");
    let out = output::capture(&c, || loader::_print_emoji_detection_script(&c));
    diff(&p, &out);
}

#[test]
fn load_scripts_etag() {
    let Some(app) = app("etag") else { return };
    let code = r#"$s = wp_scripts(); echo $s->get_etag( array( 'jquery-core', 'jquery-migrate', 'utils', 'wp-hooks', 'nope' ) ), "\n";
        $st = wp_styles(); echo $st->get_etag( array( 'dashicons', 'common', 'colors' ) );"#;
    let Some(p) = php(true, code) else { return };
    let c = ctx(&app, "/wp-admin/post-new.php");
    let load: Vec<String> = ["jquery-core", "jquery-migrate", "utils", "wp-hooks", "nope"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let a = scripts::wp_scripts(&c).borrow().deps.get_etag(&load);
    let load: Vec<String> = ["dashicons", "common", "colors"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let b = styles::wp_styles(&c).borrow().deps.get_etag(&load);
    diff(&p, &format!("{a}\n{b}"));
}

#[test]
fn admin_colors_datepicker_palette_tinymce() {
    let Some(app) = app("admin_misc") else { return };
    let code = r#"
        register_admin_color_schemes();
        wp_enqueue_style( 'colors' ); wp_enqueue_style( 'wp-view-transitions-admin' ); wp_enqueue_script( 'jquery-ui-datepicker' );
        wp_localize_jquery_ui_datepicker();
        wp_enqueue_command_palette_assets();
        wp_enqueue_script( 'wp-block-library' );
        wp_tinymce_inline_scripts();
        ob_start(); print_admin_styles(); print_head_scripts(); echo "=====FOOTER=====\n"; _wp_footer_scripts(); echo ob_get_clean();
    "#;
    let Some(p) = php(true, code) else { return };
    let c = ctx(&app, "/wp-admin/post-new.php");
    rf_assets::default_styles::register_admin_color_schemes(&c);
    styles::wp_enqueue_style_handle(&c, "colors");
    styles::wp_enqueue_style_handle(&c, "wp-view-transitions-admin");
    scripts::wp_enqueue_script_handle(&c, "jquery-ui-datepicker");
    rf_assets::default_scripts::wp_localize_jquery_ui_datepicker(&c);
    loader::wp_enqueue_command_palette_assets(&c);
    scripts::wp_enqueue_script_handle(&c, "wp-block-library");
    rf_assets::default_packages::wp_tinymce_inline_scripts(&c);
    let out = output::capture(&c, || {
        loader::print_admin_styles(&c);
        loader::print_head_scripts(&c);
        output::echo(&c, "=====FOOTER=====\n");
        loader::_wp_footer_scripts(&c);
    });
    diff(&p, &out);
}

#[test]
fn stored_styles_and_style_engine() {
    let Some(app) = app("stored") else { return };
    let code = r#"
        wp_style_engine_get_stylesheet_from_css_rules( array(
            array( 'selector' => '.wp-container-1', 'declarations' => array( 'display' => 'flex', 'gap' => '1em', 'color' => 'red;}' ) ),
            array( 'selector' => '.wp-elements-2 a', 'declarations' => array( 'color' => 'var(--wp--preset--color--x)' ), 'rules_group' => '@media (min-width: 600px)' ),
        ), array( 'context' => 'block-supports' ) );
        wp_style_engine_get_stylesheet_from_css_rules( array(
            array( 'selector' => '.a', 'declarations' => array( 'margin' => '0' ) ),
        ), array( 'context' => 'my-store' ) );
        wp_enqueue_stored_styles();
        ob_start(); wp_print_styles(); echo ob_get_clean();
        echo "\n=====\n", wp_style_engine_get_stylesheet_from_css_rules( array(
            array( 'selector' => '.x', 'declarations' => array( 'color' => 'red', 'padding' => '1px' ) ),
            array( 'selector' => '.y', 'declarations' => array( 'color' => 'red', 'padding' => '1px' ) ),
            array( 'selector' => '.z', 'declarations' => array( 'background' => 'url(javascript:alert(1))', 'width' => 'calc(100% - 1px)' ) ),
        ), array( 'optimize' => true, 'prettify' => true ) );
    "#;
    let Some(p) = php(false, code) else { return };
    let c = ctx(&app, "/");
    use rf_assets::style_engine::{
        CssDeclarations, CssRuleInput, StyleEngineOptions,
        wp_style_engine_get_stylesheet_from_css_rules as get,
    };
    let ctx_opts = |c: &str| StyleEngineOptions {
        context: Some(c.into()),
        ..Default::default()
    };
    get(
        &c,
        &[
            CssRuleInput {
                selector: ".wp-container-1".into(),
                declarations: CssDeclarations::new(&[
                    ("display", "flex"),
                    ("gap", "1em"),
                    ("color", "red;}"),
                ]),
                rules_group: None,
            },
            CssRuleInput {
                selector: ".wp-elements-2 a".into(),
                declarations: CssDeclarations::new(&[("color", "var(--wp--preset--color--x)")]),
                rules_group: Some("@media (min-width: 600px)".into()),
            },
        ],
        &ctx_opts("block-supports"),
    );
    get(
        &c,
        &[CssRuleInput {
            selector: ".a".into(),
            declarations: CssDeclarations::new(&[("margin", "0")]),
            rules_group: None,
        }],
        &ctx_opts("my-store"),
    );
    loader::wp_enqueue_stored_styles(&c, None);
    let mut out = output::capture(&c, || {
        styles::wp_print_styles(&c, None);
    });
    out.push_str("\n=====\n");
    out.push_str(&get(
        &c,
        &[
            CssRuleInput {
                selector: ".x".into(),
                declarations: CssDeclarations::new(&[("color", "red"), ("padding", "1px")]),
                rules_group: None,
            },
            CssRuleInput {
                selector: ".y".into(),
                declarations: CssDeclarations::new(&[("color", "red"), ("padding", "1px")]),
                rules_group: None,
            },
            CssRuleInput {
                selector: ".z".into(),
                declarations: CssDeclarations::new(&[
                    ("background", "url(javascript:alert(1))"),
                    ("width", "calc(100% - 1px)"),
                ]),
                rules_group: None,
            },
        ],
        &StyleEngineOptions {
            optimize: true,
            prettify: Some(true),
            ..Default::default()
        },
    ));
    diff(&p, &out);
}

#[test]
fn script_tags_and_strategies() {
    let Some(app) = app("tags") else { return };
    let code = r#"
        wp_register_script( 'a', 'http://x.test/a.js?x=1&y=2', array(), '1', array( 'strategy' => 'defer', 'in_footer' => true ) );
        wp_register_script( 'b', '/b.js', array( 'a' ), null, array( 'strategy' => 'async', 'fetchpriority' => 'high' ) );
        wp_register_script( 'c', false, array( 'b' ) );
        wp_add_inline_script( 'c', 'var c = "</script>";' );
        wp_register_script( 'd', '/d.js', array(), false, array( 'strategy' => 'defer' ) );
        wp_add_inline_script( 'd', 'before();', 'before' );
        wp_register_script( 'e', '/e.js?ver=2', array( 'd' ), '3', array( 'fetchpriority' => 'low' ) );
        wp_set_script_translations( 'e', 'my-domain' );
        wp_enqueue_script( 'c' ); wp_enqueue_script( 'e' );
        wp_register_style( 's1', 'http://x.test/s1.css', array(), '1', 'print' );
        wp_style_add_data( 's1', 'title', 'My Title' ); wp_style_add_data( 's1', 'alt', true );
        wp_register_style( 's2', '/s2.css', array( 's1' ), null );
        wp_add_inline_style( 's2', 'body{color:red}</style><b>' );
        wp_style_add_data( 's2', 'rtl', 'replace' );
        wp_enqueue_style( 's2' );
        ob_start(); wp_print_styles(); print_head_scripts(); echo "=====\n"; _wp_footer_scripts();
        echo wp_get_script_tag( array( 'src' => 'http://x/a.js?a=1&b=2', 'defer' => true, 'async' => false, 'id' => 'a-js', 'data-x' => '"q"', 'fetchpriority' => 'low' ) ), "\n";
        echo wp_get_inline_script_tag( "\n x </script> \n", array( 'type' => 'module', 'nomodule' => null ) ), "\n";
        echo wp_sanitize_script_attributes( array( 'async' => true, 'src' => 'x&y', 'id' => 'q"', 'no' => false ) ), "\n";
        echo ob_get_clean();
    "#;
    let Some(p) = php(false, code) else { return };
    let c = ctx(&app, "/");
    let args = |v: Value| scripts::ScriptArgs::from_value(&v);
    scripts::wp_register_script(
        &c,
        "a",
        "http://x.test/a.js?x=1&y=2",
        &[],
        json!("1"),
        args(json!({"strategy": "defer", "in_footer": true})),
    );
    scripts::wp_register_script(
        &c,
        "b",
        "/b.js",
        &["a"],
        Value::Null,
        args(json!({"strategy": "async", "fetchpriority": "high"})),
    );
    scripts::wp_register_script(&c, "c", "", &["b"], Value::Bool(false), Default::default());
    scripts::wp_add_inline_script(&c, "c", "var c = \"</script>\";", "after");
    scripts::wp_register_script(
        &c,
        "d",
        "/d.js",
        &[],
        Value::Bool(false),
        args(json!({"strategy": "defer"})),
    );
    scripts::wp_add_inline_script(&c, "d", "before();", "before");
    scripts::wp_register_script(
        &c,
        "e",
        "/e.js?ver=2",
        &["d"],
        json!("3"),
        args(json!({"fetchpriority": "low"})),
    );
    scripts::wp_set_script_translations(&c, "e", "my-domain", "");
    scripts::wp_enqueue_script_handle(&c, "c");
    scripts::wp_enqueue_script_handle(&c, "e");
    styles::wp_register_style(&c, "s1", "http://x.test/s1.css", &[], json!("1"), "print");
    styles::wp_style_add_data(&c, "s1", "title", json!("My Title"));
    styles::wp_style_add_data(&c, "s1", "alt", json!(true));
    styles::wp_register_style(&c, "s2", "/s2.css", &["s1"], Value::Null, "all");
    styles::wp_add_inline_style(&c, "s2", "body{color:red}</style><b>");
    styles::wp_style_add_data(&c, "s2", "rtl", json!("replace"));
    styles::wp_enqueue_style_handle(&c, "s2");
    let out = output::capture(&c, || {
        styles::wp_print_styles(&c, None);
        loader::print_head_scripts(&c);
        output::echo(&c, "=====\n");
        loader::_wp_footer_scripts(&c);
        use rf_assets::tags;
        let t = tags::wp_get_script_tag(
            &c,
            tags::attrs(&[
                ("src", json!("http://x/a.js?a=1&b=2")),
                ("defer", json!(true)),
                ("async", json!(false)),
                ("id", json!("a-js")),
                ("data-x", json!("\"q\"")),
                ("fetchpriority", json!("low")),
            ]),
        );
        output::echo(&c, &format!("{t}\n"));
        let t = tags::wp_get_inline_script_tag(
            &c,
            "\n x </script> \n",
            tags::attrs(&[("type", json!("module")), ("nomodule", Value::Null)]),
        );
        output::echo(&c, &format!("{t}\n"));
        let t = tags::wp_sanitize_script_attributes(&tags::attrs(&[
            ("async", json!(true)),
            ("src", json!("x&y")),
            ("id", json!("q\"")),
            ("no", json!(false)),
        ]));
        output::echo(&c, &format!("{t}\n"));
    });
    diff(&p, &out);
}

/// The whole front-end hook flow (no PHP comparison: the theme parts belong to other crates).
#[test]
fn front_hook_flow_smoke() {
    let Some(app) = app("flow") else { return };
    let c = Ctx::new(app.clone(), Request::get("/"));
    rf_core::hooks::do_action(&c, "after_setup_theme", &[]);
    rf_core::hooks::do_action(&c, "init", &[]);
    script_modules::wp_enqueue_script_module_id(&c, "@wordpress/block-library/navigation/view");
    let head = output::capture(&c, || rf_core::hooks::do_action(&c, "wp_head", &[]));
    let footer = output::capture(&c, || rf_core::hooks::do_action(&c, "wp_footer", &[]));
    assert!(
        head.contains("<style id=\"wp-emoji-styles-inline-css\">"),
        "{head}"
    );
    assert!(head.contains("id=\"wp-importmap\""), "{head}");
    assert!(
        head.contains("rel=\"modulepreload\"") || head.contains("wp-importmap"),
        "{head}"
    );
    assert!(
        !head.contains("<style>\n\timg.wp-smiley"),
        "deprecated emoji styles must be unhooked: {head}"
    );
    assert!(footer.contains("id=\"wp-emoji-settings\""), "{footer}");
    assert!(
        footer.contains("@wordpress/block-library/navigation/view-js-module"),
        "{footer}"
    );
    // wp-block-library (common.css) is small enough to be inlined by wp_maybe_inline_styles().
    assert!(head.contains("wp-block-library-inline-css"), "{head}");
}

#[test]
fn load_scripts_and_styles_responses() {
    let Some(app) = app("loadphp") else { return };
    let c = Ctx::new(
        app.clone(),
        Request::get(
            "/wp-admin/load-scripts.php?c=0&load%5Bchunk_0%5D=jquery-core,utils&ver=7.1.5",
        ),
    );
    let r = loader::load_scripts_response(&c);
    assert_eq!(r.status, 200);
    let body = r.body_str();
    assert!(body.contains("jQuery"));
    assert!(body.contains("wpCookies"));
    assert!(r.header("Etag").is_some_and(|e| e.starts_with("W/\"")));
    let c = Ctx::new(
        app.clone(),
        Request::get(
            "/wp-admin/load-styles.php?c=0&dir=rtl&load%5Bchunk_0%5D=dashicons,buttons&ver=7.1.5",
        ),
    );
    let r = loader::load_styles_response(&c);
    assert_eq!(r.status, 200);
    assert!(r.body_str().contains("../wp-includes/fonts/") || r.body_str().contains("dashicons"));
    let rtl = std::fs::read_to_string(
        rf_core::testing::web_root().join("wp-includes/css/buttons-rtl.min.css"),
    )
    .unwrap();
    assert!(r.body_str().contains(rtl.trim_end()));
}

const EDGE_PHP: &str = r#"
wp_register_script( 'a', '/a.js', array(), '1', array( 'strategy' => 'defer' ) );
wp_add_inline_script( 'a', 'after_a();' );
wp_register_script( 'b', '/b.js', array( 'a' ), '1', array( 'strategy' => 'async', 'in_footer' => true ) );
wp_register_script( 'c', '/c.js', array( 'b', 'nope' ), '1' );
wp_register_script( 'd', '/d.js?x=1', array( 'b' ), false, array( 'in_footer' => true, 'strategy' => 'defer' ) );
wp_register_script( 'e', '/e.js', array( 'd' ), '2' );
wp_register_script( 'f', false, array(), false );
wp_add_inline_script( 'f', 'f_before();', 'before' );
wp_add_inline_script( 'f', 'f_after();' );
wp_localize_script( 'b', 'bL10n', array( 'x' => array( 'y' => true, 'z' => 1.5 ), 's' => 'a &amp; b', 'i' => 3, 'b' => false, 'n' => null, 'l10n_print_after' => 'alert(1);' ) );
wp_localize_script( 'b', 'bL10n2', 'scalar' );
wp_register_script( 'g', '/g.js', array( 'wp-i18n' ), '1', true );
wp_set_script_translations( 'g', 'default' );
wp_register_style( 'st1', false );
wp_add_inline_style( 'st1', '.st1{}' );
wp_register_style( 'st2', '/st2.css', array( 'st1', 'missing' ), '5', 'screen' );
wp_register_style( 'st3', '/st3.css', array(), false );
wp_style_add_data( 'st3', 'rtl', true );
wp_register_style( 'st4', '/st4.css', array( 'st1' ), '4', 'print' );
add_filter( 'script_loader_tag', function( $t, $h, $s ) { return $h === 'e' ? str_replace( ' src', ' data-e="1" src', $t ) : $t; }, 10, 3 );
add_filter( 'style_loader_tag', function( $t, $h, $href, $m ) { return $h === 'st3' ? "<!--st3 $href $m-->" . $t : $t; }, 10, 4 );
add_filter( 'script_loader_src', function( $s, $h ) { return $h === 'g' ? $s . '&amp;g=1' : $s; }, 10, 2 );
add_filter( 'wp_inline_script_attributes', function( $a, $d ) { $a['data-x'] = 'y'; return $a; }, 10, 2 );
wp_enqueue_script( 'c' ); wp_enqueue_script( 'e' ); wp_enqueue_script( 'f' ); wp_enqueue_script( 'g' ); wp_enqueue_script( 'json2' ); wp_enqueue_script( 'wp-embed-template-ie' );
wp_enqueue_style( 'st2' ); wp_enqueue_style( 'st3' ); wp_enqueue_style( 'st4' ); wp_enqueue_style( 'wp-embed-template-ie' );
ob_start();
wp_print_styles(); print_head_scripts(); echo "=====FOOTER=====\n"; _wp_footer_scripts();
echo "=====EXPLICIT=====\n";
wp_print_scripts( array( 'jquery' ) );
wp_print_styles( 'buttons' );
echo wp_get_inline_script_tag( 'x();' ), "\n";
echo ob_get_clean();
"#;

#[test]
fn edge_cases_printing() {
    use rf_core::hooks::add_filter;
    let Some(app) = app("edge") else { return };
    let Some(p) = php(false, EDGE_PHP) else {
        return;
    };
    let c = ctx(&app, "/");
    let args = |v: Value| scripts::ScriptArgs::from_value(&v);
    scripts::wp_register_script(
        &c,
        "a",
        "/a.js",
        &[],
        json!("1"),
        args(json!({"strategy": "defer"})),
    );
    scripts::wp_add_inline_script(&c, "a", "after_a();", "after");
    scripts::wp_register_script(
        &c,
        "b",
        "/b.js",
        &["a"],
        json!("1"),
        args(json!({"strategy": "async", "in_footer": true})),
    );
    scripts::wp_register_script(
        &c,
        "c",
        "/c.js",
        &["b", "nope"],
        json!("1"),
        Default::default(),
    );
    scripts::wp_register_script(
        &c,
        "d",
        "/d.js?x=1",
        &["b"],
        json!(false),
        args(json!({"in_footer": true, "strategy": "defer"})),
    );
    scripts::wp_register_script(&c, "e", "/e.js", &["d"], json!("2"), Default::default());
    scripts::wp_register_script(&c, "f", "", &[], json!(false), Default::default());
    scripts::wp_add_inline_script(&c, "f", "f_before();", "before");
    scripts::wp_add_inline_script(&c, "f", "f_after();", "after");
    scripts::wp_localize_script(
        &c,
        "b",
        "bL10n",
        json!({"x": {"y": true, "z": 1.5}, "s": "a &amp; b", "i": 3, "b": false, "n": null, "l10n_print_after": "alert(1);"}),
    );
    scripts::wp_localize_script(&c, "b", "bL10n2", json!("scalar"));
    scripts::wp_register_script(
        &c,
        "g",
        "/g.js",
        &["wp-i18n"],
        json!("1"),
        scripts::ScriptArgs::footer(),
    );
    scripts::wp_set_script_translations(&c, "g", "default", "");
    styles::wp_register_style(&c, "st1", "", &[], json!(false), "all");
    styles::wp_add_inline_style(&c, "st1", ".st1{}");
    styles::wp_register_style(
        &c,
        "st2",
        "/st2.css",
        &["st1", "missing"],
        json!("5"),
        "screen",
    );
    styles::wp_register_style(&c, "st3", "/st3.css", &[], json!(false), "all");
    styles::wp_style_add_data(&c, "st3", "rtl", json!(true));
    styles::wp_register_style(&c, "st4", "/st4.css", &["st1"], json!("4"), "print");
    add_filter(&c, "script_loader_tag", "t", 10, |_, t, a| {
        let t = t.as_str().unwrap_or("").to_string();
        if a[0] == json!("e") {
            json!(t.replace(" src", " data-e=\"1\" src"))
        } else {
            json!(t)
        }
    });
    add_filter(&c, "style_loader_tag", "t", 10, |_, t, a| {
        let t = t.as_str().unwrap_or("").to_string();
        if a[0] == json!("st3") {
            json!(format!(
                "<!--st3 {} {}-->{t}",
                a[1].as_str().unwrap_or(""),
                a[2].as_str().unwrap_or("")
            ))
        } else {
            json!(t)
        }
    });
    add_filter(&c, "script_loader_src", "t", 10, |_, s, a| {
        let s = s.as_str().unwrap_or("").to_string();
        if a[0] == json!("g") {
            json!(format!("{s}&amp;g=1"))
        } else {
            json!(s)
        }
    });
    add_filter(&c, "wp_inline_script_attributes", "t", 10, |_, mut v, _| {
        if let Some(o) = v.as_object_mut() {
            o.insert("data-x".into(), json!("y"));
        }
        v
    });
    for h in ["c", "e", "f", "g", "json2", "wp-embed-template-ie"] {
        scripts::wp_enqueue_script_handle(&c, h);
    }
    for h in ["st2", "st3", "st4", "wp-embed-template-ie"] {
        styles::wp_enqueue_style_handle(&c, h);
    }
    let out = output::capture(&c, || {
        styles::wp_print_styles(&c, None);
        loader::print_head_scripts(&c);
        output::echo(&c, "=====FOOTER=====\n");
        loader::_wp_footer_scripts(&c);
        output::echo(&c, "=====EXPLICIT=====\n");
        scripts::wp_print_scripts(&c, Some(vec!["jquery".into()]));
        styles::wp_print_styles(&c, Some(vec!["buttons".into()]));
        let t = rf_assets::tags::wp_get_inline_script_tag(&c, "x();", Default::default());
        output::echo(&c, &format!("{t}\n"));
    });
    diff(&p, &out);
}

const MODULES2_PHP: &str = r#"
wp_scripts();
wp_register_script_module( 'm/a', 'http://x.test/a.js', array( '@wordpress/interactivity' ), '1', array( 'fetchpriority' => 'low' ) );
wp_register_script_module( 'm/b', '/b.js', array( 'm/a', array( 'id' => 'm/c', 'import' => 'dynamic' ) ), null, array( 'fetchpriority' => 'high' ) );
wp_register_script_module( 'm/c', '/c.js?q=1', array(), false, array( 'in_footer' => true ) );
wp_register_script_module( 'm/d', '/d.js', array( 'm/c' ) );
wp_register_script_module( 'm/e', '/e.js', array( 'm/f' ), '2', array( 'in_footer' => true ) );
wp_register_script_module( 'm/f', '/f.js', array(), '3' );
wp_register_script_module( 'm/g', '/g.js', array(), '3' );
wp_register_script( 'classic', '/classic.js', array( 'wp-a11y' ), '1', array( 'module_dependencies' => array( 'm/g', array( 'id' => '@wordpress/a11y' ) ) ) );
wp_enqueue_script( 'classic' );
wp_enqueue_script_module( 'm/b' ); wp_enqueue_script_module( 'm/d' ); wp_enqueue_script_module( 'm/c' ); wp_enqueue_script_module( 'm/e' );
add_filter( 'script_module_data_m/b', function( $d ) { return array( 'x' => '</script>', 'u' => 'é' ); } );
add_filter( 'script_module_data_m/d', function( $d ) { return array(); } );
add_filter( 'script_module_loader_src', function( $s, $id ) { return $id === 'm/f' ? $s . '&x=1' : $s; }, 10, 2 );
$m = wp_script_modules();
ob_start();
$m->print_import_map(); $m->print_head_enqueued_script_modules(); $m->print_script_module_preloads(); echo "=====\n";
$m->print_enqueued_script_modules(); $m->print_script_module_data(); $m->print_script_module_translations(); $m->print_a11y_script_module_html();
echo ob_get_clean();
"#;

#[test]
fn script_modules_fetchpriority_footer_data() {
    use rf_core::hooks::add_filter;
    use script_modules::{ModuleArgs, ModuleDependency as D, wp_register_script_module as reg};
    let Some(app) = app("modules2") else { return };
    let Some(p) = php(false, MODULES2_PHP) else {
        return;
    };
    let c = ctx(&app, "/");
    scripts::wp_scripts(&c);
    let fp = |f: &str| ModuleArgs {
        in_footer: false,
        fetchpriority: Some(f.into()),
    };
    let footer = ModuleArgs {
        in_footer: true,
        fetchpriority: None,
    };
    reg(
        &c,
        "m/a",
        "http://x.test/a.js",
        vec![D::static_("@wordpress/interactivity")],
        json!("1"),
        fp("low"),
    );
    reg(
        &c,
        "m/b",
        "/b.js",
        vec![D::static_("m/a"), D::dynamic("m/c")],
        Value::Null,
        fp("high"),
    );
    reg(&c, "m/c", "/c.js?q=1", vec![], json!(false), footer.clone());
    reg(
        &c,
        "m/d",
        "/d.js",
        vec![D::static_("m/c")],
        json!(false),
        Default::default(),
    );
    reg(
        &c,
        "m/e",
        "/e.js",
        vec![D::static_("m/f")],
        json!("2"),
        footer,
    );
    reg(&c, "m/f", "/f.js", vec![], json!("3"), Default::default());
    reg(&c, "m/g", "/g.js", vec![], json!("3"), Default::default());
    scripts::wp_register_script(
        &c,
        "classic",
        "/classic.js",
        &["wp-a11y"],
        json!("1"),
        scripts::ScriptArgs::from_value(
            &json!({"module_dependencies": ["m/g", {"id": "@wordpress/a11y"}]}),
        ),
    );
    scripts::wp_enqueue_script_handle(&c, "classic");
    for id in ["m/b", "m/d", "m/c", "m/e"] {
        script_modules::wp_enqueue_script_module_id(&c, id);
    }
    add_filter(
        &c,
        "script_module_data_m/b",
        "t",
        10,
        |_, _, _| json!({"x": "</script>", "u": "é"}),
    );
    add_filter(&c, "script_module_data_m/d", "t", 10, |_, _, _| json!([]));
    add_filter(&c, "script_module_loader_src", "t", 10, |_, s, a| {
        let s = s.as_str().unwrap_or("").to_string();
        if a[0] == json!("m/f") {
            json!(format!("{s}&x=1"))
        } else {
            json!(s)
        }
    });
    let out = output::capture(&c, || {
        script_modules::with_script_modules(&c, (), |m| {
            m.print_import_map(&c);
            m.print_head_enqueued_script_modules(&c);
            m.print_script_module_preloads(&c);
        });
        output::echo(&c, "=====\n");
        script_modules::with_script_modules(&c, (), |m| {
            m.print_enqueued_script_modules(&c);
            m.print_script_module_data(&c);
            m.print_script_module_translations(&c);
            m.print_a11y_script_module_html(&c);
        });
    });
    diff(&p, &out);
}

/// Fetch a URL of the reference install with curl: `(headers, body)`.
fn curl(url: &str) -> Option<(String, Vec<u8>)> {
    let out = Command::new("curl")
        .args(["-s", "-m", "20", "-D", "-", url])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let pos = out.stdout.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&out.stdout[..pos]).into_owned();
    if !head.starts_with("HTTP/1.1 200") {
        return None;
    }
    Some((head, out.stdout[pos + 4..].to_vec()))
}

fn header_value(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    })
}

#[test]
fn load_php_endpoints_match_reference() {
    let Some(app) = app("loadphp_ref") else {
        return;
    };
    for (path, ctype) in [
        (
            "/wp-admin/load-scripts.php?c=0&load%5Bchunk_0%5D=jquery-core,utils,wp-hooks&load%5Bchunk_1%5D=nope,hoverIntent&ver=7.1.5",
            "application/javascript; charset=UTF-8",
        ),
        (
            "/wp-admin/load-styles.php?c=0&dir=rtl&load%5Bchunk_0%5D=dashicons,buttons,common&ver=7.1.5",
            "text/css; charset=UTF-8",
        ),
        (
            "/wp-admin/load-styles.php?c=0&dir=ltr&load%5B%5D=wp-components,forms,colors&ver=7.1.5",
            "text/css; charset=UTF-8",
        ),
    ] {
        let Some((head, body)) = curl(&format!("http://127.0.0.1:8082{path}")) else {
            eprintln!("skipping: reference HTTP server not reachable");
            return;
        };
        let c = Ctx::new(app.clone(), Request::get(path));
        let r = if path.contains("load-scripts") {
            loader::load_scripts_response(&c)
        } else {
            loader::load_styles_response(&c)
        };
        assert_eq!(r.status, 200, "{path}");
        assert_eq!(
            header_value(&head, "Etag"),
            r.header("Etag").map(str::to_string),
            "{path}"
        );
        assert_eq!(header_value(&head, "Content-Type").as_deref(), Some(ctype));
        assert_eq!(r.header("Content-Type"), Some(ctype), "{path}");
        assert_eq!(
            header_value(&head, "Cache-Control"),
            r.header("Cache-Control").map(str::to_string),
            "{path}"
        );
        let php_body = String::from_utf8_lossy(&body).into_owned();
        diff(&php_body, &r.body_str());
    }
}

const FLOW_PHP: &str = r#"
global $wp_filter;
$keep = array(
  'wp_head' => array( 'wp_enqueue_scripts', 'wp_maybe_inline_styles', 'print_emoji_detection_script', 'wp_print_styles', 'wp_print_head_scripts', 'print_import_map', 'print_head_enqueued_script_modules', 'print_script_module_preloads' ),
  'wp_footer' => array( 'wp_enqueue_global_styles', 'wp_enqueue_stored_styles', 'wp_maybe_inline_styles', 'print_enqueued_script_modules', 'print_script_module_data', 'wp_print_footer_scripts', 'print_a11y_script_module_html', 'print_script_module_translations' ),
  'wp_enqueue_scripts' => array( 'wp_enqueue_emoji_styles', 'wp_common_block_scripts_and_styles', 'wp_enqueue_classic_theme_styles', 'wp_enqueue_global_styles', 'wp_enqueue_stored_styles', 'wp_localize_jquery_ui_datepicker' ),
);
foreach ( $keep as $tag => $ids ) {
  foreach ( $wp_filter[ $tag ]->callbacks as $p => $cbs ) {
    foreach ( $cbs as $id => $cb ) {
      $ok = false;
      foreach ( $ids as $k ) { if ( $id === $k || preg_match( '/^\d+' . $k . '$/', $id ) || ( strlen( $id ) > 32 && substr( $id, 32 ) === $k ) ) $ok = true; }
      if ( ! $ok ) remove_action( $tag, $cb['function'], $p );
    }
  }
}
wp_enqueue_script_module( '@wordpress/block-library/navigation/view' );
wp_enqueue_style( 'wp-block-paragraph' );
wp_style_engine_get_stylesheet_from_css_rules( array( array( 'selector' => '.wp-container-core-group-is-layout-1', 'declarations' => array( 'flex-wrap' => 'nowrap' ) ) ), array( 'context' => 'block-supports' ) );
ob_start(); do_action( 'wp_head' ); echo "=====FOOTER=====\n"; do_action( 'wp_footer' ); $out = ob_get_clean();
echo json_encode( array( wp_get_global_stylesheet(), wp_get_global_stylesheet( array( 'custom-css' ) ) ) ), "\n=====SPLIT=====\n", $out;
"#;

/// `wp_head` / `wp_footer` restricted to the callbacks this crate owns, with the global
/// stylesheet supplied by the provider (captured from PHP).
#[test]
fn front_head_footer_flow_vs_php() {
    let Some(p) = php(false, FLOW_PHP) else {
        return;
    };
    let (gs, p) = p.split_once("\n=====SPLIT=====\n").expect("split");
    let gs: Vec<String> = serde_json::from_str(gs).expect("global styles json");
    let (g0, g1) = (gs[0].clone(), gs[1].clone());
    let Some(app) = app_with("flow_php", move |b| {
        env::providers_mut(b).global_stylesheet = Some(Arc::new(move |_, types: &[&str]| {
            if types.is_empty() {
                g0.clone()
            } else {
                g1.clone()
            }
        }));
    }) else {
        return;
    };
    let c = Ctx::new(app.clone(), Request::get("/"));
    rf_core::hooks::do_action(&c, "after_setup_theme", &[]);
    rf_core::hooks::do_action(&c, "init", &[]);
    script_modules::wp_enqueue_script_module_id(&c, "@wordpress/block-library/navigation/view");
    styles::wp_enqueue_style_handle(&c, "wp-block-paragraph");
    rf_assets::style_engine::wp_style_engine_get_stylesheet_from_css_rules(
        &c,
        &[rf_assets::style_engine::CssRuleInput {
            selector: ".wp-container-core-group-is-layout-1".into(),
            declarations: rf_assets::style_engine::CssDeclarations::new(&[("flex-wrap", "nowrap")]),
            rules_group: None,
        }],
        &rf_assets::style_engine::StyleEngineOptions {
            context: Some("block-supports".into()),
            ..Default::default()
        },
    );
    let out = output::capture(&c, || {
        rf_core::hooks::do_action(&c, "wp_head", &[]);
        output::echo(&c, "=====FOOTER=====\n");
        rf_core::hooks::do_action(&c, "wp_footer", &[]);
    });
    diff(p, &out);
}

#[test]
fn registered_as_logged_in_admin() {
    let Some(app) = app("reg_user") else { return };
    for (admin, path) in [(true, "/wp-admin/post-new.php"), (false, "/")] {
        let Some(p) = php_as(admin, 1, &format!("$deps = wp_scripts();{DUMP_PHP}")) else {
            return;
        };
        let c = Ctx::new(app.clone(), Request::get(path));
        c.set_current_user_id(1);
        rf_core::hooks::do_action(&c, "init", &[]);
        let rc = scripts::wp_scripts(&c);
        let r = dump(&rc.borrow().deps.registered);
        compare_registered(&p, r);
        let Some(p) = php_as(admin, 1, &format!("$deps = wp_styles();{DUMP_PHP}")) else {
            return;
        };
        let rc = styles::wp_styles(&c);
        let r = dump(&rc.borrow().deps.registered);
        compare_registered(&p, r);
    }
}

const HOIST_PHP: &str = r#"
add_filter( 'should_load_separate_core_block_assets', '__return_true' );
add_filter( 'should_load_block_assets_on_demand', '__return_true' );
register_block_type( 'my/block', array( 'style' => 'my-block-style' ) );
wp_hoist_late_printed_styles();
wp_enqueue_style( 'wp-block-library' );
wp_add_inline_style( 'wp-block-library', '.user-extra{color:red}' );
wp_register_style( 'wp-block-styles-placeholder', false );
wp_add_inline_style( 'wp-block-styles-placeholder', ':root { --wp-internal-comment: "Placeholder for wp_hoist_late_printed_styles() to replace with the block styles printed at wp_footer." }' );
wp_enqueue_style( 'wp-block-styles-placeholder' );
wp_register_style( 'wp-global-styles-placeholder', false );
wp_add_inline_style( 'wp-global-styles-placeholder', ':root { --wp-internal-comment: "Placeholder for wp_hoist_late_printed_styles() to replace with the global-styles printed at wp_footer." }' );
wp_enqueue_style( 'wp-global-styles-placeholder' );
ob_start();
echo "<!DOCTYPE html>\n<html><head>\n<title>t</head></title>\n<!-- </head> -->\n<script>var s = '</head>';</script>\n";
wp_maybe_inline_styles(); wp_print_styles();
echo "</head>\n<body>\n";
wp_enqueue_style( 'wp-block-paragraph' ); wp_enqueue_style( 'wp-block-button' );
wp_register_style( 'my-block-style', '/my.css', array(), '1' );
wp_enqueue_style( 'my-block-style' );
wp_register_style( 'global-styles', false ); wp_add_inline_style( 'global-styles', ':root{--x:1}' ); wp_enqueue_style( 'global-styles' );
wp_register_style( 'late', '/late.css', array(), '2' ); wp_enqueue_style( 'late' );
wp_maybe_inline_styles();
do_action( 'wp_print_footer_scripts' );
echo "</body></html>\n";
$buf = ob_get_clean();
echo apply_filters( 'wp_template_enhancement_output_buffer', $buf, $buf );
"#;

/// `wp_hoist_late_printed_styles()` applied to a synthetic classic-theme page buffer.
#[test]
fn hoist_late_printed_styles_vs_php() {
    // Without and with inline styles added to wp-block-library before the hoist (the
    // placeholder is then unshifted into the existing `after` data).
    for pre in [false, true] {
        hoist_scenario(pre);
    }
}

fn hoist_scenario(pre: bool) {
    let pre_php = if pre {
        "wp_add_inline_style( 'wp-block-library', '.pre{margin:0}' );\nwp_hoist_late_printed_styles();"
    } else {
        "wp_hoist_late_printed_styles();"
    };
    let Some(p) = php(
        false,
        &HOIST_PHP.replacen("wp_hoist_late_printed_styles();", pre_php, 1),
    ) else {
        return;
    };
    let Some(app) = app_with(if pre { "hoist_pre" } else { "hoist" }, |b| {
        env::providers_mut(b).block_types = Some(Arc::new(|_| {
            let b = |name: &str, h: &str| env::BlockAssetHandles {
                name: name.into(),
                style_handles: vec![h.into()],
                ..Default::default()
            };
            vec![
                b("core/button", "wp-block-button"),
                b("core/paragraph", "wp-block-paragraph"),
                b("my/block", "my-block-style"),
            ]
        }));
    }) else {
        return;
    };
    let c = ctx(&app, "/");
    if pre {
        styles::wp_add_inline_style(&c, "wp-block-library", ".pre{margin:0}");
    }
    rf_assets::hoist::wp_hoist_late_printed_styles(&c);
    styles::wp_enqueue_style_handle(&c, "wp-block-library");
    styles::wp_add_inline_style(&c, "wp-block-library", ".user-extra{color:red}");
    for (h, what) in [
        ("wp-block-styles-placeholder", "block styles"),
        ("wp-global-styles-placeholder", "global-styles"),
    ] {
        styles::wp_register_style(&c, h, "", &[], json!(false), "all");
        styles::wp_add_inline_style(
            &c,
            h,
            &format!(
                ":root {{ --wp-internal-comment: \"Placeholder for wp_hoist_late_printed_styles() to replace with the {what} printed at wp_footer.\" }}"
            ),
        );
        styles::wp_enqueue_style_handle(&c, h);
    }
    let buf = output::capture(&c, || {
        output::echo(
            &c,
            "<!DOCTYPE html>\n<html><head>\n<title>t</head></title>\n<!-- </head> -->\n<script>var s = '</head>';</script>\n",
        );
        loader::wp_maybe_inline_styles(&c);
        styles::wp_print_styles(&c, None);
        output::echo(&c, "</head>\n<body>\n");
        styles::wp_enqueue_style_handle(&c, "wp-block-paragraph");
        styles::wp_enqueue_style_handle(&c, "wp-block-button");
        styles::wp_register_style(&c, "my-block-style", "/my.css", &[], json!("1"), "all");
        styles::wp_enqueue_style_handle(&c, "my-block-style");
        styles::wp_register_style(&c, "global-styles", "", &[], json!(false), "all");
        styles::wp_add_inline_style(&c, "global-styles", ":root{--x:1}");
        styles::wp_enqueue_style_handle(&c, "global-styles");
        styles::wp_register_style(&c, "late", "/late.css", &[], json!("2"), "all");
        styles::wp_enqueue_style_handle(&c, "late");
        loader::wp_maybe_inline_styles(&c);
        rf_core::hooks::do_action(&c, "wp_print_footer_scripts", &[]);
        output::echo(&c, "</body></html>\n");
    });
    let out = rf_core::hooks::apply_filters(
        &c,
        "wp_template_enhancement_output_buffer",
        json!(buf.clone()),
        &[json!(buf)],
    );
    diff(&p, out.as_str().unwrap_or(""));
}

const RTL_PHP: &str = r#"
add_filter( 'gettext_with_context', function( $t, $text, $c ) { return $c === 'text direction' ? 'rtl' : $t; }, 10, 3 );
$GLOBALS['wp_locale'] = new WP_Locale(); $GLOBALS['wp_styles'] = null; $GLOBALS['wp_scripts'] = null;
register_core_block_style_handles();
// Block registration (init@10, run by the Rust side's `init`): the first item of an array
// `style` (core/post-comments-form) is registered by register_block_style_handle().
$m = wp_json_file_decode( ABSPATH . WPINC . '/blocks/post-comments-form/block.json', array( 'associative' => true ) );
$m['file'] = wp_normalize_path( realpath( ABSPATH . WPINC . '/blocks/post-comments-form/block.json' ) );
register_block_style_handle( $m, 'style', 0 );
wp_enqueue_style( 'wp-block-paragraph' ); wp_enqueue_style( 'dashicons' ); wp_enqueue_style( 'wp-block-library' ); wp_enqueue_style( 'buttons' );
wp_enqueue_style( 'wp-block-image' ); wp_enqueue_script( 'wp-i18n' ); wp_enqueue_script( 'wp-date' );
ob_start(); wp_maybe_inline_styles(); wp_print_styles(); print_head_scripts(); echo "=====FOOTER=====\n"; _wp_footer_scripts(); echo ob_get_clean();
echo "=====REGISTERED=====\n";
$deps = wp_styles();
"#;

/// Right-to-left locale: RTL style data, inlined RTL block styles, the i18n text direction.
#[test]
fn rtl_locale_printing_and_registration() {
    let Some(app) = app("rtl") else { return };
    let Some(p) = php(false, &format!("{RTL_PHP}{DUMP_PHP}")) else {
        return;
    };
    let (p_out, p_reg) = p.split_once("=====REGISTERED=====\n").expect("split");
    let c = Ctx::new(app.clone(), Request::get("/"));
    rf_core::hooks::add_filter(&c, "gettext_with_context", "rtl", 10, |_, t, a| {
        if a.get(1) == Some(&json!("text direction")) {
            json!("rtl")
        } else {
            t
        }
    });
    rf_core::hooks::do_action(&c, "init", &[]);
    for h in [
        "wp-block-paragraph",
        "dashicons",
        "wp-block-library",
        "buttons",
        "wp-block-image",
    ] {
        styles::wp_enqueue_style_handle(&c, h);
    }
    scripts::wp_enqueue_script_handle(&c, "wp-i18n");
    scripts::wp_enqueue_script_handle(&c, "wp-date");
    let out = output::capture(&c, || {
        loader::wp_maybe_inline_styles(&c);
        styles::wp_print_styles(&c, None);
        loader::print_head_scripts(&c);
        output::echo(&c, "=====FOOTER=====\n");
        loader::_wp_footer_scripts(&c);
    });
    diff(p_out, &out);
    let rc = styles::wp_styles(&c);
    let r = dump(&rc.borrow().deps.registered);
    compare_registered(p_reg, r);
}

const EDITOR_PHP: &str = r#"
remove_action( 'enqueue_block_editor_assets', '_wp_enqueue_auto_register_blocks' );
remove_action( 'enqueue_block_editor_assets', 'wp_enqueue_global_styles_css_custom_properties' );
$bt = array();
foreach ( WP_Block_Type_Registry::get_instance()->get_all_registered() as $b ) {
  $bt[] = array( $b->name, $b->style_handles, $b->script_handles, $b->editor_style_handles, $b->editor_script_handles );
}
$bs = array();
foreach ( WP_Block_Styles_Registry::get_instance()->get_all_registered() as $block => $styles ) {
  $l = array();
  foreach ( $styles as $s ) { $l[] = $s; }
  $bs[] = array( $block, $l );
}
echo json_encode( array( $bt, $bs ), JSON_UNESCAPED_SLASHES ), "\n=====SPLIT=====\n";
add_filter( 'should_load_block_editor_scripts_and_styles', '__return_true' );
wp_common_block_scripts_and_styles();
do_action( 'enqueue_block_editor_assets' );
ob_start(); print_admin_styles(); print_head_scripts(); echo "=====FOOTER=====\n"; _wp_footer_scripts(); echo ob_get_clean();
"#;

/// The block editor's `enqueue_block_assets` + `enqueue_block_editor_assets` with the block type
/// and block style registries supplied by the providers (data captured from PHP).
#[test]
fn block_editor_assets_vs_php() {
    let Some(p) = php(true, EDITOR_PHP) else {
        return;
    };
    let (data, p_out) = p.split_once("\n=====SPLIT=====\n").expect("split");
    let data: Value = serde_json::from_str(data).expect("registry json");
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let block_types: Vec<env::BlockAssetHandles> = data[0]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| env::BlockAssetHandles {
            name: b[0].as_str().unwrap_or("").into(),
            style_handles: strings(&b[1]),
            script_handles: strings(&b[2]),
            editor_style_handles: strings(&b[3]),
            editor_script_handles: strings(&b[4]),
        })
        .collect();
    let block_styles: Vec<(String, Vec<env::BlockStyleProperties>)> = data[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            let list = b[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| env::BlockStyleProperties {
                    name: s["name"].as_str().unwrap_or("").into(),
                    label: s["label"].as_str().unwrap_or("").into(),
                    is_default: s.get("is_default").and_then(|v| v.as_bool()),
                    style_handle: s
                        .get("style_handle")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    inline_style: s
                        .get("inline_style")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                })
                .collect();
            (b[0].as_str().unwrap_or("").to_string(), list)
        })
        .collect();
    let Some(app) = app_with("editor_assets", move |b| {
        let p = env::providers_mut(b);
        p.block_types = Some(Arc::new(move |_| block_types.clone()));
        p.block_styles = Some(Arc::new(move |_| block_styles.clone()));
    }) else {
        return;
    };
    let c = ctx(&app, "/wp-admin/post-new.php");
    rf_core::hooks::remove_filter(
        &c,
        "enqueue_block_editor_assets",
        "wp_enqueue_global_styles_css_custom_properties",
        Some(10),
    );
    rf_core::hooks::add_filter(
        &c,
        "should_load_block_editor_scripts_and_styles",
        "__return_true",
        10,
        |_, _, _| json!(true),
    );
    loader::wp_common_block_scripts_and_styles(&c);
    rf_core::hooks::do_action(&c, "enqueue_block_editor_assets", &[]);
    let out = output::capture(&c, || {
        loader::print_admin_styles(&c);
        loader::print_head_scripts(&c);
        output::echo(&c, "=====FOOTER=====\n");
        loader::_wp_footer_scripts(&c);
    });
    diff(p_out, &out);
}

/// `wp-edit-blocks` only depends on `wp-block-library-theme` when the theme supports
/// `wp-block-styles` and declared no editor styles (`$editor_styles`).
#[test]
fn edit_blocks_deps_follow_editor_styles() {
    for (editor_styles, expect_theme) in [
        (vec![], true),
        (vec!["editor-style.css".to_string()], false),
    ] {
        let Some(app) = app_with("edit_blocks", move |b| {
            let p = env::providers_mut(b);
            p.current_theme_supports = Some(Arc::new(|_, f: &str| f == "wp-block-styles"));
            let es = editor_styles.clone();
            p.editor_styles = Some(Arc::new(move |_| es.clone()));
        }) else {
            return;
        };
        let c = ctx(&app, "/wp-admin/post-new.php");
        let deps = styles::wp_styles(&c).borrow().deps.registered["wp-edit-blocks"]
            .deps
            .clone();
        assert_eq!(
            deps.iter().any(|d| d == "wp-block-library-theme"),
            expect_theme,
            "{deps:?}"
        );
    }
}
