//! Live comparisons with the PHP reference (WordPress 7.1.5 via `wp-php`): real block markup
//! rendered with `do_blocks()`, then the HTML, the `block-supports` stylesheet
//! (`wp_style_engine_get_stylesheet_from_context( 'block-supports' )`), the `wp_head` output
//! (block-level preset styles), the duotone footer SVGs and the inline styles of
//! `block-style-variation-styles` / `wp-block-custom-css` must be byte-identical.
//!
//! Both sides render with block support filters only: on the PHP side every block render
//! callback is nulled and every other `render_block*` / `pre_render_block` callback removed
//! (the block library is a separate crate). Each bundled theme runs against its own copy of
//! `wp_ref` (`rf_test_supports_<theme>`, options `stylesheet`/`template` switched), shared by
//! the Rust app and `RF_WP_DB=<db> wp-php`. Skipped when `wp-php` or MySQL are unavailable.

use rf_core::hooks::{do_action, remove_all_filters};
use rf_core::{App, Ctx, Value, json};
use rf_themejson::theme_env::{ThemeEnv, set_theme_env};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

/// The PHP callbacks this crate ports (everything else is removed on the PHP side).
const KEEP: &[&str] = &[
    "wp_render_typography_support",
    "wp_strip_inline_note_markers",
    "_wp_add_block_level_presets_class",
    "_wp_add_block_level_preset_styles",
    "wp_render_elements_class_name",
    "wp_render_elements_support_styles",
    "wp_add_parent_layout_to_parsed_block",
    "wp_render_layout_support_flag",
    "wp_restore_group_inner_container",
    "wp_restore_image_outer_container",
    "wp_render_position_support",
    "wp_render_dimensions_support",
    "WP_Duotone::render_duotone_support",
    "WP_Duotone::restore_image_outer_container",
    "wp_render_background_support",
    "wp_render_block_style_variation_support_styles",
    "wp_render_block_style_variation_class_name",
    "wp_render_block_visibility_support",
    "wp_render_custom_css_class_name",
    "wp_render_custom_css_support_styles",
    "wp_render_block_states_support",
];

const PHP_RUN: &str = r#"
$in = json_decode(file_get_contents(getenv('RF_IN_FILE')), true);
foreach (WP_Block_Type_Registry::get_instance()->get_all_registered() as $bt) { $bt->render_callback = null; }
foreach (array_keys($GLOBALS['wp_filter']) as $tag) {
    if ((0 !== strpos($tag, 'render_block') && 'pre_render_block' !== $tag) || 'render_block_context' === $tag) continue;
    foreach ($GLOBALS['wp_filter'][$tag]->callbacks as $prio => $cbs) {
        foreach ($cbs as $cb) {
            $f = $cb['function'];
            $name = is_string($f) ? $f : (is_array($f) ? (is_string($f[0]) ? $f[0] : get_class($f[0])) . '::' . $f[1] : 'closure');
            if (!in_array($name, $in['keep'], true)) remove_filter($tag, $f, $prio);
        }
    }
}
remove_all_actions('wp_head');
$out = array();
foreach ($in['cases'] as $markup) {
    $html = do_blocks($markup);
    $out[] = array('html' => $html, 'css' => wp_style_engine_get_stylesheet_from_context('block-supports'));
}
WP_Duotone::output_block_styles();
$css = wp_style_engine_get_stylesheet_from_context('block-supports');
wp_register_style('global-styles', false);
WP_Duotone::output_global_styles();
ob_start(); do_action('wp_head'); $head = ob_get_clean();
ob_start(); WP_Duotone::output_footer_assets(); $footer = ob_get_clean();
$after = function ($h) { $d = wp_styles()->get_data($h, 'after'); return is_array($d) ? array_values($d) : array(); };
$rp = new ReflectionProperty('WP_Duotone', 'used_global_styles_presets');
echo wp_json_encode(array(
    'cases' => $out,
    'css' => $css,
    'head' => $head,
    'footer' => $footer,
    'variations' => $after('block-style-variation-styles'),
    'custom_css' => $after('wp-block-custom-css'),
    'global_styles' => $after('global-styles'),
    'duotone_presets' => array_keys($rp->getValue()),
));
"#;

/// Writes the PHP input to a temporary file (inputs can exceed the environment size limit).
fn input_file(input: &Value) -> std::path::PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "rf-supports-php-in-{}-{n}.json",
        std::process::id()
    ));
    std::fs::write(&path, serde_json::to_string(input).unwrap()).expect("write PHP input");
    path
}

fn php(db: &str, input: &Value) -> Option<Value> {
    php_json(db, PHP_RUN, input)
}

