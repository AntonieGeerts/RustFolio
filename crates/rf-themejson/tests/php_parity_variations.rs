//! Live comparisons against the PHP reference for user global styles: every style variation
//! of the bundled block themes is applied as user (`custom` origin) data through the
//! `wp_theme_json_data_user` filter, and the resulting global stylesheet, settings, per-block
//! styles and custom CSS must be identical. Skipped when `wp-php` is unavailable.

use rf_core::{Ctx, Value, json};
use rf_themejson::arr::to_php_json;
use rf_themejson::blocks::{register_block_style, style_props};
use rf_themejson::resolver::ThemeJsonData;
use rf_themejson::theme_env::{ThemeEnv, set_theme_env};
use rf_themejson::{GlobalContext, global_styles};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

const WP_PHP: &str = "/var/www/wprust/reference/wp-php";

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

fn app() -> Arc<rf_core::App> {
    static APP: std::sync::OnceLock<Arc<rf_core::App>> = std::sync::OnceLock::new();
    APP.get_or_init(|| {
        let mut b = rf_core::testing::test_builder("rf_test_themejson_variations");
        rf_themejson::register(&mut b);
        b.build()
    })
    .clone()
}

fn ctx(theme: &str) -> Ctx {
    let ctx = Ctx::cli(app());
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
        register_block_style(&ctx, block, style_props(name, label));
    }
    ctx
}

