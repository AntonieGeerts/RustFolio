//! Live comparisons against PHP WordPress 7.1.5 (`/var/www/wprust/reference/wp-php`) run on
//! this test's own database copies (`RF_WP_DB=rf_test_theme_*`). Skipped when the tool or
//! the dev database is unavailable.

use rf_core::{App, Ctx, Map, Value, json};
use std::process::Command;
use std::sync::{Arc, OnceLock};

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

fn php(db: &str, code: &str) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        eprintln!("skipping: {WP_PHP} not available");
        return None;
    }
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
    norm(&serde_json::to_string(v).unwrap())
}

fn assert_same(label: &str, ours_s: &str, php_s: &str) {
    if ours_s != php_s {
        let a: Vec<char> = ours_s.chars().collect();
        let b: Vec<char> = php_s.chars().collect();
        let i = a.iter().zip(b.iter()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
        let from = i.saturating_sub(200);
        panic!(
            "{label} differs at char {i}\n ours: …{}…\n  php: …{}…",
            a[from..(i + 200).min(a.len())].iter().collect::<String>(),
            b[from..(i + 200).min(b.len())].iter().collect::<String>()
        );
    }
}

fn devdb_available() -> bool {
    std::net::TcpStream::connect(("127.0.0.1", rf_core::testing::TEST_DB_PORT)).is_ok() && std::path::Path::new(WP_PHP).exists()
}

/// Builds an app on a fresh copy of wp_ref with `theme` active. `prepare` runs PHP against
/// the copy before boot (e.g. to insert posts).
fn build_app(db: &str, theme: &str, prepare: Option<&str>) -> Arc<App> {
    let mut b = rf_core::testing::test_builder(db);
    b.with_ctx(|ctx| {
        rf_core::options::update_option(ctx, "stylesheet", json!(theme), None).unwrap();
        rf_core::options::update_option(ctx, "template", json!(theme), None).unwrap();
        rf_core::options::update_option(ctx, "current_theme", json!(theme), None).unwrap();
    });
    if let Some(code) = prepare {
        php(db, code);
    }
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

fn app_for(theme: &str) -> Option<Arc<App>> {
    static TT5: OnceLock<Arc<App>> = OnceLock::new();
    static TT4: OnceLock<Arc<App>> = OnceLock::new();
    static TT3: OnceLock<Arc<App>> = OnceLock::new();
    if !devdb_available() {
        eprintln!("skipping: dev database or wp-php unavailable");
        return None;
    }
    let cell = match theme {
        "twentytwentyfive" => &TT5,
        "twentytwentyfour" => &TT4,
        _ => &TT3,
    };
    Some(cell.get_or_init(|| build_app(&db_for(theme), theme, None)).clone())
}

fn db_for(theme: &str) -> String {
    format!("rf_test_theme_{}", &theme[6..])
}

/// A request context after wp-settings.php's theme phase and `init`/`wp_loaded`.
fn request(app: &Arc<App>) -> Ctx {
    let ctx = Ctx::cli(app.clone());
    rf_theme::wp_settings_theme_setup(&ctx);
    rf_core::hooks::do_action(&ctx, "init", &[]);
    rf_core::hooks::do_action(&ctx, "wp_loaded", &[]);
    ctx
}

const THEMES: [&str; 3] = ["twentytwentyfive", "twentytwentyfour", "twentytwentythree"];

#[test]
fn themes_data_match_php() {
    let Some(app) = app_for("twentytwentyfive") else { return };
    let ctx = request(&app);
    let php_out = php(
        &db_for("twentytwentyfive"),
        r#"$o = [];
        foreach ( wp_get_themes( array( 'errors' => null ) ) as $k => $t ) {
            $h = [];
            foreach ( ['Name','ThemeURI','Description','Author','AuthorURI','Version','Template','Status','Tags','TextDomain','DomainPath','RequiresWP','RequiresPHP','UpdateURI'] as $f ) { $h[$f] = $t->get( $f ); }
            $o[$k] = [
                'headers' => $h,
                'display' => [ $t->display( 'Name' ), $t->display( 'Author' ), $t->display( 'Description' ), $t->display( 'Tags' ) ],
                'stylesheet' => $t->get_stylesheet(), 'template' => $t->get_template(),
                'screenshot' => $t->get_screenshot(), 'screenshot_rel' => $t->get_screenshot( 'relative' ),
                'block' => $t->is_block_theme(), 'exists' => $t->exists(),
                'parent' => $t->parent() ? $t->parent()->get_stylesheet() : false,
                'errors' => is_wp_error( $t->errors() ) ? $t->errors()->get_error_codes() : false,
                'root' => $t->get_theme_root(), 'root_uri' => $t->get_theme_root_uri(),
                'ss_dir' => $t->get_stylesheet_directory(), 'ss_uri' => $t->get_stylesheet_directory_uri(),
                'folders' => $t->get_block_template_folders(),
                'page_templates' => $t->get_page_templates(),
                'post_templates' => $t->get_post_templates(),
                'file_path' => $t->get_file_path( 'theme.json' ),
                'string' => (string) $t,
            ];
        }
        echo json_encode( $o );"#,
    );
    let Some(php_out) = php_out else { return };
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
                "display": [t.display(&ctx, "Name", true, true), t.display(&ctx, "Author", true, true), t.display(&ctx, "Description", true, true), t.display(&ctx, "Tags", true, true)],
                "stylesheet": t.get_stylesheet(), "template": t.get_template(),
                "screenshot": opt(t.get_screenshot(&ctx, "uri")), "screenshot_rel": opt(t.get_screenshot(&ctx, "relative")),
                "block": t.is_block_theme(&ctx), "exists": t.exists(),
                "parent": t.parent().map(|p| json!(p.get_stylesheet())).unwrap_or(Value::Bool(false)),
                "errors": t.errors().map(|e| json!(e.get_error_codes())).unwrap_or(Value::Bool(false)),
                "root": t.get_theme_root(), "root_uri": t.get_theme_root_uri(&ctx),
                "ss_dir": t.get_stylesheet_directory(), "ss_uri": t.get_stylesheet_directory_uri(&ctx),
                "folders": t.get_block_template_folders().to_value(),
                "page_templates": t.get_page_templates(&ctx, None, "page"),
                "post_templates": t.get_post_templates(&ctx),
                "file_path": t.get_file_path(&ctx, "theme.json"),
                "string": t.to_display_string(&ctx),
            }),
        );
    }
    let ours_s = ours(&php_arrays(&Value::Object(o)));
    assert_same("wp_get_themes", &ours_s, &reserialize(&php_out));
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

