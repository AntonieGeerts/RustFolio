//! Theme `functions.php` files as Rust code: the [`ThemeFunctions`] trait, its registry
//! keyed by stylesheet, `load_theme_functions()` (the `functions.php` includes of
//! wp-settings.php) and ports of the bundled themes (Twenty Twenty-Five, Twenty
//! Twenty-Four, RustFolio One; Twenty Twenty-Three has no functions.php).

use crate::bundled_css;
use indexmap::IndexMap;
use rf_core::hooks::add_action;
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use std::sync::Arc;

/// A theme's `functions.php`.
pub trait ThemeFunctions: Send + Sync {
    /// The theme directory name (stylesheet) this file belongs to.
    fn stylesheet(&self) -> &str;
    /// Boot-time part: registrations WordPress performs on `init` that go to rf-blocks'
    /// boot-only registries (block bindings sources, pattern categories). Called by
    /// [`crate::register`] when this theme (or a child of it) is active at boot.
    fn boot(&self, _b: &mut AppBuilder) {}
    /// `include functions.php`: adds the theme's hooks for this request.
    fn load(&self, ctx: &Ctx);
}

/// Registered theme functions, keyed by stylesheet.
#[derive(Default, Clone)]
pub struct ThemeFunctionsRegistry {
    pub themes: IndexMap<String, Arc<dyn ThemeFunctions>>,
}

/// Registers a theme's functions at boot (replaces an existing entry for the same theme).
pub fn register_theme_functions(b: &mut AppBuilder, f: Arc<dyn ThemeFunctions>) {
    b.registry::<ThemeFunctionsRegistry>().themes.insert(f.stylesheet().to_string(), f);
}

/// The registered functions of a theme.
pub fn get_theme_functions(ctx: &Ctx, stylesheet: &str) -> Option<Arc<dyn ThemeFunctions>> {
    ctx.reg::<ThemeFunctionsRegistry>().and_then(|r| r.themes.get(stylesheet).cloned())
}

/// wp-settings.php: `foreach ( wp_get_active_and_valid_themes() as $theme ) {
/// wp_get_theme( basename( $theme ) )->load_textdomain(); include $theme . '/functions.php'; }`
/// — the child theme first, then the parent. Themes without registered functions only load
/// their text domain (a missing functions.php in WordPress).
pub fn load_theme_functions(ctx: &Ctx) {
    for dir in crate::dirs::wp_get_active_and_valid_themes(ctx) {
        let slug = crate::util::basename(&dir);
        crate::themes::wp_get_theme(ctx, &slug, "").load_textdomain(ctx);
        if let Some(f) = get_theme_functions(ctx, &slug) {
            f.load(ctx);
        }
    }
}

/// Registers the bundled themes' functions.
pub fn register_bundled_theme_functions(b: &mut AppBuilder) {
    register_theme_functions(b, Arc::new(TwentyTwentyFive));
    register_theme_functions(b, Arc::new(TwentyTwentyFour));
    register_theme_functions(b, Arc::new(RustFolioOne));
}

