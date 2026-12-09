//! Child, classic and broken themes from `tests/fixtures/themes`, registered as an extra
//! theme directory in both PHP WordPress (`register_theme_directory()` inside the snippet)
//! and RustFolio (at boot), compared on this test's own database copies.

use rf_core::{App, Ctx, Map, Value, json};
use std::process::Command;
use std::sync::{Arc, OnceLock};

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

fn fixtures() -> String {
    format!("{}/tests/fixtures/themes", env!("CARGO_MANIFEST_DIR"))
}

fn php(db: &str, code: &str) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        return None;
    }
    // Register the fixture directory and rebuild the theme roots like a plugin calling
    // register_theme_directory() on load would.
    let code = format!(
        "register_theme_directory( '{}' ); search_theme_directories( true ); wp_clean_themes_cache( false ); {code}",
        fixtures()
    );
    let out = Command::new(WP_PHP).arg(code).env("RF_WP_DB", db).output().ok()?;
    if !out.status.success() {
        panic!("php failed: {}\n{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn norm(s: &str) -> String {
    s.replace("/var/www/wprust/reference/wp-eval/wp-content/themes", "THEMES")
        .replace("/var/www/wprust/rustfolio/web/wp-content/themes", "THEMES")
        .replace("/var/www/wprust/reference/wp-eval/wp-content", "CONTENT")
        .replace("/var/www/wprust/rustfolio/web/wp-content", "CONTENT")
        .replace("127.0.0.1:8082", "HOST")
        .replace("127.0.0.1:8081", "HOST")
}

fn reserialize(s: &str) -> String {
    let v: Value = serde_json::from_str(s).unwrap_or_else(|e| panic!("bad json from php ({e}): {s}"));
    norm(&serde_json::to_string(&v).unwrap())
}

fn ours(v: &Value) -> String {
    norm(&serde_json::to_string(&php_arrays(v)).unwrap())
}

/// PHP's `json_encode()` prints empty arrays as `[]`.
fn php_arrays(v: &Value) -> Value {
    match v {
        Value::Object(o) if o.is_empty() => Value::Array(Vec::new()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), php_arrays(v))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(php_arrays).collect()),
        _ => v.clone(),
    }
}