#[test]
fn theme_supports_after_setup_match_php() {
    for theme in THEMES {
        let Some(app) = app_for(theme) else { return };
        let ctx = request(&app);
        let Some(php_out) = php(
            &db_for(theme),
            "echo json_encode( array( $GLOBALS['_wp_theme_features'], current_theme_supports( 'html5', 'gallery' ), current_theme_supports( 'post-formats', 'aside' ), get_theme_support( 'html5' ), $GLOBALS['editor_styles'] ?? null, get_editor_stylesheets(), wp_is_block_theme(), get_registered_theme_feature( 'post-formats' ) ) );",
        ) else {
            return;
        };
        let features: Map<String, Value> = rf_theme::supports::theme_features(&ctx).into_iter().collect();
        let es = rf_theme::mods::editor_styles(&ctx);
        let ours_v = json!([
            features,
            rf_theme::current_theme_supports(&ctx, "html5", &[json!("gallery")]),
            rf_theme::current_theme_supports(&ctx, "post-formats", &[json!("aside")]),
            rf_theme::get_theme_support(&ctx, "html5"),
            if es.is_empty() { Value::Null } else { json!(es) },
            rf_theme::mods::get_editor_stylesheets(&ctx),
            rf_theme::wp_is_block_theme(&ctx),
            rf_theme::supports::get_registered_theme_feature(&ctx, "post-formats"),
        ]);
        let mut php_v: Value = serde_json::from_str(&php_out).unwrap();
        // `prepare_callback` is a PHP callable (`{}` in JSON); ours marks it "callable".
        if let Some(sir) = php_v[7].get_mut("show_in_rest").and_then(Value::as_object_mut) {
            sir.insert("prepare_callback".into(), json!("callable"));
        }
        assert_same(&format!("theme features ({theme})"), &ours(&php_arrays(&ours_v)), &norm(&serde_json::to_string(&php_v).unwrap()));
    }
}

const TEMPLATES_PHP: &str = r#"$o = [];
foreach ( [ 'wp_template', 'wp_template_part' ] as $t ) { $o[ $t ] = array_map( fn( $x ) => (array) $x, get_block_templates( [], $t ) ); }
$o['page'] = array_map( fn( $x ) => (array) $x, get_block_templates( [ 'post_type' => 'page' ] ) );
$o['slugs'] = array_map( fn( $x ) => (array) $x, get_block_templates( [ 'slug__in' => [ 'single', 'index', 'nope' ] ] ) );
$o['area'] = array_map( fn( $x ) => (array) $x, get_block_templates( [ 'area' => 'header' ], 'wp_template_part' ) );
$s = get_stylesheet();
$o['one'] = (array) get_block_template( "$s//index" );
$o['part'] = (array) get_block_template( "$s//footer", 'wp_template_part' );
$o['file'] = (array) get_block_file_template( "$s//single" );
$o['missing'] = get_block_template( "$s//does-not-exist" );
$o['resolve'] = (array) resolve_block_template( 'single', [ 'single-post-hello-world.php', 'single-post.php', 'single.php' ], '' );
$o['hierarchy'] = [ get_template_hierarchy( 'single-post-hello-world' ), get_template_hierarchy( 'taxonomy-post_format-post-format-aside' ), get_template_hierarchy( 'page-about', false, 'page' ), get_template_hierarchy( 'category-news' ), get_template_hierarchy( 'front-page' ), get_template_hierarchy( 'attachment' ) ];
$o['types'] = get_default_block_template_types();
$o['areas'] = get_allowed_block_template_part_areas();
echo json_encode( $o );"#;

fn templates_ours(ctx: &Ctx) -> Value {
    use rf_theme::block_templates::*;
    let list = |v: Vec<WpBlockTemplate>| Value::Array(v.iter().map(WpBlockTemplate::to_value).collect());
    let one = |t: Option<WpBlockTemplate>| t.map(|t| t.to_value()).unwrap_or(Value::Null);
    let s = rf_theme::get_stylesheet(ctx);
    let mut o = Map::new();
    o.insert("wp_template".into(), list(get_block_templates(ctx, &TemplateQuery::default(), "wp_template")));
    o.insert("wp_template_part".into(), list(get_block_templates(ctx, &TemplateQuery::default(), "wp_template_part")));
    o.insert("page".into(), list(get_block_templates(ctx, &TemplateQuery { post_type: Some("page".into()), ..Default::default() }, "wp_template")));
    o.insert(
        "slugs".into(),
        list(get_block_templates(ctx, &TemplateQuery { slug__in: vec!["single".into(), "index".into(), "nope".into()], ..Default::default() }, "wp_template")),
    );
    o.insert("area".into(), list(get_block_templates(ctx, &TemplateQuery { area: Some("header".into()), ..Default::default() }, "wp_template_part")));
    o.insert("one".into(), one(get_block_template(ctx, &format!("{s}//index"), "wp_template")));
    o.insert("part".into(), one(get_block_template(ctx, &format!("{s}//footer"), "wp_template_part")));
    o.insert("file".into(), one(get_block_file_template(ctx, &format!("{s}//single"), "wp_template")));
    o.insert("missing".into(), one(get_block_template(ctx, &format!("{s}//does-not-exist"), "wp_template")));
    o.insert(
        "resolve".into(),
        one(rf_theme::resolve_block_template(ctx, "single", &["single-post-hello-world.php".into(), "single-post.php".into(), "single.php".into()], "")),
    );
    o.insert(
        "hierarchy".into(),
        json!([
            get_template_hierarchy(ctx, "single-post-hello-world", false, ""),
            get_template_hierarchy(ctx, "taxonomy-post_format-post-format-aside", false, ""),
            get_template_hierarchy(ctx, "page-about", false, "page"),
            get_template_hierarchy(ctx, "category-news", false, ""),
            get_template_hierarchy(ctx, "front-page", false, ""),
            get_template_hierarchy(ctx, "attachment", false, ""),
        ]),
    );
    o.insert("types".into(), Value::Object(get_default_block_template_types(ctx).into_iter().collect()));
    o.insert("areas".into(), Value::Array(get_allowed_block_template_part_areas(ctx)));
    Value::Object(o)
}

#[test]
fn block_templates_match_php() {
    for theme in THEMES {
        let Some(app) = app_for(theme) else { return };
        let ctx = request(&app);
        let Some(php_out) = php(&db_for(theme), TEMPLATES_PHP) else { return };
        assert_same(&format!("block templates ({theme})"), &ours(&php_arrays(&templates_ours(&ctx))), &reserialize(&php_out));
    }
}