fn props(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// Twenty Twenty-Five
// ---------------------------------------------------------------------------------------

/// twentytwentyfive/functions.php.
pub struct TwentyTwentyFive;

/// `twentytwentyfive_post_format_setup()` (on `after_setup_theme`).
pub fn twentytwentyfive_post_format_setup(ctx: &Ctx) {
    crate::supports::add_theme_support(ctx, "post-formats", vec![json!(["aside", "audio", "chat", "gallery", "image", "link", "quote", "status", "video"])]);
}

/// `twentytwentyfive_editor_style()` (on `after_setup_theme`).
pub fn twentytwentyfive_editor_style(ctx: &Ctx) {
    crate::mods::add_editor_style(ctx, &["assets/css/editor-style.css"]);
}

/// `twentytwentyfive_enqueue_styles()` (on `wp_enqueue_scripts`).
pub fn twentytwentyfive_enqueue_styles(ctx: &Ctx) {
    let suffix = if ctx.cfg().constant_bool("SCRIPT_DEBUG", false) { "" } else { ".min" };
    let src = format!("style{suffix}.css");
    let version = crate::themes::wp_get_theme(ctx, "", "").get(ctx, "Version");
    rf_assets::styles::wp_enqueue_style(ctx, "twentytwentyfive-style", &crate::dirs::get_parent_theme_file_uri(ctx, &src), &[], version, "all");
    rf_assets::styles::wp_style_add_data(ctx, "twentytwentyfive-style", "path", json!(crate::dirs::get_parent_theme_file_path(ctx, &src)));
}

/// `twentytwentyfive_block_styles()` (on `init`).
pub fn twentytwentyfive_block_styles(ctx: &Ctx) {
    rf_themejson::blocks::register_block_style(
        ctx,
        "core/list",
        json!({
            "name": "checkmark-list",
            "label": rf_l10n::__(ctx, "Checkmark", "twentytwentyfive"),
            "inline_style": bundled_css::TWENTY_FIVE_CHECKMARK_LIST,
        }),
    );
}

fn twentytwentyfive_categories(t: &dyn Fn(&str) -> String) -> Vec<(&'static str, Map<String, Value>)> {
    vec![
        ("twentytwentyfive_page", props(json!({"label": t("Pages"), "description": t("A collection of full page layouts.")}))),
        ("twentytwentyfive_post-format", props(json!({"label": t("Post formats"), "description": t("A collection of post format patterns.")}))),
    ]
}

/// `twentytwentyfive_pattern_categories()` (on `init`).
pub fn twentytwentyfive_pattern_categories(ctx: &Ctx) {
    for (name, p) in twentytwentyfive_categories(&|s| rf_l10n::__(ctx, s, "twentytwentyfive")) {
        crate::patterns::register_block_pattern_category(ctx, name, p);
    }
}

/// `twentytwentyfive_format_binding()`: the post format name of the current post, `None`
/// for the standard format.
pub fn twentytwentyfive_format_binding(ctx: &Ctx, post_id: u64) -> Option<String> {
    let slug = rf_models::posts::formats::get_post_format(ctx, post_id).ok().flatten()?;
    if slug.is_empty() || slug == "standard" {
        return None;
    }
    crate::block_templates::get_post_format_strings(ctx).get(&slug).cloned()
}

impl ThemeFunctions for TwentyTwentyFive {
    fn stylesheet(&self) -> &str {
        "twentytwentyfive"
    }
    fn boot(&self, b: &mut AppBuilder) {
        // twentytwentyfive_register_block_bindings() (on `init`).
        let label = b.with_ctx(|ctx| rf_l10n::_x(ctx, "Post format name", "Label for the block binding placeholder in the editor", "twentytwentyfive"));
        rf_blocks::register_block_bindings_source(
            b,
            "twentytwentyfive/format",
            rf_blocks::BlockBindingsSourceArgs {
                label: Some(label),
                get_value_callback: Some(Arc::new(|ctx: &Ctx, _args: &Map<String, Value>, _block: &rf_blocks::Block, _attr: &str| {
                    // get_post_format() with no argument reads the global post.
                    let post = rf_blocks::hookpoints::current_post(ctx);
                    let id = post.get("ID").map(rf_core::php::value_intval).unwrap_or(0);
                    if id <= 0 {
                        return None;
                    }
                    twentytwentyfive_format_binding(ctx, id as u64).map(Value::String)
                })),
                uses_context: None,
            },
        );
        // twentytwentyfive_pattern_categories() also at boot, for rf-blocks' registry.
        let cats = b.with_ctx(|ctx| twentytwentyfive_categories(&|s| rf_l10n::__(ctx, s, "twentytwentyfive")));
        for (name, p) in cats {
            rf_blocks::register_block_pattern_category(b, name, p);
        }
    }
    fn load(&self, ctx: &Ctx) {
        add_action(ctx, "after_setup_theme", "twentytwentyfive_post_format_setup", 10, |ctx, _| twentytwentyfive_post_format_setup(ctx));
        add_action(ctx, "after_setup_theme", "twentytwentyfive_editor_style", 10, |ctx, _| twentytwentyfive_editor_style(ctx));
        add_action(ctx, "wp_enqueue_scripts", "twentytwentyfive_enqueue_styles", 10, |ctx, _| twentytwentyfive_enqueue_styles(ctx));
        add_action(ctx, "init", "twentytwentyfive_block_styles", 10, |ctx, _| twentytwentyfive_block_styles(ctx));
        add_action(ctx, "init", "twentytwentyfive_pattern_categories", 10, |ctx, _| twentytwentyfive_pattern_categories(ctx));
    }
}

// ---------------------------------------------------------------------------------------
// Twenty Twenty-Four
// ---------------------------------------------------------------------------------------

/// twentytwentyfour/functions.php.
pub struct TwentyTwentyFour;

/// `twentytwentyfour_block_styles()` (on `init`).
pub fn twentytwentyfour_block_styles(ctx: &Ctx) {
    let t = |s: &str| rf_l10n::__(ctx, s, "twentytwentyfour");
    let styles = [
        ("core/details", "arrow-icon-details", t("Arrow icon"), bundled_css::TWENTY_FOUR_ARROW_ICON_DETAILS),
        ("core/post-terms", "pill", t("Pill"), bundled_css::TWENTY_FOUR_PILL),
        ("core/list", "checkmark-list", t("Checkmark"), bundled_css::TWENTY_FOUR_CHECKMARK_LIST),
        ("core/navigation-link", "arrow-link", t("With arrow"), bundled_css::TWENTY_FOUR_ARROW_LINK),
        ("core/heading", "asterisk", t("With asterisk"), bundled_css::TWENTY_FOUR_ASTERISK),
    ];
    for (block, name, label, css) in styles {
        rf_themejson::blocks::register_block_style(ctx, block, json!({"name": name, "label": label, "inline_style": css}));
    }
}

/// `twentytwentyfour_block_stylesheets()` (on `init`).
pub fn twentytwentyfour_block_stylesheets(ctx: &Ctx) {
    let template = crate::dirs::get_template(ctx);
    rf_assets::loader::wp_enqueue_block_style(
        ctx,
        "core/button",
        rf_assets::loader::BlockStyleArgs {
            handle: "twentytwentyfour-button-style-outline".into(),
            src: crate::dirs::get_parent_theme_file_uri(ctx, "assets/css/button-outline.css"),
            deps: Vec::new(),
            ver: crate::themes::wp_get_theme(ctx, &template, "").get(ctx, "Version"),
            media: "all".into(),
            path: Some(crate::dirs::get_parent_theme_file_path(ctx, "assets/css/button-outline.css")),
        },
    );
}

fn twentytwentyfour_categories(ctx: &Ctx) -> Vec<(&'static str, Map<String, Value>)> {
    vec![(
        "twentytwentyfour_page",
        props(json!({
            "label": rf_l10n::_x(ctx, "Pages", "Block pattern category", "twentytwentyfour"),
            "description": rf_l10n::__(ctx, "A collection of full page layouts.", "twentytwentyfour"),
        })),
    )]
}

/// `twentytwentyfour_pattern_categories()` (on `init`).
pub fn twentytwentyfour_pattern_categories(ctx: &Ctx) {
    for (name, p) in twentytwentyfour_categories(ctx) {
        crate::patterns::register_block_pattern_category(ctx, name, p);
    }
}

impl ThemeFunctions for TwentyTwentyFour {
    fn stylesheet(&self) -> &str {
        "twentytwentyfour"
    }
    fn boot(&self, b: &mut AppBuilder) {
        let cats = b.with_ctx(twentytwentyfour_categories);
        for (name, p) in cats {
            rf_blocks::register_block_pattern_category(b, name, p);
        }
    }
    fn load(&self, ctx: &Ctx) {
        add_action(ctx, "init", "twentytwentyfour_block_styles", 10, |ctx, _| twentytwentyfour_block_styles(ctx));
        add_action(ctx, "init", "twentytwentyfour_block_stylesheets", 10, |ctx, _| twentytwentyfour_block_stylesheets(ctx));
        add_action(ctx, "init", "twentytwentyfour_pattern_categories", 10, |ctx, _| twentytwentyfour_pattern_categories(ctx));
    }
}

// ---------------------------------------------------------------------------------------
// RustFolio One
// ---------------------------------------------------------------------------------------

/// rustfolio-one/functions.php (RustFolio's default theme; see its README.md).
pub struct RustFolioOne;

fn rustfolio_one_categories(ctx: &Ctx) -> Vec<(&'static str, Map<String, Value>)> {
    vec![(
        "rustfolio-one_page",
        props(json!({
            "label": rf_l10n::__(ctx, "Pages", "rustfolio-one"),
            "description": rf_l10n::__(ctx, "Full page layouts for landing pages, portfolios and more.", "rustfolio-one"),
        })),
    )]
}

/// `rustfolio_one_pattern_categories()` (on `init`).
pub fn rustfolio_one_pattern_categories(ctx: &Ctx) {
    for (name, p) in rustfolio_one_categories(ctx) {
        crate::patterns::register_block_pattern_category(ctx, name, p);
    }
}

impl ThemeFunctions for RustFolioOne {
    fn stylesheet(&self) -> &str {
        "rustfolio-one"
    }
    fn boot(&self, b: &mut AppBuilder) {
        let cats = b.with_ctx(rustfolio_one_categories);
        for (name, p) in cats {
            rf_blocks::register_block_pattern_category(b, name, p);
        }
    }
    fn load(&self, ctx: &Ctx) {
        add_action(ctx, "init", "rustfolio_one_pattern_categories", 10, |ctx, _| rustfolio_one_pattern_categories(ctx));
    }
}
