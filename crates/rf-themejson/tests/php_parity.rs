//! Live comparisons against the PHP reference (`/var/www/wprust/reference/wp-php`, database
//! `wp_eval`, theme twentytwentyfive). Tests are skipped when the tool is unavailable.

use rf_core::{Ctx, Value, json};
use rf_themejson::arr::to_php_json;
use rf_themejson::blocks::{register_block_style, style_props};
use rf_themejson::style_engine::{self, CssRuleInput, StylesheetOptions};
use rf_themejson::theme_env::{ThemeEnv, set_theme_env};
use rf_themejson::theme_json::css::GetStylesheetOptions;
use rf_themejson::{GlobalContext, ThemeJson, fonts, global_styles, resolver};
use std::process::Command;
use std::sync::Arc;

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

/// Runs PHP in the reference install; `input` is available as `$in` (decoded JSON).
fn php(code: &str, input: &Value) -> Option<String> {
    if !std::path::Path::new(WP_PHP).exists() {
        eprintln!("skipping: {WP_PHP} not available");
        return None;
    }
    let full = format!("$in = json_decode(getenv('RF_IN'), true); {code}");
    let out = Command::new(WP_PHP)
        .arg(full)
        .env("RF_IN", serde_json::to_string(input).unwrap())
        .output()
        .ok()?;
    if !out.status.success() {
        panic!("php failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn norm(s: &str) -> String {
    s.replace("127.0.0.1:8082", "HOST")
        .replace("127.0.0.1:8081", "HOST")
}

/// Re-serialises PHP JSON output (escaped slashes etc.) the way serde prints it.
fn reserialize(s: &str) -> String {
    let v: Value =
        serde_json::from_str(s).unwrap_or_else(|e| panic!("bad json from php ({e}): {s}"));
    norm(&serde_json::to_string(&v).unwrap())
}

fn ours(v: &Value) -> String {
    norm(&serde_json::to_string(&to_php_json(v)).unwrap())
}

fn app() -> Arc<rf_core::App> {
    static APP: std::sync::OnceLock<Arc<rf_core::App>> = std::sync::OnceLock::new();
    APP.get_or_init(|| {
        let mut b = rf_core::testing::test_builder("rf_test_themejson_parity");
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

#[test]
fn style_engine_get_styles_matches_php() {
    let cases = json!([
        [{"color": {"text": "var:preset|color|vivid-red", "background": "#fff", "gradient": "var:preset|gradient|cool"}}, {}],
        [{"color": {"text": "var:preset|color|vivid-red"}}, {"convert_vars_to_classnames": true}],
        [{"typography": {"fontSize": "var:preset|font-size|large", "fontFamily": "var:preset|font-family|body", "lineHeight": "1.5",
            "textDecoration": "underline", "letterSpacing": "2px", "textTransform": "uppercase", "fontStyle": "italic", "fontWeight": "700",
            "writingMode": "vertical-rl", "textColumns": "2", "textIndent": "1em"}}, {"selector": ".x"}],
        [{"spacing": {"padding": {"top": "1px", "left": "var:preset|spacing|50"}, "margin": "2px"}}, {"selector": ".a, .b"}],
        [{"spacing": {"padding": "var:preset|spacing|30", "margin": {"top": "var:preset|spacing|20", "bottom": "0"}}}, {}],
        [{"border": {"radius": {"topLeft": "1px", "bottomRight": "2px"}, "color": "#000", "width": "1px", "style": "solid",
            "top": {"color": "var:preset|color|red", "width": "3px"}, "left": {"style": "dashed"}}}, {}],
        [{"border": {"radius": "5px", "color": "var:preset|color|primary"}}, {}],
        [{"dimensions": {"minHeight": "50vh", "aspectRatio": "16/9", "width": "10px", "height": "var:preset|dimension|small"}}, {}],
        [{"shadow": "var:preset|shadow|natural", "outline": {"color": "red", "width": "1px", "style": "solid", "offset": "2px"}}, {}],
        [{"background": {"backgroundImage": {"url": "https://example.com/a b.png"}, "backgroundSize": "cover", "backgroundPosition": "50% 50%",
            "backgroundRepeat": "no-repeat", "backgroundAttachment": "fixed"}}, {}],
        [{"background": {"backgroundImage": "url(x.png)", "gradient": "linear-gradient(red,blue)"}}, {}],
        [{"elements": {"link": {"color": {"text": "red"}}}, "color": {"text": "red"}}, {"context": "block-supports", "selector": ".c"}],
        [{}, {}],
        [{"typography": {"fontSize": 12}}, {}]
    ]);
    let Some(out) = php(
        "echo wp_json_encode(array_map(function($c){ return wp_style_engine_get_styles($c[0], $c[1]); }, $in));",
        &cases,
    ) else {
        return;
    };
    let ctx = ctx();
    let mut results = Vec::new();
    for c in cases.as_array().unwrap() {
        results.push(style_engine::wp_style_engine_get_styles_value(
            &ctx, &c[0], &c[1],
        ));
    }
    assert_eq!(ours(&Value::Array(results)), reserialize(&out));
}

#[test]
fn style_engine_stylesheet_matches_php() {
    let rules = json!([
        {"selector": ".a", "declarations": {"color": "red", "padding": "1px"}},
        {"selector": ".b", "declarations": {"color": "red", "padding": "1px"}},
        {"selector": ".a", "declarations": {"margin": "0"}},
        {"rules_group": "@media (min-width: 80rem)", "selector": ".c", "declarations": {"display": "none", "bad": "url(javascript:x)"}},
        {"selector": ".d", "declarations": {"font-size": "12px"}},
        {"selector": ".d", "declarations": {}}
    ]);
    for (optimize, prettify) in [(false, false), (true, false), (true, true), (false, true)] {
        let input = json!({"rules": rules, "optimize": optimize, "prettify": prettify});
        let Some(out) = php(
            "echo wp_style_engine_get_stylesheet_from_css_rules($in['rules'], array('optimize' => $in['optimize'], 'prettify' => $in['prettify']));",
            &input,
        ) else {
            return;
        };
        let ctx = ctx();
        let inputs: Vec<CssRuleInput> = rules
            .as_array()
            .unwrap()
            .iter()
            .filter_map(CssRuleInput::from_value)
            .collect();
        let css = style_engine::wp_style_engine_get_stylesheet_from_css_rules(
            &ctx,
            &inputs,
            &StylesheetOptions {
                context: None,
                optimize,
                prettify: Some(prettify),
            },
        );
        assert_eq!(css, out, "optimize={optimize} prettify={prettify}");
    }
}

fn sample_theme_json() -> Value {
    json!({
        "version": 3,
        "settings": {
            "appearanceTools": true,
            "color": {"palette": [{"slug": "x", "name": "X", "color": "#123456"}, {"slug": "Accent2", "name": "Accent 2", "color": "red"}],
                      "duotone": [{"slug": "d", "name": "D", "colors": ["#000", "#fff"]}]},
            "custom": {"fooBar": {"baz": 1, "qux/quux": "2px"}},
            "spacing": {"spacingScale": {"steps": 5, "mediumStep": 1.5, "unit": "rem", "operator": "*", "increment": 1.25}},
            "typography": {"fontSizes": [{"slug": "big", "size": "2rem", "name": "Big"}, {"slug": "tiny", "size": "10px", "fluid": false}]},
            "layout": {"contentSize": "600px", "wideSize": "900px"},
            "blocks": {"core/paragraph": {"color": {"palette": [{"slug": "p", "name": "P", "color": "#abcdef"}]}}}
        },
        "styles": {
            "color": {"text": "var:preset|color|x", "background": "#fff"},
            "spacing": {"blockGap": "1.5rem", "padding": {"top": "1px", "left": "2px"}},
            "css": "body{outline:0}",
            "typography": {"fontSize": "18px"},
            "elements": {
                "link": {"color": {"text": "red"}, ":hover": {"color": {"text": "blue"}}},
                "button": {"border": {"radius": "4px"}, ":focus": {"outline": {"width": "2px"}}},
                "h1": {"typography": {"fontSize": "3rem"}}
            },
            "blocks": {
                "core/button": {"color": {"background": "red"}, ":hover": {"color": {"background": "blue"}}, "css": "& .x{color:red}",
                    "variations": {"outline": {"color": {"text": "green"}, "border": {"width": "3px"}}}},
                "core/group": {"spacing": {"blockGap": "2rem"}, "elements": {"link": {"color": {"text": "purple"}}}},
                "core/paragraph": {"@mobile": {"typography": {"fontSize": "12px"}}, "typography": {"textIndent": "1em"}},
                "core/image": {"filter": {"duotone": "var:preset|duotone|d"}, "border": {"radius": "8px"}},
                "core/separator": {"color": {"background": "#ccc"}},
                "core/navigation-link": {"-current": {"color": {"text": "orange"}}},
                "core/columns": {"spacing": {"blockGap": {"top": "1em", "left": "2em"}}}
            }
        }
    })
}

#[test]
fn theme_json_stylesheet_matches_php() {
    let data = sample_theme_json();
    let ctx = ctx();
    let tj = ThemeJson::new(&ctx, &data, "theme");
    let types: &[&str] = &["variables", "styles", "presets", "custom-css"];
    let variants: Vec<(String, GetStylesheetOptions)> = vec![
        ("array()".into(), GetStylesheetOptions::default()),
        (
            "array('include_block_style_variations' => true)".into(),
            GetStylesheetOptions {
                include_block_style_variations: true,
                ..Default::default()
            },
        ),
        (
            "array('scope' => '.editor-styles-wrapper', 'root_selector' => '.root')".into(),
            GetStylesheetOptions {
                scope: Some(".editor-styles-wrapper".into()),
                root_selector: Some(".root".into()),
                ..Default::default()
            },
        ),
        (
            "array('skip_root_layout_styles' => true, 'base_layout_styles' => true)".into(),
            GetStylesheetOptions {
                skip_root_layout_styles: true,
                base_layout_styles: true,
                ..Default::default()
            },
        ),
    ];
    for (php_opts, opts) in variants {
        let code = format!(
            "$t = new WP_Theme_JSON($in, 'theme'); echo $t->get_stylesheet(array('variables','styles','presets','custom-css'), null, {php_opts});"
        );
        let Some(out) = php(&code, &data) else { return };
        let css = tj.get_stylesheet(&ctx, types, None, &opts);
        assert_eq!(norm(&css), norm(&out), "options {php_opts}");
    }
    // Raw data, settings and get_data().
    let Some(out) = php(
        "$t = new WP_Theme_JSON($in, 'theme'); echo wp_json_encode(array($t->get_raw_data(), $t->get_data(), $t->get_custom_css()));",
        &data,
    ) else {
        return;
    };
    let mine = json!([tj.get_raw_data(), tj.get_data(), tj.get_custom_css(&ctx)]);
    assert_eq!(ours(&mine), reserialize(&out));
}

#[test]
fn theme_json_merge_matches_php() {
    let ctx = ctx();
    let a = json!({"version": 2, "settings": {"color": {"palette": [{"slug": "a", "color": "#000", "name": "A"}]},
        "typography": {"fontSizes": [{"slug": "small", "size": "1px"}]}, "spacing": {"units": ["px"], "spacingScale": {"steps": 3}}}});
    let b = json!({"version": 3, "settings": {"color": {"palette": [{"slug": "b", "color": "#111", "name": "B"}], "defaultPalette": false},
        "spacing": {"units": ["rem"], "spacingSizes": [{"slug": "30", "size": "1rem", "name": "S"}]}},
        "styles": {"background": {"backgroundImage": {"url": "x.png"}}}});
    let input = json!([a, b]);
    let Some(out) = php(
        "$x = new WP_Theme_JSON($in[0], 'default'); $x->merge(new WP_Theme_JSON($in[1], 'theme')); $y = new WP_Theme_JSON($in[1], 'custom'); $x->merge($y); echo wp_json_encode($x->get_raw_data());",
        &input,
    ) else {
        return;
    };
    let mut x = ThemeJson::new(&ctx, &input[0], "default");
    x.merge(&ThemeJson::new(&ctx, &input[1], "theme"));
    x.merge(&ThemeJson::new(&ctx, &input[1], "custom"));
    assert_eq!(ours(x.get_raw_data()), reserialize(&out));
}

#[test]
fn remove_insecure_properties_matches_php() {
    let data = json!({
        "version": 3,
        "settings": {"color": {"palette": [{"slug": "ok", "name": "OK", "color": "#fff"}, {"slug": "bad", "name": "<b>bad</b>", "color": "#000"},
            {"slug": "evil", "name": "Evil", "color": "url(javascript:alert(1))"}]}, "lightbox": {"enabled": "yes", "allowEditing": false},
            "typography": {"fontSizes": [{"slug": "s", "name": "S", "size": "12px"}]}},
        "styles": {"color": {"text": "red; background: url(javascript:x)", "background": "blue"}, "css": "body{x:y}",
            "spacing": {"blockGap": "1px", "padding": {"top": "1px"}},
            "elements": {"link": {"color": {"text": "green"}, ":hover": {"color": {"text": "expression(alert(1))"}}}},
            "blocks": {"core/group": {"color": {"text": "red"}, "variations": {"x": {"color": {"text": "red"}}}},
                "core/button": {"@tablet": {"color": {"text": "pink"}, ":hover": {"color": {"text": "teal"}}}}}}
    });
    let Some(out) = php(
        "echo wp_json_encode(WP_Theme_JSON::remove_insecure_properties($in, 'custom'));",
        &data,
    ) else {
        return;
    };
    let ctx = ctx();
    let mine = ThemeJson::remove_insecure_properties(&ctx, &data, "custom");
    assert_eq!(ours(&mine), reserialize(&out));
}

#[test]
fn global_styles_and_variations_match_php() {
    let Some(out) = php(
        "echo wp_json_encode(array(wp_get_global_styles(), wp_get_global_styles(array('color'), array('block_name' => 'core/button')), \
         wp_get_global_styles(array(), array('transforms' => array('resolve-variables'))), wp_get_global_settings(array('color','palette'), array('origin' => 'base')), \
         WP_Theme_JSON_Resolver::get_style_variations(), WP_Theme_JSON_Resolver::get_style_variations('block'), \
         wp_get_theme_data_template_parts(), wp_get_theme_data_custom_templates(), wp_get_theme_directory_pattern_slugs()));",
        &Value::Null,
    ) else {
        return;
    };
    let ctx = ctx();
    let parts: rf_core::Map<String, Value> = global_styles::wp_get_theme_data_template_parts(&ctx)
        .into_iter()
        .collect();
    let templates: rf_core::Map<String, Value> =
        global_styles::wp_get_theme_data_custom_templates(&ctx)
            .into_iter()
            .collect();
    let mine = json!([
        global_styles::wp_get_global_styles(&ctx, &[], &GlobalContext::default()),
        global_styles::wp_get_global_styles(
            &ctx,
            &["color"],
            &GlobalContext {
                block_name: Some("core/button".into()),
                ..Default::default()
            }
        ),
        global_styles::wp_get_global_styles(
            &ctx,
            &[],
            &GlobalContext {
                transforms: vec!["resolve-variables".into()],
                ..Default::default()
            }
        ),
        global_styles::wp_get_global_settings(
            &ctx,
            &["color", "palette"],
            &GlobalContext {
                origin: Some("base".into()),
                ..Default::default()
            }
        ),
        resolver::get_style_variations(&ctx, "theme"),
        resolver::get_style_variations(&ctx, "block"),
        parts,
        templates,
        global_styles::wp_get_theme_directory_pattern_slugs(&ctx),
    ]);
    let theirs = reserialize(&out);
    let mine = ours(&mine);
    let tv: Value = serde_json::from_str(&theirs).unwrap();
    let mv: Value = serde_json::from_str(&mine).unwrap();
    for i in 0..tv.as_array().unwrap().len() {
        assert_eq!(
            serde_json::to_string(&mv[i]).unwrap(),
            serde_json::to_string(&tv[i]).unwrap(),
            "item {i}"
        );
    }
}

#[test]
fn font_faces_match_php() {
    let Some(out) = php(
        "wp_print_font_faces(); echo '----'; wp_print_font_faces_from_style_variations();",
        &Value::Null,
    ) else {
        return;
    };
    let ctx = ctx();
    let mine = format!(
        "{}----{}",
        fonts::wp_print_font_faces(&ctx, None),
        fonts::wp_print_font_faces_from_style_variations(&ctx)
    );
    assert_eq!(norm(&mine), norm(&out));
}

#[test]
fn blocks_custom_css_and_svg_filters_match_php() {
    let input = json!([
        [
            "color:red;&:hover{color:blue}& > p::before{content:'x'}&.y{a:b}",
            ".wp-block-x, .wp-block-y"
        ],
        ["", ".a"]
    ]);
    let Some(out) = php(
        "echo wp_json_encode(array_map(function($c){ return WP_Theme_JSON::process_blocks_custom_css($c[0], $c[1]); }, $in)); \
         echo '|'; $t = new WP_Theme_JSON(array('version'=>3,'settings'=>array('color'=>array('duotone'=>array(array('slug'=>'d','name'=>'D','colors'=>array('#000','rgba(255,0,0,0.5)','hsl(120, 100%, 25%)')))))), 'theme'); \
         echo @$t->get_svg_filters(array('theme'));",
        &input,
    ) else {
        return;
    };
    let ctx = ctx();
    let css: Vec<Value> = input
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            Value::String(rf_themejson::theme_json::css::process_blocks_custom_css(
                c[0].as_str().unwrap(),
                c[1].as_str().unwrap(),
            ))
        })
        .collect();
    let t = ThemeJson::new(
        &ctx,
        &json!({"version": 3, "settings": {"color": {"duotone": [{"slug": "d", "name": "D", "colors": ["#000", "rgba(255,0,0,0.5)", "hsl(120, 100%, 25%)"]}]}}}),
        "theme",
    );
    let (php_css, php_svg) = out.split_once('|').unwrap();
    assert_eq!(ours(&Value::Array(css)), reserialize(php_css));
    assert_eq!(t.get_svg_filters(&ctx, &["theme"]), php_svg);
}