fn assert_same(label: &str, ours_s: &str, php_s: &str) {
    if ours_s != php_s {
        let a: Vec<char> = ours_s.chars().collect();
        let b: Vec<char> = php_s.chars().collect();
        let i = a.iter().zip(b.iter()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
        let from = i.saturating_sub(250);
        panic!(
            "{label} differs at char {i}\n ours: …{}…\n  php: …{}…",
            a[from..(i + 250).min(a.len())].iter().collect::<String>(),
            b[from..(i + 250).min(b.len())].iter().collect::<String>()
        );
    }
}

fn devdb_available() -> bool {
    std::net::TcpStream::connect(("127.0.0.1", rf_core::testing::TEST_DB_PORT)).is_ok() && std::path::Path::new(WP_PHP).exists()
}

/// An app with the fixture directory registered and `stylesheet`/`template` active.
fn build_app(db: &str, stylesheet: &str, template: &str) -> Arc<App> {
    let mut b = rf_core::testing::test_builder(db);
    let fx = fixtures();
    b.with_ctx(|ctx| {
        use rf_core::options::update_option;
        update_option(ctx, "stylesheet", json!(stylesheet), None).unwrap();
        update_option(ctx, "template", json!(template), None).unwrap();
        update_option(ctx, "current_theme", json!(stylesheet), None).unwrap();
        let root = |s: &str| if s.starts_with("rf") { fx.clone() } else { "/themes".to_string() };
        update_option(ctx, "stylesheet_root", json!(root(stylesheet)), None).unwrap();
        update_option(ctx, "template_root", json!(root(template)), None).unwrap();
        rf_core::options::delete_site_transient(ctx, "theme_roots").unwrap();
    });
    rf_theme::dirs::register_theme_directory(&mut b, &fx);
    rf_l10n::register(&mut b);
    rf_formatting::register(&mut b);
    rf_models::register(&mut b);
    rf_html::register(&mut b);
    rf_blocks::register(&mut b);
    rf_themejson::register(&mut b);
    rf_assets::register(&mut b);
    rf_theme::register(&mut b);
    rf_blocks::init(&mut b);
    b.build()
}

fn child_app() -> Option<(Arc<App>, &'static str)> {
    static APP: OnceLock<Arc<App>> = OnceLock::new();
    if !devdb_available() {
        eprintln!("skipping: dev database or wp-php unavailable");
        return None;
    }
    let db = "rf_test_theme_fx_child";
    Some((APP.get_or_init(|| build_app(db, "rfchild", "twentytwentyfive")).clone(), db))
}

fn request(app: &Arc<App>) -> Ctx {
    let ctx = Ctx::cli(app.clone());
    rf_theme::wp_settings_theme_setup(&ctx);
    rf_core::hooks::do_action(&ctx, "init", &[]);
    rf_core::hooks::do_action(&ctx, "wp_loaded", &[]);
    ctx
}

#[test]
fn fixture_themes_data_match_php() {
    let Some((app, db)) = child_app() else { return };
    let ctx = request(&app);
    let Some(php_out) = php(
        db,
        r#"$o = [];
        foreach ( wp_get_themes( array( 'errors' => null ) ) as $k => $t ) {
            $h = [];
            foreach ( ['Name','ThemeURI','Description','Author','AuthorURI','Version','Template','Status','Tags','TextDomain','DomainPath','RequiresWP','RequiresPHP','UpdateURI'] as $f ) { $h[$f] = $t->get( $f ); }
            $o[$k] = [
                'headers' => $h,
                'display' => [ $t->display( 'Name' ), $t->display( 'Author' ), $t->display( 'Description' ), $t->display( 'Tags' ), $t->display( 'Author', false ) ],
                'stylesheet' => $t->get_stylesheet(), 'template' => $t->get_template(),
                'screenshot' => $t->get_screenshot(), 'screenshot_rel' => $t->get_screenshot( 'relative' ),
                'block' => $t->is_block_theme(), 'exists' => $t->exists(),
                'parent' => $t->parent() ? $t->parent()->get_stylesheet() : false,
                'errors' => is_wp_error( $t->errors() ) ? [ $t->errors()->get_error_codes(), $t->errors()->get_error_messages() ] : false,
                'root' => $t->get_theme_root(), 'root_uri' => $t->get_theme_root_uri(),
                'ss_dir' => $t->get_stylesheet_directory(), 'ss_uri' => $t->get_stylesheet_directory_uri(),
                't_dir' => $t->get_template_directory(), 't_uri' => $t->get_template_directory_uri(),
                'folders' => $t->get_block_template_folders(),
                'page_templates' => $t->get_page_templates(),
                'post_tpl' => $t->get_page_templates( null, 'post' ),
                'product_tpl' => $t->get_page_templates( null, 'product' ),
                'post_templates' => $t->get_post_templates(),
                'file_path' => $t->get_file_path( 'theme.json' ),
                'string' => (string) $t,
                'allowed' => $t->is_allowed(),
            ];
        }
        echo json_encode( $o );"#,
    ) else {
        return;
    };
    let mut o = Map::new();
    for (k, t) in rf_theme::themes::wp_get_themes(&ctx, &rf_theme::themes::GetThemesArgs { errors: None }) {
        // RustFolio's bundled default theme is not installed in the PHP reference.
        if k == "rustfolio-one" {
            continue;
        }
        let mut h = Map::new();
        for f in ["Name", "ThemeURI", "Description", "Author", "AuthorURI", "Version", "Template", "Status", "Tags", "TextDomain", "DomainPath", "RequiresWP", "RequiresPHP", "UpdateURI"] {
            h.insert(f.into(), t.get(&ctx, f));
        }
        let opt = |s: Option<String>| s.map(Value::String).unwrap_or(Value::Bool(false));
        o.insert(
            k.clone(),
            json!({
                "headers": h,
                "display": [t.display(&ctx, "Name", true, true), t.display(&ctx, "Author", true, true), t.display(&ctx, "Description", true, true), t.display(&ctx, "Tags", true, true), t.display(&ctx, "Author", false, true)],
                "stylesheet": t.get_stylesheet(), "template": t.get_template(),
                "screenshot": opt(t.get_screenshot(&ctx, "uri")), "screenshot_rel": opt(t.get_screenshot(&ctx, "relative")),
                "block": t.is_block_theme(&ctx), "exists": t.exists(),
                "parent": t.parent().map(|p| json!(p.get_stylesheet())).unwrap_or(Value::Bool(false)),
                "errors": t.errors().map(|e| json!([e.get_error_codes(), e.get_error_messages()])).unwrap_or(Value::Bool(false)),
                "root": t.get_theme_root(), "root_uri": t.get_theme_root_uri(&ctx),
                "ss_dir": t.get_stylesheet_directory(), "ss_uri": t.get_stylesheet_directory_uri(&ctx),
                "t_dir": t.get_template_directory(), "t_uri": t.get_template_directory_uri(&ctx),
                "folders": t.get_block_template_folders().to_value(),
                "page_templates": t.get_page_templates(&ctx, None, "page"),
                "post_tpl": t.get_page_templates(&ctx, None, "post"),
                "product_tpl": t.get_page_templates(&ctx, None, "product"),
                "post_templates": t.get_post_templates(&ctx),
                "file_path": t.get_file_path(&ctx, "theme.json"),
                "string": t.to_display_string(&ctx),
                "allowed": t.is_allowed(),
            }),
        );
    }
    assert_same("wp_get_themes (fixtures)", &ours(&Value::Object(o)), &reserialize(&php_out));
}

#[test]
fn child_theme_directories_match_php() {
    let Some((app, db)) = child_app() else { return };
    let ctx = request(&app);
    let Some(php_out) = php(
        db,
        "echo json_encode( [ get_stylesheet(), get_template(), get_stylesheet_directory(), get_template_directory(), get_stylesheet_directory_uri(), get_template_directory_uri(), get_stylesheet_uri(), get_theme_root(), get_theme_root( 'twentytwentyfive' ), get_theme_root_uri(), get_theme_file_path( 'theme.json' ), get_theme_file_path( 'functions.php' ), get_theme_file_path(), get_theme_file_uri( '/templates/single.html' ), get_theme_file_uri( 'assets/css/editor-style.css' ), get_parent_theme_file_path( 'theme.json' ), get_parent_theme_file_uri( 'style.css' ), wp_get_theme()->get( 'Name' ), wp_get_theme()->parent()->get( 'Name' ), get_raw_theme_root( 'rfchild' ), get_raw_theme_root( 'twentytwentyfive', true ), get_theme_roots() ] );",
    ) else {
        return;
    };
    use rf_theme::dirs::*;
    let theme = rf_theme::wp_get_theme(&ctx, "", "");
    // RustFolio's bundled default theme is not installed in the PHP reference; it can still
    // reach PHP's result through the shared `theme_roots` transient, so drop it on both sides.
    let mut roots = get_theme_roots(&ctx);
    if let Value::Object(o) = &mut roots {
        o.shift_remove("rustfolio-one");
    }
    let ours_v = json!([
        get_stylesheet(&ctx),
        get_template(&ctx),
        get_stylesheet_directory(&ctx),
        get_template_directory(&ctx),
        get_stylesheet_directory_uri(&ctx),
        get_template_directory_uri(&ctx),
        get_stylesheet_uri(&ctx),
        get_theme_root(&ctx, ""),
        get_theme_root(&ctx, "twentytwentyfive"),
        get_theme_root_uri(&ctx, "", ""),
        get_theme_file_path(&ctx, "theme.json"),
        get_theme_file_path(&ctx, "functions.php"),
        get_theme_file_path(&ctx, ""),
        get_theme_file_uri(&ctx, "/templates/single.html"),
        get_theme_file_uri(&ctx, "assets/css/editor-style.css"),
        get_parent_theme_file_path(&ctx, "theme.json"),
        get_parent_theme_file_uri(&ctx, "style.css"),
        theme.get(&ctx, "Name"),
        theme.parent().map(|p| p.get(&ctx, "Name")).unwrap_or(Value::Null),
        get_raw_theme_root(&ctx, "rfchild", false),
        get_raw_theme_root(&ctx, "twentytwentyfive", true),
        roots,
    ]);
    let mut php_v: Value = serde_json::from_str(&php_out).unwrap_or_else(|e| panic!("bad json from php ({e}): {php_out}"));
    if let Some(Value::Object(o)) = php_v.as_array_mut().and_then(|a| a.last_mut()) {
        o.shift_remove("rustfolio-one");
    }
    assert_same("child theme directories", &ours(&ours_v), &reserialize(&serde_json::to_string(&php_v).unwrap()));
}

const TEMPLATES_PHP: &str = r#"$o = [];
foreach ( [ 'wp_template', 'wp_template_part' ] as $t ) { $o[ $t ] = array_map( fn( $x ) => (array) $x, get_block_templates( [], $t ) ); }
$o['page'] = array_map( fn( $x ) => (array) $x, get_block_templates( [ 'post_type' => 'page' ] ) );
$o['post'] = array_map( fn( $x ) => (array) $x, get_block_templates( [ 'post_type' => 'post' ] ) );
$o['sidebar'] = array_map( fn( $x ) => (array) $x, get_block_templates( [ 'area' => 'sidebar' ], 'wp_template_part' ) );
$o['one'] = (array) get_block_template( "rfchild//single" );
$o['parent_one'] = (array) get_block_template( "rfchild//index" );
$o['part'] = (array) get_block_template( "rfchild//header", 'wp_template_part' );
$o['other'] = get_block_template( "twentytwentyfive//single" );
$o['file'] = (array) get_block_file_template( "rfchild//rf-custom" );
$o['tplfile'] = _get_block_template_file( 'wp_template', 'index' );
$o['tplfile2'] = _get_block_template_file( 'wp_template_part', 'header' );
$o['resolve'] = (array) resolve_block_template( 'single', [ 'single-post-hello-world.php', 'single-post.php', 'single.php' ], '' );
$o['resolve_child_php'] = resolve_block_template( 'index', [ 'index.php' ], get_stylesheet_directory() . '/index.php' );
echo json_encode( $o );"#;

fn templates_ours(ctx: &Ctx) -> Value {
    use rf_theme::block_templates::*;
    let list = |v: Vec<WpBlockTemplate>| Value::Array(v.iter().map(WpBlockTemplate::to_value).collect());
    let one = |t: Option<WpBlockTemplate>| t.map(|t| t.to_value()).unwrap_or(Value::Null);
    let q = |pt: &str| TemplateQuery { post_type: Some(pt.into()), ..Default::default() };
    let file = |ty: &str, slug: &str| {
        _get_block_template_file(ctx, ty, slug)
            .map(|f| {
                let mut m = json!({"slug": f.slug, "path": f.path, "theme": f.theme, "type": f.r#type});
                if let Some(t) = &f.title {
                    m["title"] = json!(t);
                }
                if let Some(p) = &f.post_types {
                    m["postTypes"] = json!(p);
                }
                if let Some(a) = &f.area {
                    m["area"] = json!(a);
                }
                m
            })
            .unwrap_or(Value::Null)
    };
    let mut o = Map::new();
    o.insert("wp_template".into(), list(get_block_templates(ctx, &TemplateQuery::default(), "wp_template")));
    o.insert("wp_template_part".into(), list(get_block_templates(ctx, &TemplateQuery::default(), "wp_template_part")));
    o.insert("page".into(), list(get_block_templates(ctx, &q("page"), "wp_template")));
    o.insert("post".into(), list(get_block_templates(ctx, &q("post"), "wp_template")));
    o.insert("sidebar".into(), list(get_block_templates(ctx, &TemplateQuery { area: Some("sidebar".into()), ..Default::default() }, "wp_template_part")));
    o.insert("one".into(), one(get_block_template(ctx, "rfchild//single", "wp_template")));
    o.insert("parent_one".into(), one(get_block_template(ctx, "rfchild//index", "wp_template")));
    o.insert("part".into(), one(get_block_template(ctx, "rfchild//header", "wp_template_part")));
    o.insert("other".into(), one(get_block_template(ctx, "twentytwentyfive//single", "wp_template")));
    o.insert("file".into(), one(get_block_file_template(ctx, "rfchild//rf-custom", "wp_template")));
    o.insert("tplfile".into(), file("wp_template", "index"));
    o.insert("tplfile2".into(), file("wp_template_part", "header"));
    o.insert(
        "resolve".into(),
        one(rf_theme::resolve_block_template(ctx, "single", &["single-post-hello-world.php".into(), "single-post.php".into(), "single.php".into()], "")),
    );
    o.insert(
        "resolve_child_php".into(),
        one(rf_theme::resolve_block_template(ctx, "index", &["index.php".into()], &format!("{}/index.php", rf_theme::get_stylesheet_directory(ctx)))),
    );
    Value::Object(o)
}

#[test]
fn child_theme_block_templates_match_php() {
    let Some((app, db)) = child_app() else { return };
    let ctx = request(&app);
    let Some(php_out) = php(db, TEMPLATES_PHP) else { return };
    assert_same("child block templates", &ours(&templates_ours(&ctx)), &reserialize(&php_out));
}

#[test]
fn child_theme_patterns_match_php() {
    let Some((app, db)) = child_app() else { return };
    let ctx = request(&app);
    // PHP registered the theme patterns on `init` before the fixture directory existed:
    // drop them and register again.
    let code = "$r = WP_Block_Patterns_Registry::get_instance(); foreach ( $r->get_all_registered() as $p ) { if ( preg_match( '#^(rfchild|twentytwentyfive)/#', $p['name'] ) ) { $r->unregister( $p['name'] ); } }
        _register_theme_block_patterns();
        $o = []; foreach ( $r->get_all_registered() as $p ) { if ( preg_match( '#^(rfchild|twentytwentyfive)/#', $p['name'] ) ) { unset( $p['filePath'] ); $o[] = $p; } }
        echo json_encode( $o );";
    let Some(php_out) = php(db, code) else { return };
    let pats: Vec<Value> = rf_theme::patterns::get_all_registered_block_patterns(&ctx)
        .into_iter()
        .filter(|p| p.get("name").and_then(Value::as_str).is_some_and(|n| n.starts_with("rfchild/") || n.starts_with("twentytwentyfive/")))
        .map(|mut p| {
            p.shift_remove("filePath");
            Value::Object(p)
        })
        .collect();
    let pv: Vec<Value> = serde_json::from_str(&reserialize(&php_out)).unwrap();
    let ov: Vec<Value> = serde_json::from_str(&ours(&Value::Array(pats))).unwrap();
    let names = |v: &[Value]| v.iter().map(|p| p["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
    assert_eq!(names(&ov), names(&pv), "pattern names/order");
    for (a, b) in ov.iter().zip(pv.iter()) {
        assert_same(&format!("pattern {}", b["name"]), &serde_json::to_string(a).unwrap(), &serde_json::to_string(b).unwrap());
    }
}

#[test]
fn child_theme_locate_block_template_matches_php() {
    let Some((app, db)) = child_app() else { return };
    let cases: [(&str, Vec<&str>); 3] = [
        ("single", vec!["single-post-hello-world.php", "single-post.php", "single.php"]),
        ("page", vec!["page-sample-page.php", "page-2.php", "page.php"]),
        ("frontpage", vec!["front-page.php"]),
    ];
    for (ty, list) in cases {
        let ctx = request(&app);
        let list_php = format!("[{}]", list.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(","));
        let code = format!(
            "$r = locate_block_template( '', '{ty}', {list_php} ); global $_wp_current_template_id, $_wp_current_template_content; echo json_encode( [ basename( $r ), $_wp_current_template_id, $_wp_current_template_content ] );"
        );
        let Some(php_out) = php(db, &code) else { return };
        let list: Vec<String> = list.iter().map(|s| s.to_string()).collect();
        let r = rf_theme::locate_block_template(&ctx, "", ty, &list);
        let cur = rf_theme::template_loader::current_template(&ctx);
        let ours_v = json!([
            match r {
                rf_theme::template_loader::LocatedTemplate::Canvas => "template-canvas.php".to_string(),
                rf_theme::template_loader::LocatedTemplate::Php(p) => rf_theme::util::basename(&p),
                rf_theme::template_loader::LocatedTemplate::FindTemplateJson(_) => "json".to_string(),
            },
            cur.id,
            cur.content,
        ]);
        assert_same(&format!("locate_block_template child {ty}"), &ours(&ours_v), &reserialize(&php_out));
    }
}

#[test]
fn child_theme_global_styles_match_php() {
    let Some((app, db)) = child_app() else { return };
    let ctx = request(&app);
    // The theme.json data were resolved during PHP's load with the parent only: reset them.
    let Some(php_out) = php(
        db,
        "WP_Theme_JSON_Resolver::clean_cached_data(); wp_clean_theme_json_cache(); echo json_encode( [ wp_get_global_stylesheet(), wp_get_global_settings( array( 'color', 'palette' ) ), wp_get_theme_data_custom_templates(), wp_get_theme_data_template_parts() ] );",
    ) else {
        return;
    };
    let ours_v = json!([
        rf_themejson::global_styles::wp_get_global_stylesheet(&ctx, &[]),
        rf_themejson::global_styles::wp_get_global_settings(&ctx, &["color", "palette"], &Default::default()),
        Value::Object(rf_themejson::global_styles::wp_get_theme_data_custom_templates(&ctx).into_iter().collect()),
        Value::Object(rf_themejson::global_styles::wp_get_theme_data_template_parts(&ctx).into_iter().collect()),
    ]);
    assert_same("child global styles", &ours(&ours_v), &reserialize(&php_out));
}

const SWITCH_OPTIONS: [&str; 7] = ["template", "stylesheet", "current_theme", "theme_switched", "template_root", "stylesheet_root", "theme_mods_rfchild"];

#[test]
fn switch_to_child_theme_in_other_root_matches_php() {
    if !devdb_available() {
        return;
    }
    let php_db = "rf_test_theme_fx_switch_php";
    let _php_app = build_app(php_db, "twentytwentyfour", "twentytwentyfour");
    let list = format!("[{}]", SWITCH_OPTIONS.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(","));
    let report = format!(
        "global $wpdb; $o = []; foreach ( {list} as $n ) {{ $o[ $n ] = $wpdb->get_row( $wpdb->prepare( \"SELECT option_value, autoload FROM $wpdb->options WHERE option_name = %s\", $n ), ARRAY_A ); }} echo json_encode( [ $o, get_stylesheet_directory(), get_template_directory(), is_child_theme() ] );"
    );
    let Some(php_out) = php(php_db, &format!("switch_theme( 'rfchild' ); {report}")) else { return };
    let app = build_app("rf_test_theme_fx_switch", "twentytwentyfour", "twentytwentyfour");
    let ctx = request(&app);
    rf_theme::switch_theme(&ctx, "rfchild").unwrap();
    let mut o = Map::new();
    for n in SWITCH_OPTIONS {
        let row = ctx.db().get_row("SELECT option_value, autoload FROM wp_options WHERE option_name = ?", (n,)).unwrap();
        o.insert(n.into(), row.map(|r| json!({"option_value": r.s("option_value"), "autoload": r.s("autoload")})).unwrap_or(Value::Null));
    }
    rf_theme::dirs::wp_set_template_globals(&ctx);
    let ours_v = json!([o, rf_theme::get_stylesheet_directory(&ctx), rf_theme::get_template_directory(&ctx), rf_theme::dirs::is_child_theme(&ctx)]);
    assert_same("switch_theme to child", &ours(&ours_v), &reserialize(&php_out));
}