#[test]
fn customized_templates_from_db_match_php() {
    if !devdb_available() {
        return;
    }
    let db = "rf_test_theme_custom";
    let prepare = r#"
        $id = wp_insert_post( [ 'post_date' => '2024-01-01 10:00:00', 'post_type' => 'wp_template', 'post_name' => 'single', 'post_title' => 'Single Posts', 'post_excerpt' => 'Customized single', 'post_status' => 'publish', 'post_author' => 1,
            'post_content' => '<!-- wp:template-part {"slug":"header"} /--><!-- wp:paragraph --><p>Custom single</p><!-- /wp:paragraph -->' ] );
        wp_set_post_terms( $id, 'twentytwentyfive', 'wp_theme' );
        update_post_meta( $id, 'origin', 'theme' );
        $id = wp_insert_post( [ 'post_date' => '2024-01-02 10:00:00', 'post_type' => 'wp_template', 'post_name' => 'page-sample-page', 'post_title' => '', 'post_status' => 'publish', 'post_author' => 1,
            'post_content' => '<!-- wp:paragraph --><p>Sample page template</p><!-- /wp:paragraph -->' ] );
        wp_set_post_terms( $id, 'twentytwentyfive', 'wp_theme' );
        $id = wp_insert_post( [ 'post_date' => '2024-01-03 10:00:00', 'post_type' => 'wp_template', 'post_name' => 'author-admin', 'post_title' => 'author-admin', 'post_status' => 'publish', 'post_author' => 1, 'post_content' => 'x' ] );
        wp_set_post_terms( $id, 'twentytwentyfive', 'wp_theme' );
        $id = wp_insert_post( [ 'post_date' => '2024-01-04 10:00:00', 'post_type' => 'wp_template', 'post_name' => 'single', 'post_title' => 'Other theme', 'post_status' => 'publish', 'post_author' => 1, 'post_content' => 'other' ] );
        wp_set_post_terms( $id, 'twentytwentyfour', 'wp_theme' );
        $id = wp_insert_post( [ 'post_date' => '2024-01-05 10:00:00', 'post_type' => 'wp_template_part', 'post_name' => 'header', 'post_title' => 'Header', 'post_status' => 'publish', 'post_author' => 1,
            'post_content' => '<!-- wp:site-title /--><!-- wp:navigation /-->' ] );
        wp_set_post_terms( $id, 'twentytwentyfive', 'wp_theme' );
        wp_set_post_terms( $id, 'header', 'wp_template_part_area' );
        $id = wp_insert_post( [ 'post_date' => '2024-01-06 10:00:00', 'post_type' => 'wp_template_part', 'post_name' => 'my-part', 'post_title' => 'My part', 'post_status' => 'draft', 'post_author' => 1, 'post_content' => 'draft part' ] );
        wp_set_post_terms( $id, 'twentytwentyfive', 'wp_theme' );
        wp_set_post_terms( $id, 'uncategorized', 'wp_template_part_area' );
        echo 'ok';
    "#;
    static APP: OnceLock<Arc<App>> = OnceLock::new();
    let app = APP.get_or_init(|| build_app(db, "twentytwentyfive", Some(prepare))).clone();
    let ctx = request(&app);
    let Some(php_out) = php(db, TEMPLATES_PHP) else { return };
    assert_same("customized block templates", &ours(&php_arrays(&templates_ours(&ctx))), &reserialize(&php_out));
    // wp_id queries include drafts.
    let id = ctx.db().get_var("SELECT ID FROM wp_posts WHERE post_name = 'my-part'", ()).unwrap().unwrap();
    let Some(php_out) = php(db, &format!("echo json_encode( array_map( fn( $x ) => (array) $x, get_block_templates( [ 'wp_id' => {id} ], 'wp_template_part' ) ) );")) else { return };
    let q = rf_theme::TemplateQuery { wp_id: Some(id.parse().unwrap()), ..Default::default() };
    let v = Value::Array(rf_theme::get_block_templates(&ctx, &q, "wp_template_part").iter().map(|t| t.to_value()).collect());
    assert_same("wp_id query", &ours(&v), &reserialize(&php_out));
}

fn strip_file_path(v: &mut Value) {
    if let Value::Array(a) = v {
        for p in a {
            if let Value::Object(o) = p {
                o.shift_remove("filePath");
            }
        }
    }
}

#[test]
fn theme_patterns_match_php() {
    for theme in THEMES {
        let Some(app) = app_for(theme) else { return };
        let ctx = request(&app);
        let code = format!(
            "$o = []; foreach ( WP_Block_Patterns_Registry::get_instance()->get_all_registered() as $p ) {{ if ( str_starts_with( $p['name'], '{theme}/' ) ) {{ $o[] = $p; }} }}
             echo json_encode( [ $o, WP_Block_Pattern_Categories_Registry::get_instance()->get_all_registered() ] );"
        );
        let Some(php_out) = php(&db_for(theme), &code) else { return };
        let mut php_v: Value = serde_json::from_str(&php_out).unwrap();
        strip_file_path(&mut php_v[0]);
        let mut pats = Value::Array(
            rf_theme::patterns::get_all_registered_block_patterns(&ctx)
                .into_iter()
                .filter(|p| p.get("name").and_then(Value::as_str).is_some_and(|n| n.starts_with(&format!("{theme}/"))))
                .map(Value::Object)
                .collect(),
        );
        strip_file_path(&mut pats);
        let cats = Value::Array(rf_theme::patterns::get_all_registered_block_pattern_categories(&ctx).into_iter().map(Value::Object).collect());
        let ours_v = json!([pats, cats]);
        let (o, p) = (ours(&php_arrays(&ours_v[0])), norm(&serde_json::to_string(&php_v[0]).unwrap()));
        // Compare pattern by pattern for readable failures.
        let ov: Vec<Value> = serde_json::from_str(&o).unwrap();
        let pv: Vec<Value> = serde_json::from_str(&p).unwrap();
        assert_eq!(ov.len(), pv.len(), "{theme}: pattern count");
        assert!(!pv.is_empty() || theme == "twentytwentyfour" || theme == "twentytwentythree");
        for (a, b) in ov.iter().zip(pv.iter()) {
            assert_same(&format!("pattern {}", b["name"]), &serde_json::to_string(a).unwrap(), &serde_json::to_string(b).unwrap());
        }
        assert_same(&format!("pattern categories ({theme})"), &ours(&php_arrays(&ours_v[1])), &norm(&serde_json::to_string(&php_v[1]).unwrap()));
    }
}