fn first_diff(a: &str, b: &str) -> String {
    let pos = a
        .bytes()
        .zip(b.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let start = pos.saturating_sub(300);
    let cut = |s: &str, from: usize, to: usize| -> String {
        let from = from.min(s.len());
        let to = to.min(s.len());
        String::from_utf8_lossy(&s.as_bytes()[from..to]).into_owned()
    };
    format!(
        "first difference at byte {pos} (len {} vs {})\n  rust: {}\n  php:  {}",
        a.len(),
        b.len(),
        cut(a, start, pos + 300),
        cut(b, start, pos + 300)
    )
}

fn theme_dir(theme: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../web/wp-content/themes")
        .join(theme)
}

/// All style variation files (relative to the theme directory) of `theme`.
fn variation_files(theme: &str) -> Vec<String> {
    let mut out = Vec::new();
    let base = theme_dir(theme).join("styles");
    let mut stack = vec![base.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                out.push(
                    p.strip_prefix(theme_dir(theme))
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    out.sort();
    out
}

const SEP: &str = "\n@@@@\n";

/// For each variation: font faces, style-variation font faces, global stylesheet, custom CSS,
/// settings JSON, base layout styles, per-block CSS.
const PHP_CODE: &str = r#"
$out = array();
foreach ($in['files'] as $f) {
    remove_all_filters('wp_theme_json_data_user');
    $v = $f === '' ? array() : json_decode(file_get_contents(get_stylesheet_directory() . '/' . $f), true);
    add_filter('wp_theme_json_data_user', function ($d) use ($v) { return $d->update_with($v); });
    wp_clean_theme_json_cache();
    WP_Theme_JSON_Resolver::clean_cached_data();
    $blocks = array();
    $tree = WP_Theme_JSON_Resolver::get_merged_data();
    foreach ($tree->get_styles_block_nodes() as $node) {
        $blocks[] = $node['name'] . '=>' . $tree->get_styles_for_block($node);
    }
    ob_start(); wp_print_font_faces(); $fonts = ob_get_clean();
    ob_start(); wp_print_font_faces_from_style_variations(); $vfonts = ob_get_clean();
    $out[] = $fonts . "\n####\n" . $vfonts . "\n####\n" . wp_get_global_stylesheet() . "\n####\n" . wp_get_global_stylesheet(array('custom-css')) . "\n####\n"
        . wp_json_encode(wp_get_global_settings()) . "\n####\n" . wp_get_global_stylesheet(array('base-layout-styles')) . "\n####\n" . implode("\n", $blocks);
}
echo implode("\n@@@@\n", $out);
"#;

fn rust_output(theme: &str, file: &str) -> String {
    let ctx = ctx(theme);
    let v: Value = if file.is_empty() {
        json!([])
    } else {
        serde_json::from_str(&std::fs::read_to_string(theme_dir(theme).join(file)).unwrap())
            .unwrap()
    };
    rf_core::hooks::add_filter(
        &ctx,
        "wp_theme_json_data_user",
        "test",
        10,
        move |_c, mut d, _| {
            ThemeJsonData::update_with_value(&mut d, v.clone());
            d
        },
    );
    global_styles::wp_clean_theme_json_cache(&ctx);
    let tree = rf_themejson::resolver::get_merged_data(&ctx, "custom");
    let mut blocks = Vec::new();
    for node in tree.get_styles_block_nodes(&ctx) {
        let name = node
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        blocks.push(format!(
            "{name}=>{}",
            tree.get_styles_for_block(&ctx, &node)
        ));
    }
    let settings = global_styles::wp_get_global_settings(&ctx, &[], &GlobalContext::default());
    format!(
        "{}\n####\n{}\n####\n{}\n####\n{}\n####\n{}\n####\n{}\n####\n{}",
        rf_themejson::fonts::wp_print_font_faces(&ctx, None),
        rf_themejson::fonts::wp_print_font_faces_from_style_variations(&ctx),
        global_styles::wp_get_global_stylesheet(&ctx, &[]),
        global_styles::wp_get_global_stylesheet(&ctx, &["custom-css"]),
        serde_json::to_string(&to_php_json(&settings)).unwrap(),
        global_styles::wp_get_global_stylesheet(&ctx, &["base-layout-styles"]),
        blocks.join("\n")
    )
}

fn reserialize_settings(s: &str) -> String {
    // The settings part is PHP JSON (escaped slashes); re-serialise it like serde does.
    let parts: Vec<&str> = s.split("\n####\n").collect();
    let mut parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
    if parts.len() > 4 {
        let v: Value = serde_json::from_str(&parts[4]).unwrap();
        parts[4] = serde_json::to_string(&v).unwrap();
    }
    parts.join("\n####\n")
}

fn check_theme(theme: &str) {
    let mut files = vec![String::new()];
    files.extend(variation_files(theme));
    let Some(out) = php(PHP_CODE, &json!({"theme": theme, "files": files})) else {
        return;
    };
    let theirs: Vec<&str> = out.split(SEP).collect();
    assert_eq!(theirs.len(), files.len());
    let mut failures = Vec::new();
    for (file, t) in files.iter().zip(theirs) {
        let mine = norm(&rust_output(theme, file));
        let t = norm(&reserialize_settings(t));
        if mine != t {
            let section = mine
                .split("\n####\n")
                .zip(t.split("\n####\n"))
                .position(|(a, b)| a != b)
                .unwrap_or(99);
            failures.push(format!(
                "{theme} {file:?} (section {section}): {}",
                first_diff(&mine, &t)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} variations differ:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n\n")
    );
}

/// Restores twentytwentyfive in the reference install even when an assertion fails.
struct RestoreTheme;
impl Drop for RestoreTheme {
    fn drop(&mut self) {
        let _ = php("switch_theme('twentytwentyfive');", &Value::Null);
    }
}

/// One test (themes in sequence) because switching themes mutates the shared reference
/// install; the theme is switched in its own process so that the next process loads the
/// theme's functions.php.
#[test]
fn theme_style_variations_match_php() {
    if !std::path::Path::new(WP_PHP).exists() {
        return;
    }
    let _restore = RestoreTheme;
    let mut failures = Vec::new();
    for theme in ["twentytwentyfive", "twentytwentyfour", "twentytwentythree"] {
        php(&format!("switch_theme('{theme}');"), &Value::Null);
        if let Err(e) = std::panic::catch_unwind(|| check_theme(theme)) {
            let msg = e
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_else(|| "panic".into());
            failures.push(msg);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