fn db_available() -> bool {
    std::net::TcpStream::connect_timeout(
        &"127.0.0.1:3307".parse().unwrap(),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

fn short(theme: &str) -> &'static str {
    match theme {
        "twentytwentyfive" => "tt5",
        "twentytwentyfour" => "tt4",
        "twentytwentythree" => "tt3",
        _ => "classic",
    }
}

/// Builds the app for a theme: rf-themejson, rf-assets, rf-blocks + this crate, the slots
/// `rustfolio::glue` fills (block hook points, theme facts for rf-assets, block types/styles
/// for theme.json).
fn app(theme: &str) -> Option<(Arc<App>, String)> {
    app_in(theme, &format!("rf_test_supports_{}", short(theme)), |_| {})
}

/// [`app`] on its own database `db`; `setup` runs once against it after the theme switch
/// (before any request), e.g. to store user global styles.
fn app_in(theme: &str, db: &str, setup: impl FnOnce(&str)) -> Option<(Arc<App>, String)> {
    type Apps = Mutex<HashMap<String, (Arc<App>, String)>>;
    static APPS: OnceLock<Apps> = OnceLock::new();
    if !db_available() {
        eprintln!("skipping: MySQL on 127.0.0.1:3307 not reachable");
        return None;
    }
    let mut apps = APPS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(a) = apps.get(db) {
        return Some(a.clone());
    }
    let db = db.to_string();
    let mut b = rf_core::testing::test_builder(&db);
    rf_formatting::register(&mut b);
    rf_themejson::register(&mut b);
    rf_assets::register(&mut b);
    rf_blocks::register(&mut b);
    rf_supports::register(&mut b);
    {
        let hp = b.registry::<rf_blocks::BlockHookPoints>();
        hp.kses_post = Some(Arc::new(|ctx: &Ctx, s: &str| {
            rf_formatting::kses::wp_kses_post(ctx, s)
        }));
        hp.safecss_filter_attr = Some(Arc::new(|ctx: &Ctx, s: &str| {
            rf_formatting::kses::safecss_filter_attr(ctx, s)
        }));
        hp.esc_url = Some(Arc::new(|ctx: &Ctx, s: &str| {
            rf_formatting::escape::esc_url(ctx, s)
        }));
    }
    {
        let p = rf_assets::env::providers_mut(&mut b);
        let block_theme = theme != CLASSIC_THEME;
        p.is_block_theme = Some(Arc::new(move |_| block_theme));
        p.theme_has_theme_json = Some(Arc::new(move |_| block_theme));
    }
    rf_blocks::init(&mut b);
    // glue::finalize: theme.json reads block types/styles from rf-themejson's registries.
    let infos: Vec<rf_themejson::blocks::BlockTypeInfo> = b
        .registry::<rf_blocks::BlockTypeRegistry>()
        .get_all_registered()
        .values()
        .map(|bt| rf_themejson::blocks::BlockTypeInfo {
            name: bt.name.clone(),
            supports: bt
                .supports
                .clone()
                .map(Value::Object)
                .unwrap_or(Value::Array(vec![])),
            selectors: if bt.selectors.is_empty() {
                Value::Array(vec![])
            } else {
                Value::Object(bt.selectors.clone())
            },
            styles: Value::Array(bt.styles.clone()),
        })
        .collect();
    rf_themejson::blocks::register_block_types(
        &mut b,
        rf_themejson::blocks::BlockTypes::new(infos),
    );
    let styles: Vec<(String, Value)> = b
        .registry::<rf_blocks::BlockStylesRegistry>()
        .get_all_registered()
        .iter()
        .flat_map(|(block, m)| {
            m.values()
                .map(move |props| (block.clone(), Value::Object(props.clone())))
        })
        .collect();
    for (block, props) in styles {
        rf_themejson::blocks::register_block_style_at_boot(&mut b, &block, props);
    }
    let app = b.build();
    {
        let ctx = Ctx::cli(app.clone());
        for opt in ["stylesheet", "template"] {
            rf_core::options::update_option(&ctx, opt, json!(theme), None).expect("switch theme");
        }
    }
    setup(&db);
    apps.insert(db.clone(), (app.clone(), db.clone()));
    Some((app, db))
}

/// A request context with the theme active and its functions.php block styles registered.
fn ctx(app: &Arc<App>, theme: &str) -> Ctx {
    let ctx = Ctx::cli(app.clone());
    let env = ThemeEnv::from_dirs(&ctx, &ctx.cfg().themes_dir(), theme, theme);
    set_theme_env(&ctx, env);
    let styles: &[(&str, &str, &str)] = match theme {
        "twentytwentyfive" => &[("core/list", "checkmark-list", "Checkmark")],
        "twentytwentyfour" => &[
            ("core/details", "arrow-icon-details", "Arrow icon"),
            ("core/post-terms", "pill", "Pill"),
            ("core/list", "checkmark-list", "Checkmark"),
            ("core/navigation-link", "arrow-link", "With arrow"),
            ("core/heading", "asterisk", "With asterisk"),
        ],
        _ => &[],
    };
    for (block, name, label) in styles {
        rf_themejson::blocks::register_block_style(
            &ctx,
            block,
            rf_themejson::blocks::style_props(name, label),
        );
    }
    ctx
}

fn rust(app: &Arc<App>, theme: &str, cases: &[&str]) -> Value {
    let ctx = ctx(app, theme);
    remove_all_filters(&ctx, "wp_head", None);
    let mut out = Vec::new();
    for markup in cases {
        let html = rf_blocks::do_blocks(&ctx, markup);
        out.push(
            json!({"html": html, "css": rf_supports::util::block_supports_stylesheet(&ctx, None)}),
        );
    }
    rf_supports::duotone::output_block_styles(&ctx);
    let css = rf_supports::util::block_supports_stylesheet(&ctx, None);
    rf_assets::styles::wp_register_style(&ctx, "global-styles", "", &[], Value::Bool(false), "all");
    rf_supports::duotone::output_global_styles(&ctx);
    rf_assets::output::take_output(&ctx);
    do_action(&ctx, "wp_head", &[]);
    let head = rf_assets::output::take_output(&ctx);
    rf_supports::duotone::output_footer_assets(&ctx);
    let footer = rf_assets::output::take_output(&ctx);
    let after = |h: &str| -> Value {
        let styles = rf_assets::styles::wp_styles(&ctx);
        let s = styles.borrow();
        match s.get_data(h, "after") {
            Some(Value::Array(a)) => Value::Array(a.clone()),
            Some(Value::Object(m)) => Value::Array(m.values().cloned().collect()),
            _ => json!([]),
        }
    };
    let presets: Vec<String> = ctx
        .st::<rf_supports::duotone::DuotoneState>()
        .borrow()
        .used_global_styles_presets
        .keys()
        .cloned()
        .collect();
    json!({
        "cases": out,
        "css": css,
        "head": head,
        "footer": footer,
        "variations": after("block-style-variation-styles"),
        "custom_css": after("wp-block-custom-css"),
        "global_styles": after("global-styles"),
        "duotone_presets": presets,
    })
}

fn first_diff(a: &str, b: &str) -> String {
    let pos = a
        .bytes()
        .zip(b.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let start = pos.saturating_sub(200);
    let cut = |s: &str| {
        String::from_utf8_lossy(&s.as_bytes()[start.min(s.len())..(pos + 200).min(s.len())])
            .into_owned()
    };
    format!(
        "first difference at byte {pos} (len {} vs {})\n  rust: {}\n  php:  {}",
        a.len(),
        b.len(),
        cut(a),
        cut(b)
    )
}

fn compare(theme: &str, cases: &[&str]) {
    let Some((app, db)) = app(theme) else { return };
    compare_in(&app, &db, theme, cases);
}

fn compare_in(app: &Arc<App>, db: &str, theme: &str, cases: &[&str]) {
    let (app, db) = (app.clone(), db.to_string());
    let input = json!({"keep": KEEP, "cases": cases});
    let Some(expected) = php(&db, &input) else {
        return;
    };
    let actual = rust(&app, theme, cases);
    if std::env::var("RF_SUPPORTS_DUMP").is_ok() {
        eprintln!(
            "----- php [{theme}] -----\n{}\n----- rust -----\n{}",
            serde_json::to_string_pretty(&expected).unwrap(),
            serde_json::to_string_pretty(&actual).unwrap()
        );
    }
    let mut failures = Vec::new();
    for (i, markup) in cases.iter().enumerate() {
        for key in ["html", "css"] {
            let a = actual["cases"][i][key]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let e = expected["cases"][i][key]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if a != e {
                failures.push(format!(
                    "[{theme}] case {i} {key}: {markup}\n{}",
                    first_diff(&a, &e)
                ));
            }
        }
    }
    for key in [
        "css",
        "head",
        "footer",
        "variations",
        "custom_css",
        "global_styles",
        "duotone_presets",
    ] {
        if actual[key] != expected[key] {
            let a = serde_json::to_string(&actual[key]).unwrap();
            let e = serde_json::to_string(&expected[key]).unwrap();
            failures.push(format!("[{theme}] {key}:\n{}", first_diff(&a, &e)));
        }
    }
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

const THEMES: &[&str] = &["twentytwentyfive", "twentytwentyfour", "twentytwentythree"];

/// Layout: flow / constrained / flex / grid containers, block gap, child layout, columns.
const LAYOUT: &[&str] = &[
    r##"<!-- wp:group {"layout":{"type":"constrained"}} --><div class="wp-block-group"><!-- wp:paragraph --><p>A</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"spacing":{"blockGap":"var:preset|spacing|30","padding":{"top":"var:preset|spacing|50","right":"var:preset|spacing|40"}}},"layout":{"type":"constrained","contentSize":"600px","wideSize":"900px","justifyContent":"left"}} --><div class="wp-block-group" style="padding-top:var(--wp--preset--spacing--50);padding-right:var(--wp--preset--spacing--40)"><!-- wp:paragraph --><p>A</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"default"}} --><div class="wp-block-group"><p>x</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"spacing":{"blockGap":"2rem"}},"layout":{"type":"flex","flexWrap":"nowrap","justifyContent":"space-between","verticalAlignment":"center"}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"selfStretch":"fixed","flexSize":"200px"}}} --><p>A</p><!-- /wp:paragraph --><!-- wp:paragraph {"style":{"layout":{"selfStretch":"fill"}}} --><p>B</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"flex","orientation":"vertical","justifyContent":"center"}} --><div class="wp-block-group"><p>v</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"grid","columnCount":3,"minimumColumnWidth":"12rem"}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"columnSpan":2,"rowSpan":1}}} --><p>G</p><!-- /wp:paragraph --><!-- wp:paragraph {"style":{"layout":{"columnStart":2,"rowStart":3}}} --><p>H</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"grid","minimumColumnWidth":null,"columnCount":null}} --><div class="wp-block-group"><p>g</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:columns {"style":{"spacing":{"blockGap":{"top":"2em","left":"var:preset|spacing|40"}}}} --><div class="wp-block-columns"><!-- wp:column {"width":"33.33%"} --><div class="wp-block-column" style="flex-basis:33.33%"><p>c</p></div><!-- /wp:column --><!-- wp:column {"layout":{"type":"constrained"}} --><div class="wp-block-column"><p>d</p></div><!-- /wp:column --></div><!-- /wp:columns -->"##,
    r##"<!-- wp:buttons {"layout":{"type":"flex","justifyContent":"center"}} --><div class="wp-block-buttons"><!-- wp:button --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button --></div><!-- /wp:buttons -->"##,
    r##"<!-- wp:quote --><blockquote class="wp-block-quote"><!-- wp:paragraph --><p>q</p><!-- /wp:paragraph --></blockquote><!-- /wp:quote -->"##,
    r##"<!-- wp:list --><ul class="wp-block-list"><!-- wp:list-item --><li>i</li><!-- /wp:list-item --></ul><!-- /wp:list -->"##,
    r##"<!-- wp:group {"layout":{"inherit":true}} --><div class="wp-block-group"><!-- wp:image {"align":"wide"} --><figure class="wp-block-image alignwide"><img src="a.jpg"/></figure><!-- /wp:image --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"spacing":{"blockGap":{"top":"1px","left":"2px"}}},"layout":{"type":"flex","flexWrap":"wrap","justifyContent":"left","orientation":"horizontal"}} --><div class="wp-block-group"><p>w</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"spacing":{"padding":{"left":"20px","right":"30px"}}},"layout":{"type":"constrained","justifyContent":"right","contentSize":"40rem"}} --><div class="wp-block-group" style="padding-right:30px;padding-left:20px"><p>r</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"align":"full","layout":{"type":"constrained","wideSize":"80%"}} --><div class="wp-block-group alignfull"><!-- wp:group {"align":"wide","layout":{"type":"flex","verticalAlignment":"bottom","justifyContent":"stretch"}} --><div class="wp-block-group alignwide"><p>n</p></div><!-- /wp:group --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"grid","columnCount":4,"minimumColumnWidth":"5rem","isManualPlacement":true},"style":{"spacing":{"blockGap":"var:preset|spacing|40"}}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"columnStart":1,"columnSpan":2,"rowStart":1,"rowSpan":2}}} --><p>m</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:gallery {"columns":3,"linkTo":"none","style":{"spacing":{"blockGap":{"top":"5px","left":"10px"}}}} --><figure class="wp-block-gallery has-nested-images columns-3 is-cropped"></figure><!-- /wp:gallery -->"##,
    r##"<!-- wp:social-links {"layout":{"type":"flex","justifyContent":"right"}} --><ul class="wp-block-social-links"></ul><!-- /wp:social-links -->"##,
];

/// Typography, colors, elements, presets, border, shadow, dimensions, position, background.
const STYLES: &[&str] = &[
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"3rem","lineHeight":"1.2","letterSpacing":"2px","textTransform":"uppercase"}}} --><p style="font-size:3rem;letter-spacing:2px;line-height:1.2;text-transform:uppercase">Big</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:heading {"fitText":true,"style":{"typography":{"fontSize":"3rem"}}} --><h2 class="wp-block-heading has-fit-text" style="font-size:3rem">Fit</h2><!-- /wp:heading -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"clamp(1rem, 3vw, 2rem)","writingMode":"vertical-rl","textAlign":"center"}}} --><p class="has-text-align-center" style="font-size:clamp(1rem, 3vw, 2rem);writing-mode:vertical-rl">c</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"4em"}}} --><p style="font-size:4em">em</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"100px"}}} --><p style="font-size:100px">px</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"14px"}}} --><p style="font-size:14px">Small</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:heading {"fontSize":"large"} --><h2 class="wp-block-heading has-large-font-size">T</h2><!-- /wp:heading -->"##,
    r##"<!-- wp:paragraph {"style":{"elements":{"link":{"color":{"text":"var:preset|color|contrast"},":hover":{"color":{"text":"#00ff00"}}}}}} --><p class="has-link-color">Hi <a href="#">x</a></p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:group {"style":{"elements":{"heading":{"color":{"text":"#111111","background":"#eeeeee"}},"h2":{"typography":{"fontSize":"2rem"}},"button":{"color":{"text":"#ffffff","background":"#000000"}}}},"layout":{"type":"constrained"}} --><div class="wp-block-group"><h2>h</h2></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"backgroundColor":"base","textColor":"contrast","style":{"border":{"radius":"8px","width":"2px","color":"#ff0000","style":"dashed"}}} --><div class="wp-block-group has-border-color has-contrast-color has-base-background-color has-text-color has-background" style="border-color:#ff0000;border-style:dashed;border-width:2px;border-radius:8px"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"position":{"type":"sticky","top":"0px"}},"layout":{"type":"default"}} --><div class="wp-block-group"><p>s</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"dimensions":{"minHeight":"50vh"}}} --><div class="wp-block-group" style="min-height:50vh"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"dimensions":{"aspectRatio":"16/9"}}} --><div class="wp-block-group has-aspect-ratio" style="aspect-ratio:16/9"></div><!-- /wp:group -->"##,
    r##"<!-- wp:cover {"dimRatio":50,"style":{"dimensions":{"aspectRatio":"4/3"}}} --><div class="wp-block-cover has-aspect-ratio" style="aspect-ratio:4/3"><span class="wp-block-cover__background"></span><div class="wp-block-cover__inner-container"></div></div><!-- /wp:cover -->"##,
    r##"<!-- wp:group {"style":{"background":{"backgroundImage":{"url":"https://example.com/a.jpg","id":12,"source":"file","title":"a"},"backgroundSize":"cover","backgroundPosition":"50% 0"}}} --><div class="wp-block-group"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"background":{"backgroundImage":{"url":"https://example.com/b.jpg"},"backgroundRepeat":"no-repeat","backgroundAttachment":"fixed"}}} --><div class="wp-block-group" style="color:red"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"shadow":"var:preset|shadow|natural"}} --><div class="wp-block-group" style="box-shadow:var(--wp--preset--shadow--natural)"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"settings":{"color":{"palette":{"custom":[{"slug":"brand","color":"#123456","name":"Brand"}]}}}} --><div class="wp-block-group"><p class="has-brand-color">p</p></div><!-- /wp:group -->"##,
];