#[test]
fn theme_mods_and_custom_logo_match_php() {
    if !devdb_available() {
        return;
    }
    let db = "rf_test_theme_mods";
    let prepare = r#"
        $up = wp_upload_dir();
        $id = wp_insert_attachment( [ 'post_mime_type' => 'image/png', 'post_title' => 'logo', 'post_status' => 'inherit' ], $up['path'] . '/rf-logo.png' );
        wp_update_attachment_metadata( $id, [ 'width' => 120, 'height' => 40, 'file' => ltrim( $up['subdir'] . '/rf-logo.png', '/' ), 'sizes' => [] ] );
        set_theme_mod( 'custom_logo', $id );
        set_theme_mod( 'rf_mod', [ 'a' => 1, 'b' => 'two' ] );
        echo $id;
    "#;
    let app = build_app(db, "twentytwentyfive", Some(prepare));
    let ctx = request(&app);
    rf_theme::set_theme_mod(&ctx, "rf_rust_mod", json!("from rust")).unwrap();
    let Some(php_out) = php(
        db,
        "echo json_encode( [ get_theme_mods(), get_theme_mod( 'missing', '%s/img/%2$s.png' ), get_theme_mod( 'missing2', '100%' ), get_theme_mod( 'rf_mod' ), has_custom_logo(), get_custom_logo(), get_header_image(), get_background_color(), display_header_text(), wp_customize_url( 'twentytwentyfour' ) ] );",
    ) else {
        return;
    };
    let ours_v = json!([
        rf_theme::get_theme_mods(&ctx),
        rf_theme::get_theme_mod(&ctx, "missing", json!("%s/img/%2$s.png")),
        rf_theme::get_theme_mod(&ctx, "missing2", json!("100%")),
        rf_theme::get_theme_mod(&ctx, "rf_mod", Value::Bool(false)),
        rf_theme::mods::has_custom_logo(&ctx),
        rf_theme::get_custom_logo(&ctx, 0),
        rf_theme::mods::get_header_image(&ctx).map(Value::String).unwrap_or(Value::Bool(false)),
        rf_theme::mods::get_background_color(&ctx),
        rf_theme::mods::display_header_text(&ctx),
        rf_theme::mods::wp_customize_url(&ctx, "twentytwentyfour"),
    ]);
    assert_same("theme mods / custom logo", &ours(&ours_v), &reserialize(&php_out));
    // remove_theme_mod() round trip.
    rf_theme::remove_theme_mod(&ctx, "rf_rust_mod").unwrap();
    let Some(php_out) = php(db, "echo json_encode( array_keys( get_theme_mods() ) );") else { return };
    let keys: Vec<String> = rf_theme::get_theme_mods(&ctx).keys().cloned().collect();
    assert_same("theme mod keys", &ours(&json!(keys)), &reserialize(&php_out));
}

#[test]
fn block_template_html_matches_php() {
    let Some(app) = app_for("twentytwentyfive") else { return };
    let ctx = request(&app);
    let content = r#"<!-- wp:html --><main class="x">Hello "world" -- it's [unknown]x[/unknown] ]]></main><!-- /wp:html -->

<p>Some <em>text</em> :) ...</p>"#;
    rf_theme::template_loader::set_current_template(&ctx, Some("twentytwentyfive//rf".into()), Some(content.into()));
    let ours_html = rf_theme::get_the_block_template_html(&ctx);
    let code = format!(
        "global $_wp_current_template_content, $_wp_current_template_id; $_wp_current_template_id = 'twentytwentyfive//rf'; $_wp_current_template_content = {}; echo get_the_block_template_html();",
        php_string(content)
    );
    let Some(php_out) = php(&db_for("twentytwentyfive"), &code) else { return };
    assert_same("get_the_block_template_html", &norm(&ours_html), &norm(&php_out));
    // Skip link on an existing id.
    let html = rf_theme::template_loader::_block_template_add_skip_link(&ctx, "<div class=\"wp-site-blocks\"><header></header><main id=\"m\">x</main></div>");
    let Some(php_out) = php(&db_for("twentytwentyfive"), "echo _block_template_add_skip_link( '<div class=\"wp-site-blocks\"><header></header><main id=\"m\">x</main></div>' );") else { return };
    assert_same("skip link", &html, &php_out);
}

fn php_string(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[test]
fn pattern_file_rendering_matches_php_include() {
    for theme in THEMES {
        let Some(app) = app_for(theme) else { return };
        let ctx = request(&app);
        let dir = format!("{}/patterns", rf_theme::get_template_directory(&ctx));
        let mut files: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        files.sort();
        let code = format!(
            "$o = []; foreach ( {} as $f ) {{ ob_start(); include get_template_directory() . '/patterns/' . $f; $o[ $f ] = ob_get_clean(); }} echo json_encode( $o );",
            php_list(&files)
        );
        let Some(php_out) = php(&db_for(theme), &code) else { return };
        let php_v: Map<String, Value> = serde_json::from_str(&php_out).unwrap();
        for f in &files {
            let ours_c = rf_theme::php_template::load_pattern_file(&ctx, std::path::Path::new(&format!("{dir}/{f}"))).unwrap();
            assert_same(&format!("pattern file {theme}/{f}"), &norm(&ours_c), &norm(php_v[f].as_str().unwrap()));
        }
    }
}

#[test]
fn custom_background_and_header_match_php() {
    let Some(app) = app_for("twentytwentythree") else { return };
    let ctx = request(&app);
    let setup_php = "add_theme_support( 'custom-background', array( 'default-color' => 'ffffff', 'default-image' => '%1$s/bg.png' ) ); add_theme_support( 'custom-header', array( 'width' => 100, 'height' => 80, 'default-image' => '%s/header.jpg', 'default-text-color' => '333' ) ); add_theme_support( 'custom-logo', array( 'height' => 100, 'header-text' => array( 'site-title', 'site-description' ) ) ); add_theme_support( 'post-thumbnails', array( 'post' ) ); add_theme_support( 'post-thumbnails', array( 'page', 'post' ) ); add_theme_support( 'html5', array( 'gallery' ) ); add_theme_support( 'post-formats', array( 'aside', 'bogus', 'video' ) ); _custom_header_background_just_in_time();";
    let code = format!(
        "{setup_php} ob_start(); _custom_background_cb(); $bg = ob_get_clean(); echo json_encode( [ $bg, get_custom_header(), get_header_image(), get_header_image_tag(), display_header_text(), get_header_textcolor(), get_theme_support( 'custom-header' ), get_theme_support( 'custom-background' ), get_theme_support( 'custom-logo' ), get_theme_support( 'post-thumbnails' ), get_theme_support( 'html5' ), get_theme_support( 'post-formats' ), current_theme_supports( 'post-thumbnails', 'page' ), current_theme_supports( 'custom-header', 'uploads' ), get_theme_support( 'custom-logo', 'header-text' ), get_theme_support( 'custom-header', 'nope' ) ] );"
    );
    let Some(php_out) = php(&db_for("twentytwentythree"), &code) else { return };
    use rf_theme::supports::{add_theme_support as add, get_theme_support_arg};
    add(&ctx, "custom-background", vec![json!({"default-color": "ffffff", "default-image": "%1$s/bg.png"})]);
    add(&ctx, "custom-header", vec![json!({"width": 100, "height": 80, "default-image": "%s/header.jpg", "default-text-color": "333"})]);
    add(&ctx, "custom-logo", vec![json!({"height": 100, "header-text": ["site-title", "site-description"]})]);
    add(&ctx, "post-thumbnails", vec![json!(["post"])]);
    add(&ctx, "post-thumbnails", vec![json!(["page", "post"])]);
    add(&ctx, "html5", vec![json!(["gallery"])]);
    add(&ctx, "post-formats", vec![json!(["aside", "bogus", "video"])]);
    rf_theme::supports::_custom_header_background_just_in_time(&ctx);
    let bg = ctx.capture(|| rf_theme::mods::_custom_background_cb(&ctx));
    let ours_v = json!([
        bg,
        rf_theme::mods::get_custom_header(&ctx),
        rf_theme::mods::get_header_image(&ctx).map(Value::String).unwrap_or(Value::Bool(false)),
        rf_theme::mods::get_header_image_tag(&ctx, &Map::new()),
        rf_theme::mods::display_header_text(&ctx),
        rf_theme::mods::get_header_textcolor(&ctx),
        rf_theme::get_theme_support(&ctx, "custom-header"),
        rf_theme::get_theme_support(&ctx, "custom-background"),
        rf_theme::get_theme_support(&ctx, "custom-logo"),
        rf_theme::get_theme_support(&ctx, "post-thumbnails"),
        rf_theme::get_theme_support(&ctx, "html5"),
        rf_theme::get_theme_support(&ctx, "post-formats"),
        rf_theme::current_theme_supports(&ctx, "post-thumbnails", &[json!("page")]),
        rf_theme::current_theme_supports(&ctx, "custom-header", &[json!("uploads")]),
        get_theme_support_arg(&ctx, "custom-logo", "header-text"),
        get_theme_support_arg(&ctx, "custom-header", "nope"),
    ]);
    assert_same("custom background/header", &ours(&ours_v), &reserialize(&php_out));
}

fn php_list(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|s| php_string(s)).collect::<Vec<_>>().join(","))
}

