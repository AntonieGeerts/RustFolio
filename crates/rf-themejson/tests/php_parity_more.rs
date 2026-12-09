//! More live comparisons against the PHP reference (`/var/www/wprust/reference/wp-php`):
//! fluid typography, the style engine and per-block global styles over many inputs.
//! Skipped when `wp-php` is unavailable.

use rf_core::{Ctx, Value, json};
use rf_themejson::arr::to_php_json;
use rf_themejson::blocks::{register_block_style, style_props};
use rf_themejson::theme_env::{ThemeEnv, set_theme_env};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

fn php(code: &str, input: &Value) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        eprintln!("skipping: {WP_PHP} not available");
        return None;
    }
    let dir = std::env::temp_dir().join(format!(
        "rf-themejson-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    std::fs::write(&dir, serde_json::to_string(input).unwrap()).unwrap();
    let full = format!("$in = json_decode(file_get_contents(getenv('RF_IN_FILE')), true); {code}");
    let out = Command::new(WP_PHP)
        .arg(full)
        .env("RF_IN_FILE", &dir)
        .output()
        .ok();
    let _ = std::fs::remove_file(&dir);
    let out = out?;
    if !out.status.success() {
        panic!("php failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn rand_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

fn norm(s: &str) -> String {
    s.replace("127.0.0.1:8082", "HOST")
        .replace("127.0.0.1:8081", "HOST")
}

fn app() -> Arc<rf_core::App> {
    static APP: std::sync::OnceLock<Arc<rf_core::App>> = std::sync::OnceLock::new();
    APP.get_or_init(|| {
        let mut b = rf_core::testing::test_builder("rf_test_themejson_more");
        rf_themejson::register(&mut b);
        b.build()
    })
    .clone()
}

fn ctx() -> Ctx {
    let ctx = Ctx::cli(app());
    let env = ThemeEnv::from_dirs(
        &ctx,
        &ctx.cfg().themes_dir(),
        "twentytwentyfive",
        "twentytwentyfive",
    );
    set_theme_env(&ctx, env);
    register_block_style(
        &ctx,
        "core/list",
        style_props("checkmark-list", "Checkmark"),
    );
    ctx
}

/// Compares two JSON arrays element by element, reporting every differing input.
fn compare_arrays(inputs: &Value, mine: &[Value], php_out: &str) {
    let theirs: Value = serde_json::from_str(php_out)
        .unwrap_or_else(|e| panic!("bad json from php ({e}): {php_out}"));
    let theirs = theirs.as_array().unwrap();
    assert_eq!(theirs.len(), mine.len());
    let mut failures = Vec::new();
    for (i, (m, t)) in mine.iter().zip(theirs).enumerate() {
        let m = norm(&serde_json::to_string(&to_php_json(m)).unwrap());
        let t = norm(&serde_json::to_string(t).unwrap());
        if m != t {
            failures.push(format!(
                "input {}\n  rust: {m}\n  php:  {t}",
                serde_json::to_string(&inputs[i]).unwrap()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} differ:\n{}",
        failures.len(),
        mine.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn fluid_typography_matches_php() {
    let sizes = json!([
        "1.5rem",
        "32px",
        "13px",
        "14px",
        "15px",
        "2em",
        "1rem",
        "0.875rem",
        "100px",
        "3.2rem",
        12,
        16,
        24.5,
        "12",
        "1.25",
        "abc",
        "",
        "0",
        0,
        "clamp(1rem, 2vw, 3rem)",
        "10%",
        "2vw",
        "1.2REM",
        ".5rem",
        "72px",
        "4rem",
        "10.0px",
        "12px\n",
        "1.123456rem"
    ]);
    let fluids = json!([null, true, false, {"min": "10px"}, {"max": "40px"}, {"min": "1rem", "max": "3rem"}, {"min": "12px", "max": "2rem"},
        {}, {"min": 10}, {"min": "2vw"}, "yes"]);
    let settings = json!([
        {"typography": {"fluid": true}, "layout": {"wideSize": "1340px"}},
        {"typography": {"fluid": false}, "layout": {}},
        {"typography": {"fluid": {"minFontSize": "16px"}}, "layout": {"wideSize": "1000px"}},
        {"typography": {"fluid": {"minViewportWidth": "768px", "maxViewportWidth": "1200px"}}, "layout": {"wideSize": "50vw"}},
        {"typography": {"fluid": {"minFontSize": "1rem", "maxViewportWidth": "100rem"}}, "layout": {"wideSize": "1340px"}},
        {"typography": {"fluid": {"minViewportWidth": "20em"}}, "layout": {}},
        {"typography": {"fluid": {"minFontSize": "bad"}}, "layout": {"wideSize": "80rem"}},
        {"typography": {}, "layout": {}},
        {"typography": {"fluid": {"minViewportWidth": "1600px", "maxViewportWidth": "1600px"}}, "layout": {}}
    ]);
    let mut cases = Vec::new();
    for s in sizes.as_array().unwrap() {
        for f in fluids.as_array().unwrap() {
            for st in settings.as_array().unwrap() {
                let mut p = json!({"size": s});
                if !f.is_null() {
                    p["fluid"] = f.clone();
                }
                cases.push(json!([p, st]));
            }
        }
    }
    let cases = Value::Array(cases);
    let Some(out) = php(
        "echo wp_json_encode(array_map(function($c){ return @wp_get_typography_font_size_value($c[0], $c[1]); }, $in));",
        &cases,
    ) else {
        return;
    };
    let ctx = ctx();
    let mine: Vec<Value> = cases
        .as_array()
        .unwrap()
        .iter()
        .map(|c| rf_themejson::typography::wp_get_typography_font_size_value(&ctx, &c[0], &c[1]))
        .collect();
    compare_arrays(&cases, &mine, &out);
}

const STYLE_PATHS: &[&[&str]] = &[
    &["background", "backgroundImage"],
    &["background", "backgroundPosition"],
    &["background", "backgroundRepeat"],
    &["background", "backgroundSize"],
    &["background", "backgroundAttachment"],
    &["background", "gradient"],
    &["color", "text"],
    &["color", "background"],
    &["color", "gradient"],
    &["border", "color"],
    &["border", "radius"],
    &["border", "style"],
    &["border", "width"],
    &["border", "top"],
    &["border", "right"],
    &["border", "bottom"],
    &["border", "left"],
    &["shadow"],
    &["dimensions", "aspectRatio"],
    &["dimensions", "height"],
    &["dimensions", "minHeight"],
    &["dimensions", "minWidth"],
    &["dimensions", "objectFit"],
    &["dimensions", "width"],
    &["spacing", "padding"],
    &["spacing", "margin"],
    &["spacing", "blockGap"],
    &["typography", "fontSize"],
    &["typography", "fontFamily"],
    &["typography", "fontStyle"],
    &["typography", "fontWeight"],
    &["typography", "lineHeight"],
    &["typography", "textColumns"],
    &["typography", "textDecoration"],
    &["typography", "textIndent"],
    &["typography", "textTransform"],
    &["typography", "letterSpacing"],
    &["typography", "writingMode"],
    &["outline", "color"],
    &["elements", "link"],
];

fn style_values() -> Value {
    json!([
        "red", "var:preset|color|vivid-red", "var:preset|font-size|x-large", "var:preset|spacing|40", "var:preset|", "var:custom|x|y", "",
        "0", 0, 12, 1.5, null, true, false, ["a", "b"], {"top": "1px", "bogus": "2px", "left": "var:preset|spacing|40"},
        {"topLeft": "var:preset|border-radius|sm", "bottomRight": 3}, {"color": "var:preset|color|base", "width": "2px", "style": "dotted"},
        {"color": "#fff", "width": "", "style": null}, "url(javascript:x)", "a;b", "var(--wp--x)", {"url": "https://x.test/y z.png", "id": 3},
        {"url": ""}, {"source": "file", "url": "a.png"}, "1px solid red", "expression(alert(1))", "calc(1px + 2px)", "<b>x</b>",
        "a { b }", "\"quoted\"", "16/9", "var:preset|shadow|natural", "var:preset|dimension|md", "var:preset|gradient|a b"
    ])
}

fn set_path(v: &mut Value, path: &[&str], val: Value) {
    let mut cur = v;
    for (i, k) in path.iter().enumerate() {
        if i + 1 == path.len() {
            cur[*k] = val;
            return;
        }
        if !cur.get(*k).is_some_and(Value::is_object) {
            cur[*k] = json!({});
        }
        cur = cur.get_mut(*k).unwrap();
    }
}

#[test]
fn style_engine_fuzz_matches_php() {
    let values = style_values();
    let options = json!([{}, {"convert_vars_to_classnames": true}, {"selector": ".s"}, {"selector": ".s", "convert_vars_to_classnames": true}]);
    let mut cases = Vec::new();
    for (pi, path) in STYLE_PATHS.iter().enumerate() {
        for (vi, val) in values.as_array().unwrap().iter().enumerate() {
            let mut styles = json!({});
            set_path(&mut styles, path, val.clone());
            let opt = &options[(pi + vi) % 4];
            cases.push(json!([styles, opt]));
        }
    }
    // A few combined inputs.
    cases.push(json!([{"color": {"text": "var:preset|color|a", "background": "var:preset|color|b", "gradient": "var:preset|gradient|c"},
        "typography": {"fontSize": "var:preset|font-size|d", "fontFamily": "var:preset|font-family|e"}, "border": {"color": "var:preset|color|f"}},
        {"convert_vars_to_classnames": true}]));
    cases.push(json!([{"spacing": {"padding": {"top": "var:preset|spacing|10", "right": "0", "bottom": 0, "left": null}},
        "border": {"top": {"width": "1px", "color": "var:preset|color|x"}, "radius": {"topLeft": "2px"}}}, {"selector": ".t"}]));
    let cases = Value::Array(cases);
    let Some(out) = php(
        "echo wp_json_encode(array_map(function($c){ return @wp_style_engine_get_styles($c[0], $c[1]); }, $in));",
        &cases,
    ) else {
        return;
    };
    let ctx = ctx();
    let mine: Vec<Value> = cases
        .as_array()
        .unwrap()
        .iter()
        .map(|c| rf_themejson::style_engine::wp_style_engine_get_styles_value(&ctx, &c[0], &c[1]))
        .collect();
    compare_arrays(&cases, &mine, &out);
}

#[test]
fn global_styles_for_blocks_match_php() {
    let queue = json!([
        "wp-block-button",
        "wp-block-group",
        "wp-block-list",
        "wp-block-navigation",
        "wp-block-post-title",
        "wp-block-quote"
    ]);
    let Some(out) = php(
        "wp_register_style('global-styles', false); add_filter('should_load_block_assets_on_demand', '__return_false'); \
         wp_add_global_styles_for_blocks(); $a = wp_styles()->get_data('global-styles', 'after'); \
         wp_styles()->registered['global-styles']->extra = array(); remove_all_filters('should_load_block_assets_on_demand'); \
         add_filter('should_load_block_assets_on_demand', '__return_true'); wp_styles()->queue = $in; \
         wp_add_global_styles_for_blocks(); $b = wp_styles()->get_data('global-styles', 'after'); \
         echo wp_json_encode(array($a, $b));",
        &queue,
    ) else {
        return;
    };
    let ctx = ctx();
    let q: Vec<String> = queue
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let enq = |h: &str| q.iter().any(|x| x == h);
    let mut results = Vec::new();
    for pass in 0..2 {
        // Run each mode twice: the second run is served from the transient cache.
        let a: Vec<Value> =
            rf_themejson::global_styles::wp_add_global_styles_for_blocks(&ctx, false, &enq)
                .into_iter()
                .map(|b| Value::String(b.css))
                .collect();
        let b: Vec<Value> =
            rf_themejson::global_styles::wp_add_global_styles_for_blocks(&ctx, true, &enq)
                .into_iter()
                .map(|b| Value::String(b.css))
                .collect();
        if pass == 1 {
            results.push(Value::Array(a));
            results.push(Value::Array(b));
        }
    }
    let theirs: Value = serde_json::from_str(&out).unwrap();
    for i in 0..2 {
        let t: Vec<String> = theirs[i]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let m: Vec<String> = results[i]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(m.len(), t.len(), "mode {i}: chunk count");
        for (j, (x, y)) in m.iter().zip(&t).enumerate() {
            assert_eq!(norm(x), norm(y), "mode {i} chunk {j}");
        }
    }
}

/// Theme supports (editor palettes, font sizes, gradients, spacing sizes, custom units...)
/// merged under the theme's theme.json, and a theme.json hidden with the `theme_file_path`
/// filter.
#[test]
fn theme_supports_match_php() {
    let supports = json!([
        ["editor-color-palette", [[{"name": "Strong magenta", "slug": "strong-magenta", "color": "#a156b4"}, {"name": "Very dark gray", "slug": "very-dark-gray", "color": "#444"}]]],
        ["editor-font-sizes", [[{"name": "Small", "size": 12, "slug": "small"}, {"name": "Huge", "size": "3.5rem", "slug": "huge"}]]],
        ["editor-gradient-presets", [[{"name": "Vivid", "gradient": "linear-gradient(135deg,rgba(6,147,227,1) 0%,rgb(155,81,224) 100%)", "slug": "vivid"}]]],
        ["editor-spacing-sizes", [[{"name": "Tiny", "size": "4px", "slug": "10"}, {"name": "Big", "size": "4rem", "slug": "90"}]]],
        ["custom-line-height", null],
        ["custom-spacing", null],
        ["custom-units", ["rem", "em"]],
        ["disable-custom-colors", null],
        ["disable-custom-gradients", null],
        ["link-color", null],
        ["border", null],
        ["appearance-tools", null],
        ["default-color-palette", null]
    ]);
    // One process per variant: wp_theme_has_theme_json() caches its result statically.
    let mut theirs = Vec::new();
    for classic in [false, true] {
        let code = format!(
            "foreach ($in as $s) {{ if ($s[1] === null) {{ add_theme_support($s[0]); }} else {{ add_theme_support($s[0], ...$s[1]); }} }} \
             if ({classic}) {{ add_filter('theme_file_path', function($p, $f) {{ return 'theme.json' === $f ? '/nonexistent/theme.json' : $p; }}, 10, 2); }} \
             wp_clean_theme_json_cache(); \
             echo wp_json_encode(array(wp_get_global_stylesheet(), wp_get_global_settings(), wp_theme_has_theme_json()));"
        );
        let Some(out) = php(&code, &supports) else {
            return;
        };
        theirs.push(serde_json::from_str::<Value>(&out).unwrap());
    }
    let mut mine = Vec::new();
    for classic in [false, true] {
        let ctx = ctx();
        rf_themejson::theme_env::update_theme_env(&ctx, |env| {
            for s in supports.as_array().unwrap() {
                let args = s[1].as_array().cloned();
                env.add_theme_support(s[0].as_str().unwrap(), args);
            }
        });
        if classic {
            // As in PHP, wp_theme_has_theme_json() was already computed (and statically
            // cached) while WordPress loaded, before the filter below exists.
            assert!(rf_themejson::theme_env::wp_theme_has_theme_json(&ctx));
            rf_core::hooks::add_filter(&ctx, "theme_file_path", "test", 10, |_c, p, args| {
                if args.first().and_then(Value::as_str) == Some("theme.json") {
                    json!("/nonexistent/theme.json")
                } else {
                    p
                }
            });
        }
        rf_themejson::global_styles::wp_clean_theme_json_cache(&ctx);
        mine.push(json!([
            rf_themejson::wp_get_global_stylesheet(&ctx, &[]),
            rf_themejson::wp_get_global_settings(&ctx, &[], &Default::default()),
            rf_themejson::theme_env::wp_theme_has_theme_json(&ctx)
        ]));
    }
    for i in 0..2 {
        for j in 0..3 {
            let m = norm(&serde_json::to_string(&to_php_json(&mine[i][j])).unwrap());
            let t = norm(&serde_json::to_string(&theirs[i][j]).unwrap());
            assert!(m == t, "classic={i} part {j}:\n{}", first_diff(&m, &t));
        }
    }
}

fn first_diff(a: &str, b: &str) -> String {
    let pos = a
        .bytes()
        .zip(b.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let start = pos.saturating_sub(300);
    let cut = |s: &str, from: usize, to: usize| {
        String::from_utf8_lossy(&s.as_bytes()[from.min(s.len())..to.min(s.len())]).into_owned()
    };
    format!(
        "first difference at byte {pos} (len {} vs {})\n  rust: {}\n  php:  {}",
        a.len(),
        b.len(),
        cut(a, start, pos + 300),
        cut(b, start, pos + 300)
    )
}

/// User global styles stored in a `wp_global_styles` post (raw SQL path): the post is
/// created by `get_user_global_styles_post_id()`, its content replaced with a style
/// variation, and the stylesheet compared with PHP applying the same data as user data.
#[test]
fn user_global_styles_post_matches_php() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../web/wp-content/themes/twentytwentyfive/styles/03-dusk.json");
    let mut variation: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    variation["styles"]["css"] = json!("body{letter-spacing:0.01em}");
    variation["styles"]["blocks"]["core/paragraph"] =
        json!({"css": "& a{color:red}", "color": {"text": "var:preset|color|accent-2"}});
    let Some(out) = php(
        "add_filter('wp_theme_json_data_user', function ($d) use ($in) { return $d->update_with($in); }); wp_clean_theme_json_cache(); \
         echo wp_json_encode(array(wp_get_global_stylesheet(), wp_get_global_stylesheet(array('custom-css')), wp_get_global_styles()));",
        &variation,
    ) else {
        return;
    };
    let app = {
        let mut b = rf_core::testing::test_builder("rf_test_themejson_userpost");
        rf_themejson::register(&mut b);
        b.build()
    };
    let ctx = Ctx::cli(app);
    let env = ThemeEnv::from_dirs(
        &ctx,
        &ctx.cfg().themes_dir(),
        "twentytwentyfive",
        "twentytwentyfive",
    );
    set_theme_env(&ctx, env);
    register_block_style(
        &ctx,
        "core/list",
        style_props("checkmark-list", "Checkmark"),
    );
    assert!(
        rf_themejson::resolver::get_user_data_from_wp_global_styles(
            &ctx,
            "twentytwentyfive",
            false,
            &["publish"]
        )
        .is_none()
    );
    let id = rf_themejson::resolver::get_user_global_styles_post_id(&ctx).expect("post created");
    // Created once: a second lookup finds the same post.
    let found = rf_themejson::resolver::get_user_data_from_wp_global_styles(
        &ctx,
        "twentytwentyfive",
        true,
        &["publish"],
    )
    .unwrap();
    assert_eq!(found.id, id);
    assert_eq!(found.post_name, "wp-global-styles-twentytwentyfive");
    let mut content = variation.clone();
    content["isGlobalStylesUserThemeJSON"] = json!(true);
    ctx.db()
        .query(
            &format!(
                "UPDATE {} SET post_content = ? WHERE ID = ?",
                ctx.db().posts()
            ),
            (serde_json::to_string(&content).unwrap(), id),
        )
        .unwrap();
    rf_themejson::global_styles::wp_clean_theme_json_cache(&ctx);
    let mine = json!([
        rf_themejson::wp_get_global_stylesheet(&ctx, &[]),
        rf_themejson::wp_get_global_stylesheet(&ctx, &["custom-css"]),
        rf_themejson::wp_get_global_styles(&ctx, &[], &Default::default())
    ]);
    let theirs: Value = serde_json::from_str(&out).unwrap();
    for j in 0..3 {
        let m = norm(&serde_json::to_string(&to_php_json(&mine[j])).unwrap());
        let t = norm(&serde_json::to_string(&theirs[j]).unwrap());
        assert!(m == t, "part {j}:\n{}", first_diff(&m, &t));
    }
}

/// A set of theme.json documents exercising layout, block gap, root padding, presets,
/// spacing scales, fluid typography, viewports, elements and pseudo selectors.
fn theme_json_documents() -> Value {
    json!([
        {"version": 3,
         "settings": {"useRootPaddingAwareAlignments": true, "layout": {"contentSize": "640px", "wideSize": "1200px"},
            "spacing": {"blockGap": true, "spacingScale": {"operator": "+", "increment": 0.5, "steps": 4, "mediumStep": 2, "unit": "em"}},
            "typography": {"fluid": {"minFontSize": "15px", "maxViewportWidth": "1200px"},
                "fontSizes": [{"slug": "s", "size": "0.9rem"}, {"slug": "m", "size": "1.25rem", "fluid": {"min": "1rem", "max": "1.5rem"}},
                    {"slug": "l", "size": "48px", "fluid": false}, {"slug": "xl", "size": 64}],
                "fontFamilies": [{"slug": "sans", "name": "Sans", "fontFamily": "Inter, \"Helvetica Neue\", sans-serif",
                    "fontFace": [{"fontFamily": "Inter", "src": ["file:./assets/fonts/inter.woff2"], "fontWeight": "300 900", "fontStyle": "normal"}]}]},
            "shadow": {"presets": [{"slug": "soft", "name": "Soft", "shadow": "0 1px 2px rgba(0,0,0,.2)"}]},
            "border": {"radiusSizes": [{"slug": "sm", "name": "Small", "size": "4px"}]},
            "dimensions": {"aspectRatios": [{"slug": "wide", "name": "Wide", "ratio": "16/9"}], "dimensionSizes": [{"slug": "half", "name": "Half", "size": "50%"}]},
            "custom": {"line-height": {"body": 1.6, "heading": "1.1"}, "Spacing": {"Outer": "var(--wp--preset--spacing--40)"}}},
         "styles": {"spacing": {"padding": {"top": "0", "right": "var:preset|spacing|50", "bottom": "0", "left": "var:preset|spacing|50"}, "blockGap": "var:preset|spacing|40"},
            "typography": {"fontFamily": "var:preset|font-family|sans", "fontSize": "var:preset|font-size|m", "lineHeight": "var:custom|line-height|body"},
            "dimensions": {"minHeight": "100vh"}, "shadow": "var:preset|shadow|soft", "border": {"radius": "var:preset|border-radius|sm"},
            "background": {"backgroundImage": {"url": "https://example.com/bg.jpg"}, "backgroundSize": "cover"},
            "elements": {"heading": {"typography": {"fontWeight": "700"}}, "h2": {"typography": {"fontSize": "2rem"}},
                "button": {"color": {"background": "black", "text": "white"}, ":hover": {"color": {"background": "#333"}}, ":focus-visible": {"outline": {"width": "2px", "style": "solid", "color": "blue"}}},
                "link": {":visited": {"color": {"text": "purple"}}, ":active": {"color": {"text": "red"}}}, "caption": {"typography": {"fontSize": "0.8rem"}},
                "cite": {"typography": {"fontStyle": "italic"}}, "select": {"color": {"text": "green"}}},
            "blocks": {"core/group": {"spacing": {"blockGap": "0px", "padding": "1rem"}, "dimensions": {"aspectRatio": "var:preset|aspect-ratio|wide"}},
                "core/columns": {"spacing": {"blockGap": {"top": "var:preset|spacing|20", "left": "3rem"}}},
                "core/post-template": {"spacing": {"blockGap": "2rem"}}, "core/gallery": {"spacing": {"blockGap": "8px"}},
                "core/buttons": {"spacing": {"blockGap": "0.5rem"}}, "core/social-links": {"spacing": {"blockGap": "1em"}},
                "core/navigation": {"typography": {"fontSize": "var:preset|font-size|s"}, "elements": {"link": {":hover": {"typography": {"textDecoration": "underline"}}}}},
                "core/image": {"border": {"radius": "8px", "width": "1px", "color": "red"}, "filter": {"duotone": "#000 #fff"}, "shadow": "var:preset|shadow|soft"},
                "core/heading": {"elements": {"h1": {"typography": {"fontSize": "3rem"}}}, "typography": {"textTransform": "uppercase"}},
                "core/button": {"variations": {"outline": {"border": {"width": "2px"}, "elements": {"link": {"color": {"text": "red"}}}}}},
                "core/quote": {"css": "border-left: 2px solid; & p { margin: 0 } &::before{content:''}", "@tablet": {"spacing": {"padding": "2rem"}}},
                "core/site-title": {"typography": {"fontSize": "clamp(1rem, 2vw, 2rem)"}},
                "core/cover": {"background": {"backgroundImage": {"url": "file:./assets/images/x.png"}}}}}},
        {"version": 3,
         "settings": {"spacing": {"blockGap": false, "spacingScale": {"steps": 0}}, "layout": {"contentSize": "50rem"}, "typography": {"fluid": true,
            "fontSizes": [{"slug": "a", "size": "clamp(1rem, 1vw, 2rem)"}, {"slug": "b", "size": "2.25rem"}, {"slug": "c", "size": "13px"}]},
            "color": {"palette": [{"slug": "Fg One", "name": "Fg", "color": "#000"}], "gradients": [{"slug": "g", "name": "G", "gradient": "linear-gradient(red,blue)"}],
                "duotone": [{"slug": "dark", "name": "Dark", "colors": ["#111111", "#eeeeee"]}], "defaultPalette": false, "defaultDuotone": false},
            "blocks": {"core/button": {"color": {"palette": [{"slug": "btn", "name": "Btn", "color": "#f00"}]}},
                "core/paragraph": {"typography": {"fontSizes": [{"slug": "p", "size": "17px"}]}}}},
         "styles": {"spacing": {"blockGap": "1rem"}, "color": {"text": "var:preset|color|fg-one", "duotone": "var:preset|duotone|dark"},
            "blocks": {"core/group": {"spacing": {"blockGap": "2rem"}}, "core/image": {"filter": {"duotone": "var:preset|duotone|dark"}}}}},
        {"version": 2,
         "settings": {"spacing": {"blockGap": null, "units": ["px", "em"]}, "layout": {"contentSize": "700px", "wideSize": "1000px"},
            "color": {"palette": [{"slug": "a", "name": "A", "color": "#aaa"}]}, "typography": {"fontSizes": [{"slug": "normal", "size": "16px"}]}},
         "styles": {"spacing": {"blockGap": "24px"}, "elements": {"link": {"color": {"text": "var:preset|color|a"}}},
            "blocks": {"core/group": {"spacing": {"blockGap": "12px"}, "elements": {"h3": {"color": {"text": "red"}}}}}}},
        {"version": 1,
         "settings": {"color": {"custom": false, "palette": [{"slug": "x", "name": "X", "color": "#123"}]}, "spacing": {"customPadding": true, "units": ["px"]},
            "typography": {"customLineHeight": true, "fontSizes": [{"slug": "huge", "size": "40px"}]}, "border": {"customRadius": true},
            "blocks": {"core/paragraph": {"color": {"palette": [{"slug": "y", "name": "Y", "color": "#456"}]}}}},
         "styles": {"color": {"text": "var(--wp--preset--color--x)"}, "spacing": {"padding": "10px"},
            "blocks": {"core/paragraph": {"typography": {"fontSize": "var:preset|font-size|huge"}}}}},
        {"version": 3, "settings": {"appearanceTools": true, "useRootPaddingAwareAlignments": false, "layout": {"wideSize": "90vw"}},
         "styles": {"spacing": {"padding": "2rem", "blockGap": {"top": "1rem", "left": "2rem"}}, "css": ".a{b:c}",
            "variations": {"section-dark": {"color": {"background": "#000", "text": "#fff"}, "elements": {"link": {"color": {"text": "#ff0"}}},
                "blocks": {"core/heading": {"color": {"text": "#0ff"}}}}},
            "blocks": {"core/group": {"variations": {"section-dark": {"spacing": {"padding": "3rem"}}}},
                "core/list": {"variations": {"checkmark-list": {"typography": {"lineHeight": "2"}}}}}}}
    ])
}

#[test]
fn theme_json_documents_match_php() {
    let docs = theme_json_documents();
    let code = r#"
        $out = array();
        foreach ($in as $doc) {
          foreach (array('theme', 'custom', 'default', 'blocks') as $origin) {
            $t = new WP_Theme_JSON($doc, $origin);
            $r = array();
            $r[] = $t->get_stylesheet(array('variables', 'styles', 'presets', 'base-layout-styles', 'custom-css'), null, array('include_block_style_variations' => true));
            $r[] = $t->get_stylesheet(array('variables', 'styles', 'presets'), array($origin), array('scope' => '.editor-styles-wrapper', 'root_selector' => 'body', 'base_layout_styles' => true));
            $r[] = $t->get_stylesheet(array('styles'), null, array('skip_root_layout_styles' => true));
            $r[] = $t->get_stylesheet(array('base-layout-styles'));
            $r[] = $t->get_settings();
            $r[] = $t->get_data();
            $r[] = $t->get_raw_data();
            $r[] = @$t->get_svg_filters(array($origin));
            $r[] = WP_Theme_JSON::resolve_variables(clone $t)->get_raw_data();
            $r[] = WP_Theme_JSON::remove_insecure_properties($doc, $origin);
            $r[] = $t->get_stylesheet(array('styles'), array('custom'), array('include_block_style_variations' => true, 'skip_root_layout_styles' => true, 'scope' => '.is-style-x--1'));
            $r[] = $t->get_stylesheet(array('variables', 'presets'), array('default', 'blocks'), array('root_selector' => '.wp-container-9'));
            $out[] = $r;
          }
        }
        echo wp_json_encode($out);
    "#;
    let Some(out) = php(code, &docs) else { return };
    let theirs: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        theirs.as_array().map(Vec::len),
        Some(docs.as_array().unwrap().len() * 4)
    );
    assert!(
        theirs[0][0].as_str().is_some_and(|s| s.len() > 5000),
        "unexpectedly small stylesheet"
    );
    let ctx = ctx();
    let mut failures = Vec::new();
    let mut idx = 0;
    for (di, doc) in docs.as_array().unwrap().iter().enumerate() {
        for origin in ["theme", "custom", "default", "blocks"] {
            let t = rf_themejson::ThemeJson::new(&ctx, doc, origin);
            let opts = |f: fn(&mut rf_themejson::GetStylesheetOptions)| {
                let mut o = rf_themejson::GetStylesheetOptions::default();
                f(&mut o);
                o
            };
            let mine = json!([
                t.get_stylesheet(
                    &ctx,
                    &[
                        "variables",
                        "styles",
                        "presets",
                        "base-layout-styles",
                        "custom-css"
                    ],
                    None,
                    &opts(|o| o.include_block_style_variations = true)
                ),
                t.get_stylesheet(
                    &ctx,
                    &["variables", "styles", "presets"],
                    Some(&[origin]),
                    &opts(|o| {
                        o.scope = Some(".editor-styles-wrapper".into());
                        o.root_selector = Some("body".into());
                        o.base_layout_styles = true;
                    })
                ),
                t.get_stylesheet(
                    &ctx,
                    &["styles"],
                    None,
                    &opts(|o| o.skip_root_layout_styles = true)
                ),
                t.get_stylesheet(&ctx, &["base-layout-styles"], None, &Default::default()),
                t.get_settings(),
                t.get_data(),
                t.get_raw_data(),
                t.get_svg_filters(&ctx, &[origin]),
                rf_themejson::ThemeJson::resolve_variables(&ctx, t.clone()).get_raw_data(),
                rf_themejson::ThemeJson::remove_insecure_properties(&ctx, doc, origin),
                t.get_stylesheet(
                    &ctx,
                    &["styles"],
                    Some(&["custom"]),
                    &opts(|o| {
                        o.include_block_style_variations = true;
                        o.skip_root_layout_styles = true;
                        o.scope = Some(".is-style-x--1".into());
                    })
                ),
                t.get_stylesheet(
                    &ctx,
                    &["variables", "presets"],
                    Some(&["default", "blocks"]),
                    &opts(|o| o.root_selector = Some(".wp-container-9".into()))
                ),
            ]);
            for j in 0..mine.as_array().unwrap().len() {
                let m = norm(&serde_json::to_string(&to_php_json(&mine[j])).unwrap());
                let tt = norm(&serde_json::to_string(&theirs[idx][j]).unwrap());
                if m != tt {
                    failures.push(format!(
                        "doc {di} origin {origin} part {j}: {}",
                        first_diff(&m, &tt)
                    ));
                }
            }
            idx += 1;
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

fn helper_strings() -> Vec<String> {
    let mut v: Vec<String> = [
        "fooBar",
        "FooBar",
        "foo-bar",
        "foo_bar",
        "foo bar",
        "fooBAR",
        "XMLHttpRequest",
        "line-height",
        "Spacing",
        "h1Size",
        "size2X",
        "2xl",
        "a1b2",
        "camelCase123Word",
        "ÄpfelBaum",
        "--x",
        "a--b",
        "a__b",
        "already-kebab-case",
        "Outer",
        "font_size_Large",
        "",
        "x.y",
        "a/b",
        "ABC",
        "aBC",
        "abcD",
        "a1B",
        "x-1-y",
        "with space and CAPS",
        "émoji😀Text",
        "12px",
        "1.5",
        "UPPER_CASE",
        "color: red",
        "color: red; background: url(javascript:alert(1))",
        "background-image: url(\"https://x.test/a.png\")",
        "background: url(data:image/png;base64,AAA)",
        "width: calc(100% - 2px)",
        "grid-template-columns: repeat(2, minmax(0, 1fr))",
        "color: var(--wp--preset--color--x)",
        "margin: 0 auto",
        "display: none",
        "position: fixed",
        "font-family: \"Inter\", sans-serif",
        "content: 'x'",
        "foo: bar",
        "color: expression(alert(1))",
        "color: red\\",
        "color: re/*x*/d",
        "aspect-ratio: 16/9",
        "min-height: 100vh",
        "box-shadow: 0 0 0 1px rgba(0,0,0,.2)",
        "background-image: linear-gradient(red, blue)",
        "background-image: url(x.png), url(y.png)",
        "clip-path: inset(0)",
        "object-position: 50% 50%",
        "border-radius: var(--x, 2px)",
        "text-decoration: underline wavy",
        "flex: 1 1 0%",
        "--custom-prop: 3px",
        "--wp--style--block-gap: 1rem",
        "COLOR: RED",
        "color:red;;padding:1px",
        "  padding :  2px  ",
        "background: url( 'javascript:x' )",
        "behavior: url(x.htc)",
        "transition: all 1s",
        "column-count: 2",
        "writing-mode: vertical-rl",
        "filter: url(#x)",
        "background: url(x.png) no-repeat; color: red",
        "javascript:alert(1)",
        "http://example.com/a b",
        "https://ex.test/?a=1&b=2",
        "//cdn.test/x.png",
        "mailto:a@b.c",
        "data:text/html,x",
        "ftp://x",
        "file:./assets/a.png",
        "a.png",
        "/abs/path.woff2",
        "https://[::1]:8080/x",
        "http://例え.jp/パス",
        "HTTP://X.TEST",
        " https://x.test/ ",
        "https://x.test/%zz",
        "a.webp",
        "b.svg",
        "c.mp4",
        "d.js",
        "e.html",
        "f.exe",
        "G.JPG",
        "x.tar.gz",
        "y.7z",
        "z.docx",
        "w.ttf",
        "v.otf",
        "u.avif",
        "t.heic",
        "s.png?x=1",
        "file:./assets/images/x.jpeg",
        "https://[2001:db8::1]/a?b=[c]",
        "http://user:pa ss@x.test/",
        "javascript&#58;alert(1)",
        "java\tscript:x",
        "https://x.test/a%0d%0ab",
        "x.php",
        "x.php?y",
        "https://x.test/\"onload=",
        "irc://x",
        "https://x.test/a.woff2?ver=1#h",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    v.push("a\u{0}b".into());
    v
}

#[test]
fn helper_functions_match_php() {
    let inputs = Value::Array(helper_strings().into_iter().map(Value::String).collect());
    let code = r#"
        $out = array();
        foreach ($in as $s) {
          $out[] = array(_wp_to_kebab_case($s), sanitize_key($s), sanitize_html_class($s, 'fb'), sanitize_title($s), safecss_filter_attr($s),
            wp_kses_bad_protocol($s, wp_allowed_protocols()), sanitize_url($s), wp_check_filetype($s)['type'], wp_strip_all_tags($s));
        }
        echo wp_json_encode($out);
    "#;
    let Some(out) = php(code, &inputs) else {
        return;
    };
    let theirs: Value = serde_json::from_str(&out).unwrap();
    let ctx = ctx();
    use rf_themejson::{kses, util};
    let mut failures = Vec::new();
    for (i, s) in inputs.as_array().unwrap().iter().enumerate() {
        let s = s.as_str().unwrap();
        let mine = json!([
            util::wp_to_kebab_case(s),
            util::sanitize_key(Some(&ctx), s),
            util::sanitize_html_class(Some(&ctx), s, "fb"),
            util::sanitize_title(s),
            kses::safecss_filter_attr(Some(&ctx), s),
            kses::wp_kses_bad_protocol(s, &kses::wp_allowed_protocols(Some(&ctx))),
            util::sanitize_url(Some(&ctx), s),
            util::wp_check_filetype_type(s),
            util::wp_strip_all_tags(s, false),
        ]);
        let names = [
            "kebab",
            "sanitize_key",
            "sanitize_html_class",
            "sanitize_title",
            "safecss",
            "bad_protocol",
            "sanitize_url",
            "filetype",
            "strip_tags",
        ];
        for (j, name) in names.iter().enumerate() {
            if mine[j] != theirs[i][j] {
                failures.push(format!(
                    "{name}({s:?}): rust {} php {}",
                    mine[j], theirs[i][j]
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn wp_parse_url_matches_php() {
    let urls = json!([
        "https://[2001:db8::1]/a?b=[c]",
        "http://user:pass@host.test:8080/p?q#f",
        "//cdn.test/x",
        "/rel/path",
        "mailto:a@b.c",
        "x.test:80/a",
        "http://x.test:abc/",
        "http://x.test:99999/",
        "http:///x",
        "https://u@h/",
        "https://h:/",
        "ftp://[::1]:21",
        "a.png",
        "?q=1",
        "http://[::1",
        "https://x.test/a@b",
        "h://u:p:q@h:1"
    ]);
    let Some(out) = php(
        "echo wp_json_encode(array_map(function($u){ $p = wp_parse_url($u); if (false === $p) return false; \
         return array_intersect_key($p, array_flip(array('scheme','user','pass','host','port'))); }, $in));",
        &urls,
    ) else {
        return;
    };
    let theirs: Value = serde_json::from_str(&out).unwrap();
    for (i, u) in urls.as_array().unwrap().iter().enumerate() {
        let mine = match rf_themejson::util::wp_parse_url(u.as_str().unwrap()) {
            None => json!(false),
            Some(p) => {
                let mut m = rf_core::Map::new();
                for (k, v) in [
                    ("scheme", &p.scheme),
                    ("user", &p.user),
                    ("pass", &p.pass),
                    ("host", &p.host),
                ] {
                    if let Some(v) = v {
                        m.insert(k.into(), json!(v));
                    }
                }
                if let Some(port) = p.port {
                    m.insert("port".into(), json!(port));
                }
                if m.is_empty() {
                    json!([])
                } else {
                    Value::Object(m)
                }
            }
        };
        // Compare as sorted maps (PHP key order follows the URL).
        let sort = |v: &Value| -> String {
            match v {
                Value::Object(m) => {
                    let mut k: Vec<_> = m.iter().map(|(k, v)| format!("{k}={v}")).collect();
                    k.sort();
                    k.join(",")
                }
                other => other.to_string(),
            }
        };
        assert_eq!(sort(&mine), sort(&theirs[i]), "{u}");
    }
}

/// Responsive (viewport breakpoint) styles everywhere the schema allows them, including
/// inside block style variations and nested blocks, plus invalid keys that must be dropped.
#[test]
fn responsive_sanitize_and_css_match_php() {
    let st = json!({"color": {"text": "red", "bogus": 1}, "typography": {"fontSize": "1rem"}, "spacing": {"padding": "1px"}, "nope": {"x": 1},
        "elements": {"link": {"color": {"text": "blue"}}}});
    let mut docs = Vec::new();
    for viewport in [
        Value::Null,
        json!({"mobile": "600px", "tablet": "1000px"}),
        json!({"mobile": "40em"}),
        json!({"tablet": "bad;"}),
        json!({"x": "1px"}),
    ] {
        let mut settings = json!({"color": {"palette": [{"slug": "a", "name": "A", "color": "#000"}]}, "blocks": {"core/group": {"viewport": {"mobile": "1px"}, "color": {"text": true}}}});
        if !viewport.is_null() {
            settings["viewport"] = viewport.clone();
        }
        docs.push(json!({"version": 3, "settings": settings,
            "styles": {"@mobile": st, "@tablet": st, "@desktop": st,
                "elements": {"link": {"@mobile": st, ":hover": {"@tablet": st, "color": {"text": "green"}}}, "button": {"@tablet": st}},
                "blocks": {
                    "core/group": {"@mobile": st, "@tablet": {"elements": {"h1": st, "link": {":hover": st}}, "blocks": {"core/paragraph": st}},
                        "elements": {"heading": {"@mobile": st}},
                        "variations": {"section-1": {"@mobile": st, "blocks": {"core/button": {"variations": {"outline": st}, "@tablet": st}},
                            "@tablet": {"blocks": {"core/heading": st, "core/group": {"variations": {"section-1": st}}}, "elements": {"link": st}}},
                            "unknown-variation": st}},
                    "core/button": {":hover": {"@mobile": st}, "@mobile": {":hover": st, ":focus": st, "-current": st},
                        "variations": {"outline": {":hover": st, "@tablet": {":active": st, "blocks": {"core/group": {"variations": {"section-1": st}}}}}}},
                    "core/navigation-link": {"-current": {":hover": st, "@mobile": st}, "@tablet": {"-current": st}},
                    "core/list": {"variations": {"checkmark-list": {"@mobile": st}}}
                },
                "variations": {"section-1": {"@mobile": st, "color": {"text": "pink"}}}}}));
    }
    let docs = Value::Array(docs);
    let code = r#"
        register_block_style('core/group', array('name' => 'section-1', 'label' => 'S1'));
        $out = array();
        foreach ($in as $doc) {
          $t = new WP_Theme_JSON($doc, 'theme');
          $out[] = array($t->get_raw_data(), $t->get_stylesheet(array('variables', 'styles', 'presets'), null, array('include_block_style_variations' => true)));
        }
        echo wp_json_encode($out);
    "#;
    let Some(out) = php(code, &docs) else { return };
    let theirs: Value = serde_json::from_str(&out).unwrap();
    let ctx = ctx();
    register_block_style(&ctx, "core/group", style_props("section-1", "S1"));
    let mut failures = Vec::new();
    for (i, doc) in docs.as_array().unwrap().iter().enumerate() {
        let t = rf_themejson::ThemeJson::new(&ctx, doc, "theme");
        let opts = rf_themejson::GetStylesheetOptions {
            include_block_style_variations: true,
            ..Default::default()
        };
        let mine = json!([
            t.get_raw_data(),
            t.get_stylesheet(&ctx, &["variables", "styles", "presets"], None, &opts)
        ]);
        for j in 0..2 {
            let m = norm(&serde_json::to_string(&to_php_json(&mine[j])).unwrap());
            let tt = norm(&serde_json::to_string(&theirs[i][j]).unwrap());
            if m != tt {
                failures.push(format!("doc {i} part {j}: {}", first_diff(&m, &tt)));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn block_css_selectors_match_php() {
    let targets = json!([
        "root",
        "color",
        "color.text",
        "typography",
        "typography.fontSize",
        "typography.writingMode",
        "filter",
        "filter.duotone",
        "border",
        "border.radius",
        "spacing",
        "spacing.padding",
        "spacing.blockGap",
        "dimensions",
        "dimensions.aspectRatio",
        "background",
        "shadow",
        "nonexistent",
        "nonexistent.sub",
        "root.x",
        "0",
        "",
        "color.background.x"
    ]);
    let Some(out) = php(
        "$r = array(); foreach (WP_Block_Type_Registry::get_instance()->get_all_registered() as $name => $bt) { if (!str_starts_with($name, 'core/')) continue; \
         foreach ($in as $t) { $r[] = array($name, $t, wp_get_block_css_selector($bt, $t, false), wp_get_block_css_selector($bt, $t, true)); } } echo wp_json_encode($r);",
        &targets,
    ) else {
        return;
    };
    let theirs: Value = serde_json::from_str(&out).unwrap();
    let ctx = ctx();
    let types = rf_themejson::blocks::block_types(&ctx);
    let mut failures = Vec::new();
    let mut checked = 0;
    for row in theirs.as_array().unwrap() {
        let name = row[0].as_str().unwrap();
        let target = row[1].as_str().unwrap();
        let Some(bt) = types.get(name) else {
            failures.push(format!("{name}: not registered in rust"));
            continue;
        };
        for (fallback, col) in [(false, 2), (true, 3)] {
            let mine = rf_themejson::blocks::wp_get_block_css_selector(bt, target, fallback)
                .map(Value::String)
                .unwrap_or(Value::Null);
            if mine != row[col] {
                failures.push(format!(
                    "{name} {target:?} fallback={fallback}: rust {mine} php {}",
                    row[col]
                ));
            }
            checked += 1;
        }
    }
    assert!(checked > 1000);
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn float_formatting_and_rounding_match_php() {
    let mut vals: Vec<f64> = vec![
        1.0 / 3.0,
        2.0 / 3.0,
        1e20,
        1e15,
        1e14,
        123456789012345.67,
        0.1 + 0.2,
        1e-5,
        0.0001,
        0.00012345,
        -0.0,
        -2.5,
        2.5,
        0.285,
        1.005,
        1.255,
        1.45,
        -1.45,
        5.055,
        0.5,
        1.5,
        2.675,
        1234.5678,
        99.995,
        0.9999999999999999,
        16.0 * 1.2,
        0.75 * 13.0,
        1.0 - 0.075 * 32f64.log2(),
        100.0 * ((32.0 - 20.0) / (1340.0 - 320.0)),
        0.6,
        1.2e-10,
        3.0e300,
        -7.0,
        18.0 / 16.0,
        0.625,
        1.15,
        4.35,
        8.345,
        1.0000000000000002,
    ];
    for i in 1..60 {
        vals.push(i as f64 * 0.137);
        vals.push(1.0 / i as f64);
        vals.push((i as f64).sqrt() * 10.0);
    }
    let input = json!(vals);
    let Some(out) = php(
        "$r = array(); foreach ($in as $v) { $v = (float) $v; $r[] = array((string) $v, (string) round($v, 3), (string) round($v, 2), (string) round($v, 0)); } echo wp_json_encode($r);",
        &input,
    ) else {
        return;
    };
    let theirs: Value = serde_json::from_str(&out).unwrap();
    use rf_themejson::arr::{php_float_to_string as s, php_round as r};
    let mut failures = Vec::new();
    for (i, v) in vals.iter().enumerate() {
        let mine = json!([s(*v), s(r(*v, 3)), s(r(*v, 2)), s(r(*v, 0))]);
        if mine != theirs[i] {
            failures.push(format!("{v:?}: rust {mine} php {}", theirs[i]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn font_face_printing_matches_php() {
    let fonts = json!([
        [
            {"font-family": "Inter", "src": ["https://x.test/inter.woff2", "https://x.test/inter.ttf"], "font-weight": "300 900", "font-style": "normal",
             "font-display": "swap", "unicode-range": "U+0000-00FF", "font-feature-settings": "\"liga\" 1", "font-stretch": "condensed"},
            {"font-family": "Inter", "src": "https://x.test/inter-italic.woff", "font-style": "italic", "font-display": "bogus"},
            {"font-family": "Inter", "src": ["data:font/woff2;base64,AAAA"], "font-weight": 400},
            {"font-family": "Inter", "src": [], "font-weight": "400"},
            {"font-family": "", "src": ["https://x.test/a.woff2"]},
            {"src": ["https://x.test/a.woff2"]},
            {"font-family": "Inter", "src": ["https://x.test/a.otf", "https://x.test/b.eot", "https://x.test/c.svg", "https://x.test/d.unknown"],
             "ascent-override": "90%", "descent-override": "10%", "line-gap-override": "0%", "size-adjust": "105%", "font-variation-settings": "'wght' 400",
             "bogus-prop": "x"}
        ],
        [
            {"font-family": "\"Noto Serif\", serif", "src": ["https://x.test/noto.woff2"], "font-weight": "100"},
            {"font-family": "Has 'quote'", "src": ["https://x.test/q.woff2"]},
            {"font-family": "Bad;Name{}", "src": ["https://x.test/q.woff2"], "font-weight": "bold</style><script>"}
        ],
        []
    ]);
    let Some(out) = php(
        "ob_start(); wp_print_font_faces($in); echo ob_get_clean();",
        &fonts,
    ) else {
        return;
    };
    let ctx = ctx();
    let parsed: Vec<Vec<rf_themejson::fonts::FontFace>> = fonts
        .as_array()
        .unwrap()
        .iter()
        .map(|fam| {
            fam.as_array()
                .unwrap()
                .iter()
                .map(|f| f.as_object().unwrap().clone())
                .collect()
        })
        .collect();
    let mine = rf_themejson::fonts::wp_print_font_faces(&ctx, Some(&parsed));
    assert!(out.matches("@font-face").count() >= 4, "{out}");
    assert!(mine == out, "{}", first_diff(&mine, &out));
}

/// Rules stored in a named context by `wp_style_engine_get_styles()` and printed with
/// `wp_style_engine_get_stylesheet_from_context()`.
#[test]
fn style_engine_context_store_matches_php() {
    let calls = json!([
        [{"color": {"text": "red"}, "spacing": {"padding": "1px"}}, {"context": "block-supports", "selector": ".a"}],
        [{"color": {"text": "red"}, "spacing": {"padding": "1px"}}, {"context": "block-supports", "selector": ".b"}],
        [{"typography": {"fontSize": "2rem"}}, {"context": "block-supports", "selector": ".a"}],
        [{"border": {"width": "1px"}}, {"context": "other", "selector": ".c"}],
        [{"color": {"background": "var:preset|color|x"}}, {"context": "block-supports", "selector": ".d > .e"}],
        [{"color": {"text": "blue"}}, {"context": "block-supports"}]
    ]);
    let Some(out) = php(
        "foreach ($in as $c) { wp_style_engine_get_styles($c[0], $c[1]); } \
         echo wp_json_encode(array(wp_style_engine_get_stylesheet_from_context('block-supports'), \
           wp_style_engine_get_stylesheet_from_context('block-supports', array('optimize' => true)), \
           wp_style_engine_get_stylesheet_from_context('block-supports', array('prettify' => true)), \
           wp_style_engine_get_stylesheet_from_context('other', array('optimize' => true, 'prettify' => true)), \
           wp_style_engine_get_stylesheet_from_context('missing')));",
        &calls,
    ) else {
        return;
    };
    use rf_themejson::style_engine::{self, StylesheetOptions};
    let ctx = ctx();
    for c in calls.as_array().unwrap() {
        style_engine::wp_style_engine_get_styles_value(&ctx, &c[0], &c[1]);
    }
    let o = |optimize: bool, prettify: Option<bool>| StylesheetOptions {
        context: None,
        optimize,
        prettify,
    };
    let mine = json!([
        style_engine::wp_style_engine_get_stylesheet_from_context(
            &ctx,
            "block-supports",
            &o(false, None)
        ),
        style_engine::wp_style_engine_get_stylesheet_from_context(
            &ctx,
            "block-supports",
            &o(true, None)
        ),
        style_engine::wp_style_engine_get_stylesheet_from_context(
            &ctx,
            "block-supports",
            &o(false, Some(true))
        ),
        style_engine::wp_style_engine_get_stylesheet_from_context(
            &ctx,
            "other",
            &o(true, Some(true))
        ),
        style_engine::wp_style_engine_get_stylesheet_from_context(&ctx, "missing", &o(false, None)),
    ]);
    let theirs: Value = serde_json::from_str(&out).unwrap();
    assert!(theirs[0].as_str().is_some_and(|s| s.contains(".a")));
    assert_eq!(mine, theirs);
}

/// theme.json strings are translated through `theme-i18n.json` and the
/// `gettext_with_context` filters (core data in the `default` domain, theme data and style
/// variations in the theme's text domain).
#[test]
fn theme_json_translation_matches_php() {
    let Some(out) = php(
        "add_filter('gettext_with_context', function($t, $text, $c, $d) { return \"[$d|$c]\" . $t; }, 10, 4); \
         add_filter('gettext_with_context_twentytwentyfive', function($t) { return $t . '!'; }); wp_clean_theme_json_cache(); \
         echo wp_json_encode(array(wp_get_global_settings(), WP_Theme_JSON_Resolver::get_style_variations(), WP_Theme_JSON_Resolver::get_style_variations('block')));",
        &Value::Null,
    ) else {
        return;
    };
    let ctx = ctx();
    rf_core::hooks::add_filter(&ctx, "gettext_with_context", "t", 10, |_c, v, args| {
        let s = |i: usize| {
            args.get(i)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        json!(format!("[{}|{}]{}", s(2), s(1), v.as_str().unwrap_or("")))
    });
    rf_core::hooks::add_filter(
        &ctx,
        "gettext_with_context_twentytwentyfive",
        "t",
        10,
        |_c, v, _| json!(format!("{}!", v.as_str().unwrap_or(""))),
    );
    rf_themejson::global_styles::wp_clean_theme_json_cache(&ctx);
    let mine = json!([
        rf_themejson::wp_get_global_settings(&ctx, &[], &Default::default()),
        rf_themejson::resolver::get_style_variations(&ctx, "theme"),
        rf_themejson::resolver::get_style_variations(&ctx, "block"),
    ]);
    let theirs: Value = serde_json::from_str(&out).unwrap();
    assert!(
        out.contains("[default|Color name]"),
        "filter not applied in PHP"
    );
    for j in 0..3 {
        let m = norm(&serde_json::to_string(&to_php_json(&mine[j])).unwrap());
        let t = norm(&serde_json::to_string(&theirs[j]).unwrap());
        assert!(m == t, "part {j}: {}", first_diff(&m, &t));
    }
}

/// Runs PHP in the reference install as a *classic theme*: `WP_DEVELOPMENT_MODE` is `theme`
/// (no static caches) and a pre-initialised `theme_file_path` filter hides the active
/// theme's theme.json and block templates before WordPress loads.
fn php_classic(code: &str, input: &Value) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        return None;
    }
    let dir = std::env::temp_dir().join(format!(
        "rf-themejson-classic-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let input_file = dir.join("in.json");
    std::fs::write(&input_file, serde_json::to_string(input).unwrap()).unwrap();
    let script = format!(
        r#"<?php
$_SERVER["HTTP_HOST"] = "127.0.0.1:8082"; $_SERVER["REQUEST_URI"] = "/"; $_SERVER["SERVER_NAME"] = "127.0.0.1";
define("WP_USE_THEMES", false);
define("WP_DEVELOPMENT_MODE", "theme");
function rf_classic_path($p, $f) {{ return in_array($f, array("theme.json", "templates/index.html", "block-templates/index.html"), true) ? "/nonexistent/" . $f : $p; }}
$GLOBALS["wp_filter"] = array("theme_file_path" => array(10 => array("rf" => array("function" => "rf_classic_path", "accepted_args" => 2))));
require "/var/www/wprust/reference/wp-eval/wp-load.php";
$in = json_decode(file_get_contents({input:?}), true);
{code}
"#,
        input = input_file.to_string_lossy()
    );
    let script_file = dir.join("run.php");
    std::fs::write(&script_file, script).unwrap();
    let out = Command::new("php")
        .arg("-d")
        .arg("display_errors=stderr")
        .arg(&script_file)
        .output()
        .ok();
    let _ = std::fs::remove_dir_all(&dir);
    let out = out?;
    if !out.status.success() {
        panic!("php failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A classic theme (no theme.json, no block templates): theme supports become theme.json
/// settings, default presets are disabled when custom ones are registered, and the global
/// stylesheet includes the base layout styles.
#[test]
fn classic_theme_matches_php() {
    let support_sets = json!([
        [],
        [
            ["editor-color-palette", [[{"name": "Strong magenta", "slug": "strong-magenta", "color": "#a156b4"}]]],
            ["editor-font-sizes", [[{"name": "Small", "size": 12, "slug": "small"}, {"name": "Huge", "size": "3.5rem", "slug": "huge"}]]],
            ["editor-gradient-presets", [[{"name": "Vivid", "gradient": "linear-gradient(135deg,rgba(6,147,227,1) 0%,rgb(155,81,224) 100%)", "slug": "vivid"}]]],
            ["editor-spacing-sizes", [[{"name": "Tiny", "size": "4px", "slug": "10"}]]],
            ["custom-line-height", null], ["custom-spacing", null], ["custom-units", ["rem", "em"]], ["link-color", null], ["border", null],
            ["appearance-tools", null], ["disable-custom-font-sizes", null]
        ],
        [["editor-color-palette", [[{"name": "A", "slug": "a", "color": "#000"}]]], ["default-color-palette", null], ["disable-layout-styles", null]]
    ]);
    let code = "foreach ($in as $s) { if ($s[1] === null) { add_theme_support($s[0]); } else { add_theme_support($s[0], ...$s[1]); } } \
        $tree = WP_Theme_JSON_Resolver::get_merged_data(); $blocks = array(); \
        foreach ($tree->get_styles_block_nodes() as $node) { $blocks[] = $tree->get_styles_for_block($node); } \
        echo wp_json_encode(array(wp_is_block_theme(), wp_theme_has_theme_json(), wp_get_global_stylesheet(), wp_get_global_settings(), \
          WP_Theme_JSON_Resolver::get_theme_data()->get_raw_data(), implode(\"\\n\", $blocks)));";
    for supports in support_sets.as_array().unwrap() {
        let Some(out) = php_classic(code, supports) else {
            return;
        };
        let theirs: Value = serde_json::from_str(&out).unwrap();
        let ctx = ctx();
        rf_themejson::theme_env::update_theme_env(&ctx, |env| {
            // _add_default_theme_supports() only runs for block themes.
            for f in [
                "post-thumbnails",
                "responsive-embeds",
                "editor-styles",
                "html5",
                "automatic-feed-links",
            ] {
                env.remove_theme_support(f);
            }
            for s in supports.as_array().unwrap() {
                env.add_theme_support(s[0].as_str().unwrap(), s[1].as_array().cloned());
            }
        });
        rf_core::hooks::add_filter(
            &ctx,
            "theme_file_path",
            "classic",
            10,
            |_c, p, args| match args.first().and_then(Value::as_str) {
                Some(
                    f @ ("theme.json" | "templates/index.html" | "block-templates/index.html"),
                ) => json!(format!("/nonexistent/{f}")),
                _ => p,
            },
        );
        rf_themejson::global_styles::wp_clean_theme_json_cache(&ctx);
        let tree = rf_themejson::resolver::get_merged_data(&ctx, "custom");
        let blocks: Vec<String> = tree
            .get_styles_block_nodes(&ctx)
            .iter()
            .map(|n| tree.get_styles_for_block(&ctx, n))
            .collect();
        let mine = json!([
            rf_themejson::theme_env::wp_is_block_theme(&ctx),
            rf_themejson::theme_env::wp_theme_has_theme_json(&ctx),
            rf_themejson::wp_get_global_stylesheet(&ctx, &[]),
            rf_themejson::wp_get_global_settings(&ctx, &[], &Default::default()),
            rf_themejson::resolver::get_theme_data(&ctx, true).get_raw_data(),
            blocks.join("\n"),
        ]);
        for j in 0..6 {
            let m = norm(&serde_json::to_string(&to_php_json(&mine[j])).unwrap());
            let t = norm(&serde_json::to_string(&theirs[j]).unwrap());
            assert!(
                m == t,
                "supports {supports}: part {j}: {}",
                first_diff(&m, &t)
            );
        }
    }
}

/// Block style variations registered with `style_data` (plugin API) end up in the theme
/// origin (their CSS is rendered per block instance, not in the global stylesheet).
#[test]
fn registered_block_style_data_matches_php() {
    let styles = json!([
        ["core/group", {"name": "fancy", "label": "Fancy", "style_data": {"color": {"background": "red", "text": "var:preset|color|base"},
            "elements": {"link": {"color": {"text": "yellow"}, ":hover": {"color": {"text": "orange"}}}},
            "blocks": {"core/heading": {"typography": {"fontSize": "3rem"}}}, "spacing": {"blockGap": "4px", "padding": "1rem"}}}],
        ["core/button", {"name": "pill", "label": "Pill", "style_data": {"border": {"radius": "99px"}}}],
        ["core/columns", {"name": "plain", "label": "Plain"}]
    ]);
    let code = "foreach ($in as $s) { register_block_style($s[0], $s[1]); } wp_clean_theme_json_cache(); \
        $tree = WP_Theme_JSON_Resolver::get_merged_data(); $blocks = array(); \
        foreach ($tree->get_styles_block_nodes() as $node) { $blocks[] = $tree->get_styles_for_block($node); } \
        echo wp_json_encode(array(wp_get_global_stylesheet(), implode(\"\\n\", $blocks), WP_Theme_JSON_Resolver::get_theme_data()->get_raw_data()));";
    let Some(out) = php(code, &styles) else {
        return;
    };
    let theirs: Value = serde_json::from_str(&out).unwrap();
    let ctx = ctx();
    for s in styles.as_array().unwrap() {
        register_block_style(&ctx, s[0].as_str().unwrap(), s[1].clone());
    }
    rf_themejson::global_styles::wp_clean_theme_json_cache(&ctx);
    let tree = rf_themejson::resolver::get_merged_data(&ctx, "custom");
    let blocks: Vec<String> = tree
        .get_styles_block_nodes(&ctx)
        .iter()
        .map(|n| tree.get_styles_for_block(&ctx, n))
        .collect();
    let mine = json!([
        rf_themejson::wp_get_global_stylesheet(&ctx, &[]),
        blocks.join("\n"),
        rf_themejson::resolver::get_theme_data(&ctx, true).get_raw_data()
    ]);
    assert!(theirs[2]["styles"]["blocks"]["core/group"]["variations"]["fancy"].is_object());
    for j in 0..3 {
        let m = norm(&serde_json::to_string(&to_php_json(&mine[j])).unwrap());
        let t = norm(&serde_json::to_string(&theirs[j]).unwrap());
        assert!(m == t, "part {j}: {}", first_diff(&m, &t));
    }
}