/// Duotone, block style variations, custom CSS, visibility, states.
const MISC: &[&str] = &[
    r##"<!-- wp:image {"style":{"color":{"duotone":["#000000","#ffffff"]}}} --><figure class="wp-block-image"><img src="https://example.com/a.jpg" alt=""/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:image {"style":{"color":{"duotone":"unset"}}} --><figure class="wp-block-image"><img src="https://example.com/a.jpg" alt=""/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:image {"style":{"color":{"duotone":"var:preset|duotone|duotone-1"}}} --><figure class="wp-block-image"><img src="https://example.com/a.jpg" alt=""/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:cover {"style":{"color":{"duotone":["rgb(255, 0, 0)","#00f"]}}} --><div class="wp-block-cover"><img class="wp-block-cover__image-background" src="https://example.com/a.jpg"/><div class="wp-block-cover__inner-container"></div></div><!-- /wp:cover -->"##,
    r##"<!-- wp:group {"className":"is-style-section-1","layout":{"type":"constrained"}} --><div class="wp-block-group is-style-section-1"><!-- wp:paragraph --><p>s</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:button {"className":"is-style-outline"} --><div class="wp-block-button is-style-outline"><a class="wp-block-button__link wp-element-button">o</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:quote {"className":"is-style-plain"} --><blockquote class="wp-block-quote is-style-plain"><p>q</p></blockquote><!-- /wp:quote -->"##,
    r##"<!-- wp:paragraph {"style":{"css":"color: red; & a { color: blue; }"}} --><p>CSS</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:group {"className":"foo","style":{"css":"padding: 1px;"}} --><div class="wp-block-group foo"></div><!-- /wp:group -->"##,
    r##"<!-- wp:paragraph {"style":{"css":"</style><b>"}} --><p>bad</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"metadata":{"blockVisibility":{"viewport":{"tablet":false,"mobile":false}}}} --><p>hidden <img src="x.jpg" fetchpriority="high"/></p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"metadata":{"blockVisibility":false}} --><p>gone</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"metadata":{"blockVisibility":{"viewport":{"desktop":false}}}} --><p>desk</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:button {"style":{":hover":{"color":{"background":"#000000","text":"#ffffff"},"border":{"color":"#ff0000"}},":focus":{"color":{"background":"var:preset|color|contrast"}}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:group {"style":{"@mobile":{"spacing":{"padding":{"top":"10px"}},"typography":{"textAlign":"center"},"elements":{"link":{"color":{"text":"#ff0000"},":hover":{"color":{"text":"#00ff00"}}}}},"@tablet":{"color":{"background":"#eeeeee"}}}} --><div class="wp-block-group"><a href="#">l</a></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"@mobile":{"layout":{"selfStretch":"fill"}}},"layout":{"type":"flex"}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"selfStretch":"fixed","flexSize":"10px"},"@mobile":{"layout":{"selfStretch":"fill"}}}} --><p>r</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
];