const SWITCH_OPTIONS: [&str; 8] =
    ["template", "stylesheet", "current_theme", "theme_switched", "theme_mods_twentytwentyfour", "theme_switch_menu_locations", "template_root", "stylesheet_root"];

#[test]
fn switch_theme_matches_php() {
    if !devdb_available() {
        return;
    }
    let php_db = "rf_test_theme_switch_php";
    let _php_app = build_app(php_db, "twentytwentyfive", None);
    // Report from the same PHP process (a new request would run check_theme_switched()).
    let report = format!(
        "global $wpdb; $o = []; foreach ( {} as $n ) {{ $o[ $n ] = $wpdb->get_row( $wpdb->prepare( \"SELECT option_value, autoload FROM $wpdb->options WHERE option_name = %s\", $n ), ARRAY_A ); }} echo json_encode( $o );",
        php_list(&SWITCH_OPTIONS.map(String::from))
    );
    let Some(php_out) = php(php_db, &format!("switch_theme( 'twentytwentyfour' ); {report}")) else { return };
    let app = build_app("rf_test_theme_switch", "twentytwentyfive", None);
    let ctx = request(&app);
    rf_theme::switch_theme(&ctx, "twentytwentyfour").unwrap();
    let mut o = Map::new();
    for n in SWITCH_OPTIONS {
        let row = ctx.db().get_row("SELECT option_value, autoload FROM wp_options WHERE option_name = ?", (n,)).unwrap();
        o.insert(n.into(), row.map(|r| json!({"option_value": r.s("option_value"), "autoload": r.s("autoload")})).unwrap_or(Value::Null));
    }
    assert_same("switch_theme options", &ours(&Value::Object(o)), &reserialize(&php_out));
    assert_eq!(rf_theme::get_stylesheet(&ctx), "twentytwentyfour");
    assert_eq!(rf_theme::wp_get_theme(&ctx, "", "").get_stylesheet(), "twentytwentyfour");
}

#[test]
fn locate_block_template_matches_php() {
    for theme in ["twentytwentyfive", "twentytwentythree"] {
        let Some(app) = app_for(theme) else { return };
        let cases: [(&str, &str, Vec<&str>); 4] = [
            ("", "single", vec!["single-post-hello-world.php", "single-post.php", "single.php"]),
            ("", "page", vec!["page-sample-page.php", "page-2.php", "page.php"]),
            ("", "search", vec!["search.php"]),
            ("", "embed", vec!["embed-post.php", "embed.php"]),
        ];
        for (template, ty, list) in cases {
            let ctx = request(&app);
            let code = format!(
                "$r = locate_block_template( '{template}', '{ty}', {} ); global $_wp_current_template_id, $_wp_current_template_content; echo json_encode( [ basename( $r ), $_wp_current_template_id, $_wp_current_template_content, has_action( 'wp_head', '_block_template_viewport_meta_tag' ), has_action( 'wp_head', '_block_template_render_title_tag' ) ] );",
                php_list(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>())
            );
            let Some(php_out) = php(&db_for(theme), &code) else { return };
            let list: Vec<String> = list.iter().map(|s| s.to_string()).collect();
            let r = rf_theme::locate_block_template(&ctx, template, ty, &list);
            let cur = rf_theme::template_loader::current_template(&ctx);
            let prio = |tag: &str, id: &str| rf_core::hooks::has_filter_id(&ctx, tag, id).map(|p| json!(p)).unwrap_or(Value::Bool(false));
            let ours_v = json!([
                match r {
                    rf_theme::template_loader::LocatedTemplate::Canvas => "template-canvas.php".to_string(),
                    rf_theme::template_loader::LocatedTemplate::Php(p) => rf_theme::util::basename(&p),
                    rf_theme::template_loader::LocatedTemplate::FindTemplateJson(_) => "json".to_string(),
                },
                cur.id,
                cur.content,
                prio("wp_head", "_block_template_viewport_meta_tag"),
                prio("wp_head", "_block_template_render_title_tag"),
            ]);
            assert_same(&format!("locate_block_template {theme} {ty}"), &ours(&ours_v), &reserialize(&php_out));
        }
    }
}

#[test]
fn bundled_theme_functions_match_php() {
    for theme in ["twentytwentyfive", "twentytwentyfour"] {
        let Some(app) = app_for(theme) else { return };
        let ctx = request(&app);
        let code = format!(
            "$o = [];
            foreach ( [ 'core/list', 'core/details', 'core/post-terms', 'core/navigation-link', 'core/heading' ] as $b ) {{ $o['styles'][ $b ] = WP_Block_Styles_Registry::get_instance()->get_registered_styles_for_block( $b ); }}
            if ( function_exists( 'twentytwentyfive_enqueue_styles' ) ) {{ twentytwentyfive_enqueue_styles(); }}
            $s = wp_styles()->registered['{theme}-style'] ?? null;
            $o['style'] = $s ? [ $s->src, $s->ver, $s->extra, wp_style_is( '{theme}-style' ) ] : null;
            $src = get_block_bindings_source( '{theme}/format' );
            $o['binding'] = $src ? [ $src->name, $src->label, $src->uses_context ] : null;
            echo json_encode( $o );"
        );
        let Some(php_out) = php(&db_for(theme), &code) else { return };
        if theme == "twentytwentyfive" {
            rf_theme::functions::twentytwentyfive_enqueue_styles(&ctx);
        }
        let reg = rf_themejson::blocks::block_styles_registry(&ctx);
        let mut styles = Map::new();
        for b in ["core/list", "core/details", "core/post-terms", "core/navigation-link", "core/heading"] {
            styles.insert(b.into(), Value::Object(reg.borrow().get_registered_styles_for_block(b).into_iter().collect()));
        }
        let style = rf_assets::styles::with_styles(&ctx, None, |s| {
            s.registered(&format!("{theme}-style")).map(|d| json!([d.src, d.ver, d.extra, true]))
        });
        let binding = rf_blocks::bindings::get_all_registered_block_bindings_sources(&ctx)
            .into_iter()
            .find(|s| s.name == format!("{theme}/format"))
            .map(|s| json!([s.name, s.label, s.uses_context]));
        let ours_v = json!({"styles": styles, "style": style, "binding": binding});
        assert_same(&format!("bundled functions ({theme})"), &ours(&php_arrays(&ours_v)), &reserialize(&php_out));
    }
}

#[test]
fn block_templates_export_matches_php() {
    let Some(app) = app_for("twentytwentyfour") else { return };
    let ctx = request(&app);
    let list_zip = "$z = new ZipArchive(); $z->open( $f ); $o = []; for ( $i = 0; $i < $z->numFiles; $i++ ) { $n = $z->getNameIndex( $i ); $o[ $n ] = md5( (string) $z->getFromIndex( $i ) ); } $z->close(); ksort( $o ); echo json_encode( $o );";
    let Some(php_out) = php(&db_for("twentytwentyfour"), &format!("$f = wp_generate_block_templates_export_file(); {list_zip} unlink( $f );")) else { return };
    let file = rf_theme::export::wp_generate_block_templates_export_file(&ctx).unwrap();
    // PHP reads RustFolio's archive.
    let Some(ours_out) = php(&db_for("twentytwentyfour"), &format!("$f = '{file}'; {list_zip}")) else { return };
    std::fs::remove_file(&file).unwrap();
    let expected: Map<String, Value> = serde_json::from_str(&php_out).unwrap();
    assert!(expected.contains_key("theme.json") && expected.contains_key("templates/home.html"));
    assert_same("export archive", &ours_out, &php_out);
}

#[test]
fn request_time_pattern_registration_order_matches_php() {
    let Some(app) = app_for("twentytwentythree") else { return };
    let ctx = request(&app);
    let Some(php_out) = php(
        &db_for("twentytwentythree"),
        "register_block_pattern( 'core/query-small-posts', array( 'title' => 'Replaced', 'content' => '<p>r</p>', 'name' => 'ignored' ) );
         unregister_block_pattern( 'core/query-grid-posts' ); register_block_pattern( 'core/query-grid-posts', array( 'title' => 'Again', 'content' => '<p>a</p>' ) );
         register_block_pattern( 'rf/new', array( 'content' => '<p>n</p>', 'title' => 'New' ) );
         register_block_pattern_category( 'buttons', array( 'label' => 'Buttons!' ) ); register_block_pattern_category( 'rf-cat', array( 'label' => 'RF' ) );
         unregister_block_pattern_category( 'text' ); register_block_pattern_category( 'text', array( 'label' => 'Text again' ) );
         $p = array_map( fn( $x ) => [ $x['name'], $x['title'], array_keys( $x ) ], WP_Block_Patterns_Registry::get_instance()->get_all_registered() );
         echo json_encode( [ $p, WP_Block_Pattern_Categories_Registry::get_instance()->get_all_registered() ] );",
    ) else {
        return;
    };
    use rf_theme::patterns::*;
    let m = |v: Value| v.as_object().unwrap().clone();
    register_block_pattern(&ctx, "core/query-small-posts", m(json!({"title": "Replaced", "content": "<p>r</p>", "name": "ignored"})));
    unregister_block_pattern(&ctx, "core/query-grid-posts");
    register_block_pattern(&ctx, "core/query-grid-posts", m(json!({"title": "Again", "content": "<p>a</p>"})));
    register_block_pattern(&ctx, "rf/new", m(json!({"content": "<p>n</p>", "title": "New"})));
    register_block_pattern_category(&ctx, "buttons", m(json!({"label": "Buttons!"})));
    register_block_pattern_category(&ctx, "rf-cat", m(json!({"label": "RF"})));
    unregister_block_pattern_category(&ctx, "text");
    register_block_pattern_category(&ctx, "text", m(json!({"label": "Text again"})));
    let p: Vec<Value> = get_all_registered_block_patterns(&ctx)
        .into_iter()
        .map(|x| json!([x["name"], x["title"], x.keys().cloned().collect::<Vec<_>>()]))
        .collect();
    let c: Vec<Value> = get_all_registered_block_pattern_categories(&ctx).into_iter().map(Value::Object).collect();
    assert_same("request-time patterns", &ours(&json!([p, c])), &reserialize(&php_out));
}

#[test]
fn header_video_and_markup_match_php() {
    if !devdb_available() {
        return;
    }
    let db = "rf_test_theme_video";
    let app = build_app(db, "twentytwentythree", None);
    let setup_php = "add_theme_support( 'custom-header', array( 'width' => 1200, 'height' => 400, 'video' => true, 'flex-height' => true ) );";
    let cases: [(&str, &str); 4] = [
        ("https://www.youtube.com/watch?v=abc", "http://127.0.0.1:8081/wp-content/uploads/h.jpg"),
        ("http://example.org/v/clip.MP4", ""),
        ("http://example.org/v/clip.mp4?x=1", "remove-header"),
        ("http://example.org/poster.jpg", "http://example.org/h dir/<x>.png"),
    ];
    for (video, image) in cases {
        let ctx = request(&app);
        rf_theme::set_theme_mod(&ctx, "external_header_video", json!(video)).unwrap();
        rf_theme::set_theme_mod(&ctx, "header_image", json!(image)).unwrap();
        let code = format!(
            "{setup_php} _custom_header_background_just_in_time(); echo json_encode( [ get_header_video_url(), has_header_video(), is_header_video_active(), has_custom_header(), get_header_video_settings(), get_custom_header_markup(), get_header_image_tag( array( 'class' => 'hdr', 'alt' => 'A \"b\"' ) ) ] );"
        );
        let Some(php_out) = php(db, &code) else { return };
        rf_theme::supports::add_theme_support(&ctx, "custom-header", vec![json!({"width": 1200, "height": 400, "video": true, "flex-height": true})]);
        rf_theme::supports::_custom_header_background_just_in_time(&ctx);
        use rf_theme::mods::*;
        let mut attr = Map::new();
        attr.insert("class".into(), json!("hdr"));
        attr.insert("alt".into(), json!("A \"b\""));
        let ours_v = json!([
            get_header_video_url(&ctx).map(Value::String).unwrap_or(Value::Bool(false)),
            has_header_video(&ctx),
            is_header_video_active(&ctx),
            has_custom_header(&ctx),
            get_header_video_settings(&ctx),
            get_custom_header_markup(&ctx),
            get_header_image_tag(&ctx, &attr),
        ]);
        assert_same(&format!("header video {video}"), &ours(&ours_v), &reserialize(&php_out));
    }
}