#[test]
fn layout_matches_php() {
    for theme in THEMES {
        compare(theme, LAYOUT);
    }
}

#[test]
fn styles_match_php() {
    for theme in THEMES {
        compare(theme, STYLES);
    }
}

#[test]
fn misc_supports_match_php() {
    for theme in THEMES {
        compare(theme, MISC);
    }
}

/// Runs a PHP snippet (with `$in`) against the theme's test database, returning its JSON
/// output.
fn php_json(db: &str, code: &str, input: &Value) -> Option<Value> {
    if !std::path::Path::new(WP_PHP).exists() {
        eprintln!("skipping: {WP_PHP} not available");
        return None;
    }
    let file = input_file(input);
    let out = Command::new(WP_PHP)
        .arg(format!(
            "$in = json_decode(file_get_contents(getenv('RF_IN_FILE')), true); {code}"
        ))
        .env("RF_IN_FILE", &file)
        .env("RF_WP_DB", db)
        .output();
    let _ = std::fs::remove_file(&file);
    let out = out.ok()?;
    if !out.status.success() {
        panic!("php failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    let s = String::from_utf8_lossy(&out.stdout);
    Some(serde_json::from_str(&s).unwrap_or_else(|e| panic!("bad php output ({e}): {s}")))
}

/// `apply` callbacks: `get_block_wrapper_attributes()` for a block being rendered
/// (`WP_Block_Supports::$block_to_render`) with every style attribute combination.
const WRAPPER_CASES: &[(&str, &str)] = &[
    (
        "core/group",
        r##"{"backgroundColor":"base","textColor":"contrast","style":{"elements":{"link":{"color":{"text":"#ff0000"}}}}}"##,
    ),
    (
        "core/group",
        r##"{"style":{"color":{"background":"#123456","text":"#abcdef","gradient":"linear-gradient(red,blue)"}}}"##,
    ),
    (
        "core/group",
        r##"{"gradient":"vivid-cyan-blue-to-vivid-purple","style":{"color":{"text":"var:preset|color|contrast"}}}"##,
    ),
    (
        "core/group",
        r##"{"style":{"spacing":{"padding":{"top":"var:preset|spacing|30","left":"10px"},"margin":{"top":"2em","bottom":"0"}}}}"##,
    ),
    (
        "core/group",
        r##"{"style":{"spacing":{"padding":"var:preset|spacing|40"}}}"##,
    ),
    (
        "core/group",
        r##"{"borderColor":"contrast","style":{"border":{"radius":{"topLeft":"4px","bottomRight":"1em"},"width":"3px","style":"solid"}}}"##,
    ),
    (
        "core/group",
        r##"{"style":{"border":{"top":{"color":"var:preset|color|base","width":"1px","style":"dotted"},"left":{"color":"#000000"}}}}"##,
    ),
    (
        "core/group",
        r##"{"style":{"dimensions":{"minHeight":"300px"},"shadow":"var:preset|shadow|natural"}}"##,
    ),
    (
        "core/group",
        r##"{"fontSize":"large","fontFamily":"manrope","style":{"typography":{"lineHeight":"1.5","fontStyle":"italic","fontWeight":"700","textDecoration":"underline","letterSpacing":"1px","textTransform":"lowercase","writingMode":"vertical-rl"}}}"##,
    ),
    (
        "core/group",
        r##"{"style":{"typography":{"fontSize":"2.5rem","textAlign":"center"}}}"##,
    ),
    (
        "core/group",
        r##"{"style":{"typography":{"fontSize":"var:preset|font-size|medium","fontFamily":"var:preset|font-family|fira-code"}}}"##,
    ),
    (
        "core/heading",
        r##"{"textAlign":"center","level":2,"style":{"typography":{"fontSize":"40px","textAlign":"right"},"color":{"text":"#000000"}}}"##,
    ),
    (
        "core/paragraph",
        r##"{"align":"wide","className":"foo bar","anchor":"x","style":{"typography":{"fontSize":"18px"}}}"##,
    ),
    (
        "core/site-title",
        r##"{"style":{"typography":{"fontSize":"clamp(1rem, 2vw, 3rem)"},"spacing":{"padding":{"top":"1px"}},"elements":{"link":{"color":{"text":"var:preset|color|base"}}}}}"##,
    ),
    (
        "core/button",
        r##"{"backgroundColor":"contrast","textColor":"base","style":{"border":{"radius":"0px"},"spacing":{"padding":{"top":"1rem"}},"shadow":"0 0 1px red"}}"##,
    ),
    (
        "core/navigation",
        r##"{"textColor":"contrast","overlayBackgroundColor":"base","style":{"typography":{"fontSize":"20px"},"spacing":{"blockGap":"1em"}}}"##,
    ),
    (
        "core/post-title",
        r##"{"style":{"dimensions":{"minHeight":"10vh"},"typography":{"lineHeight":"1"}},"fontSize":"x-large"}"##,
    ),
    (
        "core/post-featured-image",
        r##"{"aspectRatio":"16/9","style":{"border":{"radius":"12px"},"color":{"duotone":"unset"}}}"##,
    ),
    (
        "core/search",
        r##"{"style":{"border":{"width":"1px"},"color":{"background":"#fff"}}}"##,
    ),
];

const PHP_WRAPPER: &str = r#"
$out = array();
foreach ($in['cases'] as $c) {
    WP_Block_Supports::$block_to_render = array('blockName' => $c[0], 'attrs' => json_decode($c[1], true), 'innerBlocks' => array(), 'innerHTML' => '', 'innerContent' => array());
    $out[] = get_block_wrapper_attributes();
}
echo wp_json_encode($out);
"#;

#[test]
fn wrapper_attributes_match_php() {
    for theme in THEMES {
        let Some((app, db)) = app(theme) else { return };
        let input = json!({"cases": WRAPPER_CASES});
        let Some(expected) = php_json(&db, PHP_WRAPPER, &input) else {
            return;
        };
        let ctx = ctx(&app, theme);
        let mut failures = Vec::new();
        for (i, (name, attrs)) in WRAPPER_CASES.iter().enumerate() {
            let attrs: Value = serde_json::from_str(attrs).unwrap();
            let mut pb = rf_blocks::ParsedBlock::named(name);
            if let Value::Object(m) = attrs {
                *pb.attrs_mut() = m;
            }
            ctx.st::<rf_blocks::BlockSupportsState>()
                .borrow_mut()
                .block_to_render = Some(pb);
            let actual = rf_blocks::get_block_wrapper_attributes(&ctx, &rf_core::Map::new());
            let e = expected[i].as_str().unwrap_or_default();
            if actual != e {
                failures.push(format!(
                    "[{theme}] {name} {}:\n{}",
                    WRAPPER_CASES[i].1,
                    first_diff(&actual, e)
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "{} mismatches:\n{}",
            failures.len(),
            failures.join("\n\n")
        );
    }
}

/// `wp_strip_custom_css_from_blocks()` on slashed post content.
#[test]
fn strip_custom_css_matches_php() {
    let Some((_app, db)) = app("twentytwentyfive") else {
        return;
    };
    let cases = [
        r#"<!-- wp:paragraph {"style":{"css":"color:red","typography":{"fontSize":"2px"}}} --><p>x</p><!-- /wp:paragraph -->"#,
        r#"<!-- wp:group {"style":{"css":".a{b:\"c\"}"}} --><div><!-- wp:separator {"style":{"css":"x"}} /--></div><!-- /wp:group -->"#,
        r#"<!-- wp:paragraph --><p>none</p><!-- /wp:paragraph -->"#,
        "no blocks",
        r#"<!-- wp:image {"id":1,"style":{"css":"a\\b"},"className":"x"} --><figure></figure><!-- /wp:image -->"#,
    ];
    let slashed: Vec<String> = cases
        .iter()
        .map(|c| rf_formatting::phpfn::addslashes(c))
        .collect();
    let input = json!({"cases": slashed});
    let Some(expected) = php_json(
        &db,
        "echo wp_json_encode(array_map('wp_strip_custom_css_from_blocks', $in['cases']));",
        &input,
    ) else {
        return;
    };
    for (i, c) in slashed.iter().enumerate() {
        assert_eq!(
            rf_supports::custom_css::wp_strip_custom_css_from_blocks(c),
            expected[i].as_str().unwrap(),
            "case {i}"
        );
    }
}

/// `WP_Duotone::add_editor_settings()` and the duotone presets CSS of every theme.
#[test]
fn duotone_editor_settings_match_php() {
    for theme in THEMES {
        let Some((app, db)) = app(theme) else { return };
        let Some(expected) = php_json(
            &db,
            "echo wp_json_encode(WP_Duotone::add_editor_settings(array('styles' => array(array('css' => 'x')))));",
            &json!({}),
        ) else {
            return;
        };
        let ctx = ctx(&app, theme);
        let actual =
            rf_supports::duotone::add_editor_settings(&ctx, json!({"styles": [{"css": "x"}]}));
        assert_eq!(
            serde_json::to_string(&actual).unwrap(),
            serde_json::to_string(&expected).unwrap(),
            "[{theme}]"
        );
    }
}

/// Extra coverage: responsive grid spans, flex/constrained variants, fluid sizes, gradients,
/// element styles, borders per side, position, dimensions, background, nested variations,
/// duotone on other blocks, block-level settings, states/viewport styles.
const EXTRA: &[&str] = &[
    r##"<!-- wp:group {"layout":{"type":"grid","minimumColumnWidth":"20rem","columnCount":3}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"columnSpan":2}}} --><p>a</p><!-- /wp:paragraph --><!-- wp:paragraph {"style":{"layout":{"columnSpan":3,"rowSpan":2}}} --><p>b</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"grid","minimumColumnWidth":"200px"}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"columnSpan":2}}} --><p>a</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"grid","columnCount":2}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"columnSpan":2}}} --><p>a</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"flex","orientation":"vertical","verticalAlignment":"space-between","justifyContent":"stretch"}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"selfStretch":"fixed","flexSize":"30%"}}} --><p>a</p><!-- /wp:paragraph --><!-- wp:paragraph {"style":{"layout":{"selfStretch":"fit"}}} --><p>a</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"spacing":{"blockGap":"0"}},"layout":{"type":"constrained","contentSize":"400px"}} --><div class="wp-block-group"><!-- wp:paragraph {"align":"full"} --><p class="alignfull">a</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"spacing":{"blockGap":"var:preset|spacing|20"}},"layout":{"type":"default"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"constrained","wideSize":"1000px"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"constrained","contentSize":"500px","justifyContent":"center"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"flex","flexWrap":"wrap","verticalAlignment":"top","justifyContent":"right"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"flex","orientation":"vertical","verticalAlignment":"center","justifyContent":"right"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:navigation {"layout":{"type":"flex","orientation":"vertical"},"style":{"spacing":{"blockGap":"5px"}}} /-->"##,
    r##"<!-- wp:post-content {"layout":{"type":"constrained"}} /-->"##,
    r##"<!-- wp:group {"tagName":"main","layout":{"type":"constrained"},"style":{"spacing":{"margin":{"top":"0"},"padding":{"top":"var:preset|spacing|50","bottom":"var:preset|spacing|50"}}}} --><main class="wp-block-group" style="margin-top:0;padding-top:var(--wp--preset--spacing--50);padding-bottom:var(--wp--preset--spacing--50)"><!-- wp:heading {"textAlign":"center","level":1,"fontSize":"x-large"} --><h1 class="wp-block-heading has-text-align-center has-x-large-font-size">H</h1><!-- /wp:heading --></main><!-- /wp:group -->"##,
    r##"<!-- wp:paragraph {"fontSize":"large","fontFamily":"manrope","style":{"typography":{"fontStyle":"italic","fontWeight":"700","textDecoration":"underline"}}} --><p class="has-manrope-font-family has-large-font-size" style="font-style:italic;font-weight:700;text-decoration:underline">t</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"2.25rem","lineHeight":"1.1"},"spacing":{"margin":{"top":"var:preset|spacing|30","bottom":"var:preset|spacing|30"}}}} --><p style="margin-top:var(--wp--preset--spacing--30);margin-bottom:var(--wp--preset--spacing--30);font-size:2.25rem;line-height:1.1">t</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"0.75rem"}}} --><p style="font-size:0.75rem">t</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"28px"}}} --><p style="font-size:28px">t</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"1.5em"}}} --><p style="font-size:1.5em">t</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"var:preset|font-size|large"}}} --><p style="font-size:var(--wp--preset--font-size--large)">t</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"20"}}} --><p style="font-size:20px">t</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:heading {"level":3,"style":{"typography":{"fontSize":"5rem","textAlign":"right"},"elements":{"link":{"color":{"text":"var:preset|color|accent-1"}}}}} --><h3 class="wp-block-heading has-text-align-right has-link-color" style="font-size:5rem">x</h3><!-- /wp:heading -->"##,
    r##"<!-- wp:group {"gradient":"gradient-1","style":{"elements":{"link":{"color":{"text":"#ff0000"},":hover":{"color":{"text":"#0000ff"}},":focus":{"color":{"text":"#00ff00"}}}}}} --><div class="wp-block-group has-gradient-1-gradient-background has-background has-link-color"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"color":{"gradient":"linear-gradient(135deg,rgb(6,147,227) 0%,rgb(155,81,224) 100%)"}}} --><div class="wp-block-group has-background" style="background:linear-gradient(135deg,rgb(6,147,227) 0%,rgb(155,81,224) 100%)"></div><!-- /wp:group -->"##,
    r##"<!-- wp:button {"style":{"elements":{"link":{"color":{"text":"#ff0000"}}},"color":{"background":"#000"}}} --><div class="wp-block-button"><a class="wp-block-button__link has-background wp-element-button" style="background-color:#000">b</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:group {"style":{"elements":{"h1":{"color":{"text":"red"}},"h6":{"color":{"background":"blue"}},"caption":{"color":{"text":"#123"}},"cite":{"typography":{"fontSize":"10px"}}}}} --><div class="wp-block-group"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"border":{"top":{"width":"1px","style":"solid","color":"var:preset|color|contrast"},"right":{"width":"2px"},"bottom":{},"left":{"color":"#00ff00","style":"dotted"},"radius":{"topLeft":"1px","topRight":"2px","bottomLeft":"3px","bottomRight":"4px"}}}} --><div class="wp-block-group"></div><!-- /wp:group -->"##,
    r##"<!-- wp:image {"style":{"border":{"radius":"20px","width":"3px","color":"#000"}}} --><figure class="wp-block-image has-custom-border"><img src="a.jpg" class="has-border-color" style="border-color:#000;border-width:3px;border-radius:20px"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:group {"style":{"position":{"type":"fixed","top":"10px"}}} --><div class="wp-block-group"><p>f</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"position":{"type":"sticky"}}} --><div class="wp-block-group"><p>f</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"position":{"type":"sticky","top":"var:preset|spacing|20"}},"layout":{"type":"flex"}} --><div class="wp-block-group"><p>f</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"dimensions":{"minHeight":"100vh","aspectRatio":"auto"}}} --><div class="wp-block-group" style="min-height:100vh"></div><!-- /wp:group -->"##,
    r##"<!-- wp:cover {"minHeight":400,"minHeightUnit":"px","style":{"dimensions":{"aspectRatio":"1"}}} --><div class="wp-block-cover" style="min-height:400px;aspect-ratio:1"><div class="wp-block-cover__inner-container"></div></div><!-- /wp:cover -->"##,
    r##"<!-- wp:group {"style":{"dimensions":{"width":"300px","height":"200px"}}} --><div class="wp-block-group"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"background":{"backgroundImage":{"url":"https://e.com/a b.jpg"},"backgroundSize":"contain","backgroundPosition":"top left"},"color":{"gradient":"linear-gradient(red,blue)"}}} --><div class="wp-block-group has-background" style="background:linear-gradient(red,blue)"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"background":{"backgroundImage":"none"}}} --><div class="wp-block-group"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"background":{"backgroundSize":"50%"}}} --><div class="wp-block-group"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"shadow":"0px 1px 2px rgba(0,0,0,.2)"}} --><div class="wp-block-group" style="box-shadow:0px 1px 2px rgba(0,0,0,.2)"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"className":"is-style-section-2","layout":{"type":"constrained"}} --><div class="wp-block-group is-style-section-2"><!-- wp:group {"className":"is-style-section-3"} --><div class="wp-block-group is-style-section-3"><!-- wp:button --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">b</a></div><!-- /wp:button --></div><!-- /wp:group --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"className":"is-style-section-4 is-style-section-5 extra"} --><div class="wp-block-group is-style-section-4 is-style-section-5 extra"></div><!-- /wp:group -->"##,
    r##"<!-- wp:list {"className":"is-style-checkmark-list"} --><ul class="wp-block-list is-style-checkmark-list"><!-- wp:list-item --><li>i</li><!-- /wp:list-item --></ul><!-- /wp:list -->"##,
    r##"<!-- wp:heading {"className":"is-style-asterisk"} --><h2 class="wp-block-heading is-style-asterisk">a</h2><!-- /wp:heading -->"##,
    r##"<!-- wp:image {"style":{"color":{"duotone":"var:preset|duotone|duotone-2"}}} --><figure class="wp-block-image"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:post-featured-image {"style":{"color":{"duotone":["#ff0000","#00ff00","#0000ff"]}}} /-->"##,
    r##"<!-- wp:site-logo {"style":{"color":{"duotone":"var(--wp--preset--duotone--duotone-3)"}}} /-->"##,
    r##"<!-- wp:paragraph {"metadata":{"blockVisibility":{"viewport":{"mobile":false}}},"className":"x"} --><p class="x">m</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:paragraph {"metadata":{"blockVisibility":{"viewport":{"mobile":false,"tablet":false,"desktop":false}}}} --><p>all</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:group {"settings":{"typography":{"fontSizes":{"custom":[{"slug":"tiny","size":"8px","name":"Tiny"}]}},"color":{"gradients":{"custom":[{"slug":"g","gradient":"linear-gradient(red,blue)","name":"G"}]},"duotone":{"custom":[{"slug":"d","colors":["#000","#fff"],"name":"D"}]}}}} --><div class="wp-block-group"><!-- wp:group {"settings":{"color":{"palette":{"custom":[{"slug":"inner","color":"#000","name":"I"}]}}}} --><div class="wp-block-group"></div><!-- /wp:group --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"spacing":{"padding":"10px","margin":"var:preset|spacing|40"}}} --><div class="wp-block-group"></div><!-- /wp:group -->"##,
    r##"<!-- wp:columns {"verticalAlignment":"center","isStackedOnMobile":false} --><div class="wp-block-columns are-vertically-aligned-center is-not-stacked-on-mobile"><!-- wp:column {"verticalAlignment":"center","width":"66.66%","layout":{"type":"default"},"style":{"spacing":{"blockGap":"0"}}} --><div class="wp-block-column is-vertically-aligned-center" style="flex-basis:66.66%"><p>c</p></div><!-- /wp:column --></div><!-- /wp:columns -->"##,
    r##"<!-- wp:quote {"style":{"spacing":{"blockGap":"3rem"}}} --><blockquote class="wp-block-quote"><p>q</p></blockquote><!-- /wp:quote -->"##,
    r##"<!-- wp:group {"layout":{"type":"flex","flexWrap":"nowrap"},"style":{"@tablet":{"layout":{"type":"flex","orientation":"vertical"}}}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:button {"style":{":hover":{"typography":{"textDecoration":"underline"},"shadow":"var:preset|shadow|natural"},"@mobile":{":hover":{"color":{"text":"#ff0000"}}}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:paragraph {"style":{"@mobile":{"typography":{"fontSize":"2rem","lineHeight":"1"}},"@tablet":{"spacing":{"margin":{"top":"var:preset|spacing|30"}},"border":{"radius":"3px","width":"1px","style":"solid"}}}} --><p>r</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:group {"layout":{"type":"grid","columnCount":3},"style":{"@mobile":{"layout":{"columnCount":1}}}} --><div class="wp-block-group"><!-- wp:paragraph {"style":{"layout":{"columnSpan":2},"@mobile":{"layout":{"columnSpan":1}}}} --><p>g</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"@mobile":{"dimensions":{"minHeight":"10px"},"shadow":"none","background":{"backgroundImage":{"url":"https://e.com/m.jpg"}}}}} --><div class="wp-block-group"></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"constrained"}} --><div class="wp-block-group"><!-- wp:group {"settings":{"color":{"palette":{"custom":[{"slug":"x","color":"#111","name":"X"}]}}}} --><div class="wp-block-group"><p>s</p></div><!-- /wp:group --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"className":"is-style-section-1","settings":{"spacing":{"spacingSizes":{"custom":[{"slug":"big","size":"9rem","name":"Big"}]}}}} --><div class="wp-block-group is-style-section-1"><p>s</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:paragraph --><p>a <mark class="wp-note" data-note="1">noted</mark> <mark>kept</mark></p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:group {"layout":{"type":"flex"}} --><div class="wp-block-group"><!-- wp:image {"style":{"color":{"duotone":["#000","#f00"]},"layout":{"selfStretch":"fit"}}} --><figure class="wp-block-image"><img src="a.jpg"/></figure><!-- /wp:image --></div><!-- /wp:group -->"##,
];

#[test]
fn extra_supports_match_php() {
    for theme in THEMES {
        compare(theme, EXTRA);
    }
}

/// A theme without files (hence without theme.json): the classic-theme code paths
/// (group inner container, image outer wrapper, duotone classic styles).
const CLASSIC_THEME: &str = "rf-classic-missing";

const CLASSIC: &[&str] = &[
    r##"<!-- wp:group --><div class="wp-block-group"><!-- wp:paragraph --><p>a</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"tagName":"section","className":"x","layout":{"type":"constrained"}} --><section class="wp-block-group x"><p>a</p></section><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"flex","flexWrap":"nowrap"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"layout":{"type":"grid"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:group --><div class="wp-block-group"><div class="wp-block-group__inner-container"><p>old</p></div></div><!-- /wp:group -->"##,
    r##"<!-- wp:group {"style":{"spacing":{"blockGap":"3px"}},"layout":{"type":"default"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:image {"align":"left","className":"hires is-style-rounded"} --><figure class="wp-block-image alignleft hires is-style-rounded"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:image {"align":"center"} --><figure class="wp-block-image aligncenter size-large"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:image {"align":"wide"} --><figure class="wp-block-image alignwide"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:image {"align":"right","style":{"color":{"duotone":["#000000","#ffffff"]}}} --><figure class="wp-block-image alignright"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:image {"style":{"color":{"duotone":"var:preset|duotone|dark-grayscale"}}} --><figure class="wp-block-image"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:columns --><div class="wp-block-columns"><!-- wp:column --><div class="wp-block-column"><p>c</p></div><!-- /wp:column --></div><!-- /wp:columns -->"##,
    r##"<!-- wp:buttons --><div class="wp-block-buttons"><!-- wp:button --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button --></div><!-- /wp:buttons -->"##,
    r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"3rem"},"elements":{"link":{"color":{"text":"#ff0000"}}}}} --><p class="has-link-color" style="font-size:3rem">a</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:group {"className":"is-style-section-1"} --><div class="wp-block-group is-style-section-1"></div><!-- /wp:group -->"##,
];

#[test]
fn classic_theme_matches_php() {
    compare(CLASSIC_THEME, CLASSIC);
    compare(CLASSIC_THEME, LAYOUT);
    compare(CLASSIC_THEME, STYLES);
}

/// Global styles duotone (`styles.blocks.*.filter.duotone`): TT5 with the "Midnight" style
/// variation saved as the user's global styles, so image/cover/featured image/site logo/avatar
/// get the `midnight-filter` preset without a block attribute.
const GLOBAL_DUOTONE: &[&str] = &[
    r##"<!-- wp:image --><figure class="wp-block-image"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:image {"style":{"color":{"duotone":"unset"}}} --><figure class="wp-block-image"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:image {"style":{"color":{"duotone":["#111111","#eeeeee"]}}} --><figure class="wp-block-image"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:cover {"url":"a.jpg"} --><div class="wp-block-cover"><img class="wp-block-cover__image-background" src="a.jpg"/><div class="wp-block-cover__inner-container"></div></div><!-- /wp:cover -->"##,
    r##"<!-- wp:group {"layout":{"type":"constrained"}} --><div class="wp-block-group"><!-- wp:paragraph --><p>p</p><!-- /wp:paragraph --></div><!-- /wp:group -->"##,
    r##"<!-- wp:button {"className":"is-style-outline"} --><div class="wp-block-button is-style-outline"><a class="wp-block-button__link wp-element-button">o</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:group {"className":"is-style-section-3","layout":{"type":"flex"}} --><div class="wp-block-group is-style-section-3"><p>s</p></div><!-- /wp:group -->"##,
];

const PHP_SET_USER_STYLES: &str = r#"
$data = isset($in['data']) ? $in['data'] : json_decode(file_get_contents(get_theme_file_path('styles/' . $in['variation'] . '.json')), true);
unset($data['title'], $data['slug'], $data['$schema']);
$data['isGlobalStylesUserThemeJSON'] = true;
$post = WP_Theme_JSON_Resolver::get_user_data_from_wp_global_styles(wp_get_theme(), true);
wp_update_post(array('ID' => $post['ID'], 'post_content' => wp_slash(wp_json_encode($data))));
// tax_input is ignored without a user who can assign terms.
wp_set_post_terms($post['ID'], array(get_stylesheet()), 'wp_theme');
echo wp_json_encode($post['ID']);
"#;

#[test]
fn global_styles_duotone_matches_php() {
    let theme = "twentytwentyfive";
    let Some((app, db)) = app_in(theme, "rf_test_supports_tt5_midnight", |db| {
        // Skipped (no user styles) when PHP is unavailable; compare_in then skips too.
        let _ = php_json(
            db,
            PHP_SET_USER_STYLES,
            &json!({"variation": "08-midnight"}),
        );
    }) else {
        return;
    };
    compare_in(&app, &db, theme, GLOBAL_DUOTONE);
    compare_in(&app, &db, theme, MISC);

    // TT4 "Ember": `core/image` gets the `duotone-2` preset through global styles.
    let theme = "twentytwentyfour";
    let Some((app, db)) = app_in(theme, "rf_test_supports_tt4_ember", |db| {
        let _ = php_json(db, PHP_SET_USER_STYLES, &json!({"variation": "ember"}));
    }) else {
        return;
    };
    compare_in(&app, &db, theme, GLOBAL_DUOTONE);
    compare_in(&app, &db, theme, STYLES);
}

/// Per-instance state styles (states.php): pseudo states of buttons / navigation links,
/// background resets, border and dimension fallbacks, feature selectors, viewport states with
/// elements and nested pseudo states.
const STATES: &[&str] = &[
    r##"<!-- wp:button {"gradient":"vivid-cyan-blue-to-vivid-purple","style":{":hover":{"color":{"background":"#111111"}},":active":{"color":{"gradient":"linear-gradient(red,blue)","text":"var:preset|color|base"}}}} --><div class="wp-block-button"><a class="wp-block-button__link has-background wp-element-button">B</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:button {"style":{":focus-visible":{"border":{"width":"2px","color":"#000"},"outline":"none"},":hover":{"border":{"top":{"color":"#f00"},"radius":{"topLeft":"3px"}}}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:button {"style":{":hover":{"typography":{"fontSize":"2rem","fontWeight":"700","textAlign":"center","letterSpacing":"1px"},"spacing":{"padding":{"top":"var:preset|spacing|20","left":"4px"}}}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:button {"style":{":hover":{"dimensions":{"minHeight":"40px"}},":focus":{"dimensions":{"aspectRatio":"16/9"}},":active":{"dimensions":{"aspectRatio":"auto"}}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:navigation-link {"label":"L","url":"#","style":{":hover":{"color":{"text":"#ff0000"}},":focus":{"typography":{"textDecoration":"underline"}}}} /-->"##,
    r##"<!-- wp:button {"style":{"@mobile":{":hover":{"color":{"background":"#00ff00"}},"color":{"text":"#000"}},"@tablet":{":active":{"border":{"style":"dashed"}}}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:image {"style":{"@mobile":{"border":{"radius":"50%","width":"1px"},"dimensions":{"aspectRatio":"1"},"shadow":"var:preset|shadow|natural"}}} --><figure class="wp-block-image"><img src="a.jpg"/></figure><!-- /wp:image -->"##,
    r##"<!-- wp:paragraph {"style":{"@mobile":{"elements":{"link":{"color":{"text":"#123456"},":visited":{"color":{"text":"#654321"}},":focus-visible":{"typography":{"textDecoration":"none"}}},"heading":{"color":{"text":"red"}},"button":{":hover":{"color":{"background":"#000"}}}}},"@tablet":{"typography":{"fontSize":"var:preset|font-size|large"}}}} --><p>e</p><!-- /wp:paragraph -->"##,
    r##"<!-- wp:heading {"style":{"@mobile":{"typography":{"textAlign":"left","textTransform":"uppercase"},"color":{"gradient":"linear-gradient(red,blue)"},"spacing":{"margin":"0"}}}} --><h2 class="wp-block-heading">h</h2><!-- /wp:heading -->"##,
    r##"<!-- wp:group {"style":{"@mobile":{"spacing":{"blockGap":"0px"},"layout":{"type":"flex","orientation":"vertical"}},"@tablet":{"spacing":{"blockGap":"var:preset|spacing|50"}}},"layout":{"type":"constrained"}} --><div class="wp-block-group"><p>g</p></div><!-- /wp:group -->"##,
    r##"<!-- wp:button {"style":{":hover":{}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button -->"##,
    r##"<!-- wp:button {"style":{":hover":{"color":{"background":"#111111"}}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button --><!-- wp:button {"style":{":hover":{"color":{"background":"#111111"}}}} --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">C</a></div><!-- /wp:button -->"##,
];

#[test]
fn states_match_php() {
    for theme in THEMES {
        compare(theme, STATES);
    }
}

/// Real-world markup: every registered block pattern (core + theme patterns, as the PHP
/// registry returns them) and the theme's block templates and template parts, rendered in
/// batches (supports only, like the other comparisons).
#[test]
fn theme_patterns_and_templates_match_php() {
    for theme in THEMES {
        let Some((app, db)) = app(theme) else { return };
        let Some(patterns) = php_json(
            &db,
            "echo wp_json_encode(array_values(wp_list_pluck(WP_Block_Patterns_Registry::get_instance()->get_all_registered(), 'content')));",
            &json!({}),
        ) else {
            return;
        };
        let mut markup: Vec<String> = patterns
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let dir = Ctx::cli(app.clone()).cfg().themes_dir().join(theme);
        for sub in ["templates", "parts"] {
            let Ok(entries) = std::fs::read_dir(dir.join(sub)) else {
                continue;
            };
            let mut files: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            files.sort();
            for f in files {
                if let Ok(s) = std::fs::read_to_string(&f) {
                    markup.push(s);
                }
            }
        }
        // Batches of ~40 KB keep the PHP runs small.
        let mut batch: Vec<&str> = Vec::new();
        let mut size = 0;
        for m in &markup {
            batch.push(m);
            size += m.len();
            if size > 40_000 {
                compare_in(&app, &db, theme, &batch);
                batch.clear();
                size = 0;
            }
        }
        if !batch.is_empty() {
            compare_in(&app, &db, theme, &batch);
        }
    }
}

/// User global styles that change the settings block supports read: custom fluid typography
/// bounds, `useRootPaddingAwareAlignments` off, `blockGap` on, custom layout sizes, user
/// font sizes (fluid on/off per preset) and root/block-level `blockGap` styles.
#[test]
fn user_settings_match_php() {
    let theme = "twentytwentythree";
    let data = json!({
        "version": 3,
        "settings": {
            "useRootPaddingAwareAlignments": false,
            "layout": {"contentSize": "700px", "wideSize": "1100px"},
            "spacing": {"blockGap": true},
            "typography": {
                "fluid": {"minFontSize": "15px", "maxViewportWidth": "1000px", "minViewportWidth": "20rem"},
                "fontSizes": [
                    {"slug": "huge", "size": "4rem", "name": "Huge"},
                    {"slug": "fixed", "size": "30px", "name": "Fixed", "fluid": false},
                    {"slug": "bounded", "size": "2rem", "name": "Bounded", "fluid": {"min": "1rem", "max": "3rem"}}
                ]
            }
        },
        "styles": {
            "spacing": {"blockGap": "2.5rem"},
            "blocks": {
                "core/group": {"spacing": {"blockGap": "7px"}},
                "core/columns": {"spacing": {"blockGap": {"top": "1px", "left": "3px"}}}
            }
        }
    });
    let Some((app, db)) = app_in(theme, "rf_test_supports_tt3_user", |db| {
        let _ = php_json(db, PHP_SET_USER_STYLES, &json!({"data": data}));
    }) else {
        return;
    };
    let cases: &[&str] = &[
        r##"<!-- wp:paragraph {"fontSize":"huge"} --><p class="has-huge-font-size">a</p><!-- /wp:paragraph -->"##,
        r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"4rem"}}} --><p style="font-size:4rem">a</p><!-- /wp:paragraph -->"##,
        r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"13px"}}} --><p style="font-size:13px">a</p><!-- /wp:paragraph -->"##,
        r##"<!-- wp:paragraph {"style":{"typography":{"fontSize":"48px"}}} --><p style="font-size:48px">a</p><!-- /wp:paragraph -->"##,
        r##"<!-- wp:group {"layout":{"type":"constrained"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
        r##"<!-- wp:group {"layout":{"type":"flex"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
        r##"<!-- wp:group {"layout":{"type":"grid","minimumColumnWidth":"10rem"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
        r##"<!-- wp:columns --><div class="wp-block-columns"><!-- wp:column --><div class="wp-block-column"><p>c</p></div><!-- /wp:column --></div><!-- /wp:columns -->"##,
        r##"<!-- wp:buttons --><div class="wp-block-buttons"><!-- wp:button --><div class="wp-block-button"><a class="wp-block-button__link wp-element-button">B</a></div><!-- /wp:button --></div><!-- /wp:buttons -->"##,
        r##"<!-- wp:group {"style":{"spacing":{"blockGap":"0"}},"layout":{"type":"default"}} --><div class="wp-block-group"><p>a</p></div><!-- /wp:group -->"##,
    ];
    compare_in(&app, &db, theme, cases);
    compare_in(&app, &db, theme, LAYOUT);
    compare_in(&app, &db, theme, STYLES);
}