#[test]
fn custom_css_post_matches_php() {
    if !devdb_available() {
        return;
    }
    let php_db = "rf_test_theme_css_php";
    let _php_app = build_app(php_db, "twentytwentyfive", None);
    let report = "$p = wp_get_custom_css_post(); ob_start(); wp_custom_css_cb(); $cb = ob_get_clean(); $rev = wp_get_latest_revision_id_and_total_count( $p->ID ); echo json_encode( [ $p->post_title, $p->post_name, $p->post_type, $p->post_status, $p->post_content, $p->post_content_filtered, get_theme_mod( 'custom_css_post_id' ) === $p->ID, $rev['count'], wp_get_custom_css(), $cb ] );";
    let Some(php_out) = php(
        php_db,
        &format!("wp_update_custom_css_post( 'body{{color:red}} a>b{{}}' ); wp_update_custom_css_post( 'p:before{{content:\"</style>\"}}', array( 'preprocessed' => '$x: 1;' ) ); {report}"),
    ) else {
        return;
    };
    let app = build_app("rf_test_theme_css", "twentytwentyfive", None);
    let ctx = request(&app);
    use rf_theme::mods::*;
    wp_update_custom_css_post(&ctx, "body{color:red} a>b{}", &json!({})).unwrap().unwrap();
    let p = wp_update_custom_css_post(&ctx, "p:before{content:\"</style>\"}", &json!({"preprocessed": "$x: 1;"})).unwrap().unwrap();
    let cb = ctx.capture(|| wp_custom_css_cb(&ctx));
    let rev = rf_models::revisions::wp_get_latest_revision_id_and_total_count(&ctx, p.id).unwrap().unwrap();
    let ours_v = json!([
        p.post_title,
        p.post_name,
        p.post_type,
        p.post_status,
        p.post_content,
        p.post_content_filtered,
        rf_core::php::value_intval(&rf_theme::get_theme_mod(&ctx, "custom_css_post_id", Value::Bool(false))) == p.id as i64,
        rev.1,
        wp_get_custom_css(&ctx, ""),
        cb,
    ]);
    assert_same("custom css post", &ours(&ours_v), &reserialize(&php_out));
}

/// PHP closures are encoded as `{}` by json_encode; ours are marked "callable".
fn closures_to_marker(v: &mut Value) {
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if k == "prepare_callback" && x.as_object().is_some_and(|m| m.is_empty()) {
                    *x = json!("callable");
                } else {
                    closures_to_marker(x);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(closures_to_marker),
        _ => {}
    }
}

#[test]
fn registered_theme_features_match_php() {
    let Some(app) = app_for("twentytwentyfour") else { return };
    let ctx = request(&app);
    let Some(php_out) = php(&db_for("twentytwentyfour"), "echo json_encode( get_registered_theme_features() );") else { return };
    let mut php_v: Value = serde_json::from_str(&php_out).unwrap();
    closures_to_marker(&mut php_v);
    let ours_v = Value::Object(rf_theme::supports::get_registered_theme_features(&ctx).into_iter().collect());
    assert_same("registered theme features", &ours(&php_arrays(&ours_v)), &norm(&serde_json::to_string(&php_v).unwrap()));
    // A second request gets the per-App cached registrations: the same features.
    let ctx2 = request(&app);
    let again = Value::Object(rf_theme::supports::get_registered_theme_features(&ctx2).into_iter().collect());
    assert_eq!(again, ours_v);
    assert!(rf_theme::supports::get_registered_theme_feature_prepare_callback(&ctx2, "custom-logo").is_some() || rf_theme::supports::get_registered_theme_feature_prepare_callback(&ctx, "custom-logo").is_none());
}

#[test]
fn theme_preview_filters_match_php() {
    let Some(app) = app_for("twentytwentyfive") else { return };
    for user in [1u64, 0] {
        let ctx = Ctx::new(app.clone(), rf_core::http::Request::get("/wp-admin/site-editor.php?wp_theme_preview=twentytwentythree"));
        ctx.set_current_user_id(user);
        rf_core::hooks::do_action(&ctx, "plugins_loaded", &[]);
        rf_theme::wp_settings_theme_setup(&ctx);
        let code = "$_GET['wp_theme_preview'] = 'twentytwentythree'; wp_initialize_theme_preview_hooks(); echo json_encode( [ get_stylesheet(), get_template(), wp_get_theme()->get( 'Name' ), get_stylesheet_directory() ] );";
        let out = Command::new(WP_PHP).arg(code).env("RF_WP_DB", db_for("twentytwentyfive")).env("WP_USER", user.to_string()).output().unwrap();
        let php_out = String::from_utf8_lossy(&out.stdout).into_owned();
        let ours_v = json!([
            rf_theme::get_stylesheet(&ctx),
            rf_theme::get_template(&ctx),
            rf_theme::wp_get_theme(&ctx, "", "").get(&ctx, "Name"),
            rf_theme::get_stylesheet_directory(&ctx)
        ]);
        assert_same(&format!("theme preview (user {user})"), &ours(&ours_v), &reserialize(&php_out));
    }
}

#[test]
fn plugin_registered_templates_match_php() {
    let Some(app) = app_for("twentytwentyfive") else { return };
    let ctx = request(&app);
    let Some(php_out) = php(
        &db_for("twentytwentyfive"),
        "$a = register_block_template( 'rf-plugin//rf-plugin-tpl', array( 'title' => 'Plugin tpl', 'description' => 'From a plugin', 'content' => '<!-- wp:template-part {\"slug\":\"header\"} /--><p>p</p>', 'post_types' => array( 'post' ) ) );
         $b = register_block_template( 'rf-plugin//single', array( 'title' => 'Plugin single', 'content' => 'x' ) );
         $e1 = register_block_template( 'Bad//Name', array() ); $e2 = register_block_template( 'noprefix', array() ); $e3 = register_block_template( 'rf-plugin//single', array() );
         $u = unregister_block_template( 'rf-plugin//nope' );
         echo json_encode( [ (array) $a, (array) $b, $e1->get_error_codes(), $e2->get_error_codes(), $e3->get_error_messages(), $u->get_error_codes(),
            array_values( array_map( fn( $t ) => [ $t->id, $t->source, $t->plugin ], get_block_templates() ) ),
            array_values( array_map( fn( $t ) => $t->id, get_block_templates( [ 'post_type' => 'post' ] ) ) ),
            (array) get_block_template( 'rf-plugin//rf-plugin-tpl' ), (array) get_block_file_template( 'rf-plugin//rf-plugin-tpl' ),
            (array) get_block_template( 'twentytwentyfive//rf-plugin-tpl' ), (array) get_block_template( 'twentytwentyfive//single' ) ] );",
    ) else {
        return;
    };
    use rf_theme::block_templates::*;
    let args = |t: &str, c: &str, d: Option<&str>, pt: Option<Vec<String>>| BlockTemplateArgs {
        title: Some(t.into()),
        description: d.map(String::from),
        content: Some(c.into()),
        post_types: pt,
    };
    let a = register_block_template(&ctx, "rf-plugin//rf-plugin-tpl", args("Plugin tpl", "<!-- wp:template-part {\"slug\":\"header\"} /--><p>p</p>", Some("From a plugin"), Some(vec!["post".into()]))).unwrap();
    let b = register_block_template(&ctx, "rf-plugin//single", args("Plugin single", "x", None, None)).unwrap();
    let e1 = register_block_template(&ctx, "Bad//Name", BlockTemplateArgs::default()).unwrap_err();
    let e2 = register_block_template(&ctx, "noprefix", BlockTemplateArgs::default()).unwrap_err();
    let e3 = register_block_template(&ctx, "rf-plugin//single", BlockTemplateArgs::default()).unwrap_err();
    let u = unregister_block_template(&ctx, "rf-plugin//nope").unwrap_err();
    let one = |t: Option<WpBlockTemplate>| t.map(|t| t.to_value()).unwrap_or(Value::Null);
    let ours_v = json!([
        a.to_value(),
        b.to_value(),
        e1.get_error_codes(),
        e2.get_error_codes(),
        e3.get_error_messages(),
        u.get_error_codes(),
        get_block_templates(&ctx, &TemplateQuery::default(), "wp_template").iter().map(|t| json!([t.id, t.source, t.plugin])).collect::<Vec<_>>(),
        get_block_templates(&ctx, &TemplateQuery { post_type: Some("post".into()), ..Default::default() }, "wp_template").iter().map(|t| json!(t.id)).collect::<Vec<_>>(),
        one(get_block_template(&ctx, "rf-plugin//rf-plugin-tpl", "wp_template")),
        one(get_block_file_template(&ctx, "rf-plugin//rf-plugin-tpl", "wp_template")),
        one(get_block_template(&ctx, "twentytwentyfive//rf-plugin-tpl", "wp_template")),
        one(get_block_template(&ctx, "twentytwentyfive//single", "wp_template")),
    ]);
    assert_same("plugin templates", &ours(&php_arrays(&ours_v)), &reserialize(&php_out));
}

#[test]
fn block_hooks_on_templates_match_php() {
    let Some(app) = app_for("twentytwentyfive") else { return };
    let ctx = request(&app);
    let Some(php_out) = php(
        &db_for("twentytwentyfive"),
        "add_filter( 'hooked_block_types', function ( $hooked, $pos, $anchor, $context ) {
            if ( 'core/site-title' === $anchor && 'after' === $pos ) { $hooked[] = 'core/loginout'; }
            if ( 'core/template-part' === $anchor && 'last_child' === $pos && $context instanceof WP_Block_Template && 'header' === $context->area ) { $hooked[] = 'core/search'; }
            if ( 'core/post-content' === $anchor && 'before' === $pos ) { $hooked[] = 'core/post-date'; }
            return $hooked; }, 10, 4 );
         echo json_encode( [ get_block_template( 'twentytwentyfive//header', 'wp_template_part' )->content, get_block_template( 'twentytwentyfive//single' )->content, get_block_template( 'twentytwentyfive//page' )->content ] );",
    ) else {
        return;
    };
    rf_core::hooks::add_filter(&ctx, "hooked_block_types", "rf_test", 10, |_ctx, hooked, args| {
        let mut list: Vec<Value> = hooked.as_array().cloned().unwrap_or_default();
        let pos = args.first().and_then(Value::as_str).unwrap_or("");
        let anchor = args.get(1).and_then(Value::as_str).unwrap_or("");
        let area = args.get(2).and_then(|c| c.get("area")).and_then(Value::as_str).unwrap_or("");
        let is_template = args.get(2).is_some_and(|c| c.get("slug").is_some() && c.get("area").is_some());
        if anchor == "core/site-title" && pos == "after" {
            list.push(json!("core/loginout"));
        }
        if anchor == "core/template-part" && pos == "last_child" && is_template && area == "header" {
            list.push(json!("core/search"));
        }
        if anchor == "core/post-content" && pos == "before" {
            list.push(json!("core/post-date"));
        }
        Value::Array(list)
    });
    use rf_theme::block_templates::get_block_template;
    let c = |id: &str, ty: &str| get_block_template(&ctx, id, ty).map(|t| t.content).unwrap_or_default();
    let ours_v = json!([c("twentytwentyfive//header", "wp_template_part"), c("twentytwentyfive//single", "wp_template"), c("twentytwentyfive//page", "wp_template")]);
    assert_same("block hooks on templates", &ours(&ours_v), &reserialize(&php_out));
}

#[test]
fn insecure_home_url_replacement_matches_php() {
    if !devdb_available() {
        return;
    }
    let db = "rf_test_theme_https";
    let prepare = "update_option( 'home', 'https://127.0.0.1:8081' ); update_option( 'siteurl', 'https://127.0.0.1:8081' ); update_option( 'https_migration_required', '1' );";
    let app = build_app(db, "twentytwentyfive", Some(prepare));
    let ctx = request(&app);
    let css = "a{background:url(http://127.0.0.1:8081/x.png)} b{x:'http:\\/\\/127.0.0.1:8081\\/y'} c{u:url(http://other.example/z)}";
    rf_theme::mods::wp_update_custom_css_post(&ctx, css, &json!({})).unwrap().unwrap();
    let Some(php_out) = php(db, "echo json_encode( [ wp_should_replace_insecure_home_url(), wp_get_custom_css() ] );") else { return };
    let ours_v = json!([rf_theme::mods::wp_should_replace_insecure_home_url(&ctx), rf_theme::mods::wp_get_custom_css(&ctx, "")]);
    assert_same("insecure home url", &ours(&ours_v), &reserialize(&php_out));
    assert!(php_out.contains("https:"));
}

#[test]
fn deprecated_skip_link_matches_php() {
    let Some(app) = app_for("twentytwentyfive") else { return };
    let ctx = request(&app);
    rf_theme::template_loader::set_current_template(&ctx, Some("twentytwentyfive//index".into()), Some("x".into()));
    let ours_s = ctx.capture(|| rf_theme::template_loader::the_block_template_skip_link(&ctx));
    let Some(php_out) = php(
        &db_for("twentytwentyfive"),
        "global $_wp_current_template_content; $_wp_current_template_content = 'x'; ob_start(); the_block_template_skip_link(); echo json_encode( ob_get_clean() );",
    ) else {
        return;
    };
    assert_same("the_block_template_skip_link", &ours(&json!(ours_s)), &reserialize(&php_out));
}
