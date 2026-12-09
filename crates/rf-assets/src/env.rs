//! Environment bridges: everything the script loader needs from other subsystems that
//! wave-1 crates may not depend on (themes, auth, l10n, blocks).
//!
//! * [`AssetProviders`] — an App registry of optional callbacks that higher-level crates
//!   (rf-auth, rf-theme, rf-themejson, rf-blocks, rf-l10n, rf-admin) install at boot.
//!   Every callback has a WordPress-compatible default used when it is missing.
//! * [`AssetsRequestFlags`] — per-request facts (`is_admin()`, `is_feed()`, `wp_installing()` ...).
//! * The l10n bridge: [`__`], [`_x`], [`_n`] apply WordPress' `gettext`, `gettext_with_context`
//!   and `ngettext` filters, so rf-l10n can provide translations by hooking those filters.
//! * [`WpLocale`] — the `$wp_locale` month/weekday/meridiem data.

use rf_core::hooks::{apply_filters, apply_filters_str, has_filter};
use rf_core::{AppBuilder, Ctx, Value, json};
use std::sync::Arc;

/// `wp_create_nonce( $action )` provider (wired by the server to rf-auth).
pub type NonceFn = Arc<dyn Fn(&Ctx, &str) -> String + Send + Sync>;
/// A boolean fact about the current request/theme.
pub type CtxBoolFn = Arc<dyn Fn(&Ctx) -> bool + Send + Sync>;
/// A string computed for the current request.
pub type CtxStrFn = Arc<dyn Fn(&Ctx) -> String + Send + Sync>;

/// `current_theme_supports( $feature )`-style predicate.
pub type CtxStrBoolFn = Arc<dyn Fn(&Ctx, &str) -> bool + Send + Sync>;
/// `wp_get_global_stylesheet( $types )`.
pub type GlobalStylesheetFn = Arc<dyn Fn(&Ctx, &[&str]) -> String + Send + Sync>;
/// A side-effect callback.
pub type CtxFn = Arc<dyn Fn(&Ctx) + Send + Sync>;
/// `(ctx, handle, src, domain, path, is_module)` → JED JSON.
pub type ScriptTranslationsFn =
    Arc<dyn Fn(&Ctx, &str, &str, &str, &str, bool) -> Option<String> + Send + Sync>;
/// Registered block types' asset handles.
pub type BlockTypesFn = Arc<dyn Fn(&Ctx) -> Vec<BlockAssetHandles> + Send + Sync>;
/// Registered block styles per block name.
pub type BlockStylesFn =
    Arc<dyn Fn(&Ctx) -> Vec<(String, Vec<BlockStyleProperties>)> + Send + Sync>;
/// A list of strings for the request.
pub type CtxListFn = Arc<dyn Fn(&Ctx) -> Vec<String> + Send + Sync>;
/// `get_user_meta( $user_id, $key, true )`.
pub type UserMetaFn = Arc<dyn Fn(&Ctx, u64, &str) -> Option<Value> + Send + Sync>;
/// Admin menu commands for the command palette.
pub type MenuCommandsFn = Arc<dyn Fn(&Ctx) -> Option<Vec<Value>> + Send + Sync>;

/// Asset handles declared by a registered block type (`WP_Block_Type::*_handles`).
#[derive(Debug, Clone, Default)]
pub struct BlockAssetHandles {
    /// Block name, e.g. `core/paragraph`.
    pub name: String,
    pub style_handles: Vec<String>,
    pub script_handles: Vec<String>,
    pub editor_style_handles: Vec<String>,
    pub editor_script_handles: Vec<String>,
}

/// A registered block style (`WP_Block_Styles_Registry` entry).
#[derive(Debug, Clone, Default)]
pub struct BlockStyleProperties {
    pub name: String,
    pub label: String,
    pub is_default: Option<bool>,
    pub style_handle: Option<String>,
    pub inline_style: Option<String>,
}

/// Optional providers installed at boot by other crates. Read with [`providers`].
#[derive(Default, Clone)]
pub struct AssetProviders {
    /// `wp_create_nonce()` — default returns `""`.
    pub create_nonce: Option<NonceFn>,
    /// `wp_is_block_theme()` — default false.
    pub is_block_theme: Option<CtxBoolFn>,
    /// `wp_theme_has_theme_json()` — default false.
    pub theme_has_theme_json: Option<CtxBoolFn>,
    /// `current_theme_supports( $feature )` — default false.
    pub current_theme_supports: Option<CtxStrBoolFn>,
    /// `wp_get_global_stylesheet( $types )` — default `""`.
    pub global_stylesheet: Option<GlobalStylesheetFn>,
    /// `wp_add_global_styles_for_blocks()` — default no-op.
    pub add_global_styles_for_blocks: Option<CtxFn>,
    /// `wp_get_custom_css()` — default `""`.
    pub custom_css: Option<CtxStrFn>,
    /// `is_customize_preview()` — default false.
    pub is_customize_preview: Option<CtxBoolFn>,
    /// `get_locale()` — default: `WPLANG` option or `en_US`, then the `locale` filter.
    pub locale: Option<CtxStrFn>,
    /// `get_user_locale()` — default: the user's `locale` meta, else `get_locale()`.
    pub user_locale: Option<CtxStrFn>,
    /// `determine_locale()` — default: user locale in admin, site locale elsewhere.
    pub determine_locale: Option<CtxStrFn>,
    /// `load_script_textdomain()` replacement: `(handle, src, domain, path, is_module)` →
    /// JED JSON. Default: the file-based lookup in [`crate::l10n`].
    pub load_script_translations: Option<ScriptTranslationsFn>,
    /// `WP_Block_Type_Registry::get_instance()->get_all_registered()` asset handles.
    /// Optional: without it [`block_types`] reads rf-blocks' registry.
    pub block_types: Option<BlockTypesFn>,
    /// `WP_Block_Styles_Registry::get_instance()->get_all_registered()`. Optional: without
    /// it [`block_styles`] reads rf-blocks' request registry (recommended: a provider that
    /// reads the boot registry misses styles registered during the request).
    pub block_styles: Option<BlockStylesFn>,
    /// `array_keys( $GLOBALS['shortcode_tags'] )`.
    pub shortcode_tags: Option<CtxListFn>,
    /// `wp_get_word_count_type()` — default `words`.
    pub word_count_type: Option<CtxStrFn>,
    /// `get_user_meta( $user_id, $key, true )` — default: direct `usermeta` query.
    pub user_meta: Option<UserMetaFn>,
    /// Admin menu commands for `wp_enqueue_command_palette_assets()` (`label`,`url`,`name`
    /// objects, already filtered by capability). Default: none (no `menu_commands` key).
    pub admin_menu_commands: Option<MenuCommandsFn>,
    /// `get_theme_root()` basename (for translation path resolution) — default `themes`.
    pub theme_root_name: Option<CtxStrFn>,
    /// `$GLOBALS['editor_styles']` (filled by `add_editor_style()`). Default: non-empty
    /// exactly when the theme supports `editor-style` (which `add_editor_style()` adds).
    pub editor_styles: Option<CtxListFn>,
    /// `$current_screen->is_block_editor()` (e.g. rf-admin's current screen). Used when
    /// [`AssetsRequestFlags::block_editor_screen`] was not set; default false.
    pub block_editor_screen: Option<CtxBoolFn>,
    /// Deprecated and ignored: rf-assets now reads rf-themejson's
    /// `WP_Style_Engine_CSS_Rules_Store`s directly (they are the only style engine stores),
    /// so this mirror of them is no longer needed. Kept for source compatibility.
    pub style_engine_stores: Option<ExternalStoresFn>,
}

/// One CSS rule of an external style engine store.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExternalCssRule {
    pub selector: String,
    /// `rules_group` (e.g. a media query); empty for none.
    pub rules_group: String,
    /// `(property, value, important)` in declaration order (unfiltered values).
    pub declarations: Vec<(String, String, bool)>,
}

/// Provider of external style engine stores: `(store name, rules)` pairs.
pub type ExternalStoresFn = Arc<dyn Fn(&Ctx) -> Vec<(String, Vec<ExternalCssRule>)> + Send + Sync>;

/// `! empty( $GLOBALS['editor_styles'] )`.
pub fn has_editor_styles(ctx: &Ctx) -> bool {
    match &providers(ctx).editor_styles {
        Some(f) => !f(ctx).is_empty(),
        None => current_theme_supports(ctx, "editor-style"),
    }
}

/// Get-or-create the providers registry on the builder (call from other crates' `register`).
pub fn providers_mut(b: &mut AppBuilder) -> &mut AssetProviders {
    b.registry::<AssetProviders>()
}

static NO_PROVIDERS: once_cell::sync::Lazy<AssetProviders> = once_cell::sync::Lazy::new(AssetProviders::default);

/// Read the providers (an empty default when none were registered). Borrowed from the
/// App registry: no per-call copy.
pub fn providers(ctx: &Ctx) -> &AssetProviders {
    ctx.reg::<AssetProviders>().unwrap_or(&NO_PROVIDERS)
}

/// `WP_Block_Type_Registry::get_instance()->get_all_registered()` asset handles: the
/// [`AssetProviders::block_types`] provider when installed, else rf-blocks' registry.
pub fn block_types(ctx: &Ctx) -> Vec<BlockAssetHandles> {
    if let Some(f) = &providers(ctx).block_types {
        return f(ctx);
    }
    rf_blocks::get_all_block_types(ctx)
        .iter()
        .map(|bt| BlockAssetHandles {
            name: bt.name.clone(),
            style_handles: bt.style_handles.clone(),
            script_handles: bt.script_handles.clone(),
            editor_style_handles: bt.editor_style_handles.clone(),
            editor_script_handles: bt.editor_script_handles.clone(),
        })
        .collect()
}

/// `WP_Block_Styles_Registry::get_instance()->get_all_registered()`: the
/// [`AssetProviders::block_styles`] provider when installed, else rf-blocks' request
/// registry ([`rf_blocks::block_styles_registry`], which includes styles registered
/// during the request, e.g. from a theme's `init` callback).
pub fn block_styles(ctx: &Ctx) -> Vec<(String, Vec<BlockStyleProperties>)> {
    use rf_core::php::{to_php_string, truthy};
    if let Some(f) = &providers(ctx).block_styles {
        return f(ctx);
    }
    let reg = rf_blocks::block_styles_registry(ctx);
    let reg = reg.borrow();
    reg.get_all_registered()
        .iter()
        .map(|(block, styles)| {
            let list = styles
                .values()
                .map(|m| BlockStyleProperties {
                    name: m.get("name").map(to_php_string).unwrap_or_default(),
                    label: m.get("label").map(to_php_string).unwrap_or_default(),
                    is_default: m.get("is_default").map(truthy),
                    style_handle: m.get("style_handle").map(to_php_string).filter(|s| !s.is_empty()),
                    inline_style: m.get("inline_style").map(to_php_string).filter(|s| !s.is_empty()),
                })
                .collect();
            (block.clone(), list)
        })
        .collect()
}

/// Per-request facts. Fields left `None` are derived from the request.
#[derive(Default, Debug, Clone)]
pub struct AssetsRequestFlags {
    /// `is_admin()` — default: the request path contains `/wp-admin/`.
    pub is_admin: Option<bool>,
    /// `is_network_admin()`.
    pub is_network_admin: Option<bool>,
    /// `is_feed()`.
    pub is_feed: Option<bool>,
    /// `wp_is_rest_endpoint()` — default: path contains `/wp-json/` or `rest_route` is set.
    pub is_rest: Option<bool>,
    /// `is_embed()`.
    pub is_embed: Option<bool>,
    /// `wp_installing()`.
    pub installing: Option<bool>,
    /// `$current_screen->is_block_editor()`.
    pub block_editor_screen: Option<bool>,
    /// `$pagenow` (e.g. `wp-login.php`).
    pub pagenow: Option<String>,
}

fn flags(ctx: &Ctx) -> AssetsRequestFlags {
    ctx.st::<AssetsRequestFlags>().borrow().clone()
}

/// Modify the per-request flags.
pub fn set_request_flags(ctx: &Ctx, f: impl FnOnce(&mut AssetsRequestFlags)) {
    f(&mut ctx.st::<AssetsRequestFlags>().borrow_mut());
}

/// `is_admin()`.
pub fn is_admin(ctx: &Ctx) -> bool {
    flags(ctx).is_admin.unwrap_or_else(|| {
        let p = &ctx.req.path;
        p.contains("/wp-admin/") || p.ends_with("/wp-admin")
    })
}

/// `is_network_admin()`.
pub fn is_network_admin(ctx: &Ctx) -> bool {
    flags(ctx).is_network_admin.unwrap_or(false)
}

/// `is_feed()`.
pub fn is_feed(ctx: &Ctx) -> bool {
    flags(ctx).is_feed.unwrap_or(false)
}

/// `wp_is_rest_endpoint()`.
pub fn wp_is_rest_endpoint(ctx: &Ctx) -> bool {
    flags(ctx).is_rest.unwrap_or_else(|| {
        ctx.req.path.contains("/wp-json/") || ctx.req.query("rest_route").is_some()
    })
}

/// `is_embed()`.
pub fn is_embed(ctx: &Ctx) -> bool {
    flags(ctx).is_embed.unwrap_or(false)
}

/// `wp_installing()`.
pub fn wp_installing(ctx: &Ctx) -> bool {
    flags(ctx).installing.unwrap_or(false)
}

/// `$pagenow`.
pub fn pagenow(ctx: &Ctx) -> String {
    flags(ctx).pagenow.unwrap_or_else(|| {
        let p = ctx.req.path.trim_end_matches('/');
        let last = p.rsplit('/').next().unwrap_or("");
        if last.ends_with(".php") {
            last.to_string()
        } else if is_admin(ctx) {
            "index.php".into()
        } else {
            String::new()
        }
    })
}

/// `SCRIPT_DEBUG` (false unless defined truthy in wp-config.php).
pub fn script_debug(ctx: &Ctx) -> bool {
    ctx.cfg().constant_bool("SCRIPT_DEBUG", false)
}

/// `wp_scripts_get_suffix( $type )`: `.min` unless `SCRIPT_DEBUG`; the `dev` suffix is
/// always `.min` (RustFolio mirrors a release build, not `-src`).
pub fn wp_scripts_get_suffix(ctx: &Ctx, kind: &str) -> &'static str {
    if kind == "dev" {
        return ".min";
    }
    if script_debug(ctx) { "" } else { ".min" }
}

/// `get_bloginfo( 'version' )`.
pub fn wp_version() -> &'static str {
    rf_core::WP_VERSION
}

// ---------------------------------------------------------------------------------------
// Theme facts.

/// `wp_is_block_theme()`.
pub fn wp_is_block_theme(ctx: &Ctx) -> bool {
    providers(ctx)
        .is_block_theme
        .as_ref()
        .map(|f| f(ctx))
        .unwrap_or(false)
}

/// `wp_theme_has_theme_json()`.
pub fn wp_theme_has_theme_json(ctx: &Ctx) -> bool {
    providers(ctx)
        .theme_has_theme_json
        .as_ref()
        .map(|f| f(ctx))
        .unwrap_or(false)
}

/// `current_theme_supports( $feature )`.
pub fn current_theme_supports(ctx: &Ctx, feature: &str) -> bool {
    providers(ctx)
        .current_theme_supports
        .as_ref()
        .map(|f| f(ctx, feature))
        .unwrap_or(false)
}

/// `is_customize_preview()` through the provider (default false).
pub fn is_customize_preview(ctx: &Ctx) -> bool {
    providers(ctx).is_customize_preview.as_ref().is_some_and(|f| f(ctx))
}

/// Set `$current_screen->is_block_editor()` for the request (rf-admin calls this when it
/// sets up the current screen). Read by `wp_should_load_block_editor_scripts_and_styles()`.
pub fn set_block_editor_screen(ctx: &Ctx, is_block_editor: bool) {
    set_request_flags(ctx, |f| f.block_editor_screen = Some(is_block_editor));
}

/// `$current_screen->is_block_editor()`: the value set with [`set_block_editor_screen`],
/// else the [`AssetProviders::block_editor_screen`] provider, else false.
pub fn is_block_editor_screen(ctx: &Ctx) -> bool {
    let set = ctx.st::<AssetsRequestFlags>().borrow().block_editor_screen;
    set.unwrap_or_else(|| providers(ctx).block_editor_screen.as_ref().is_some_and(|f| f(ctx)))
}

/// `wp_create_nonce( $action )` through the provider.
pub fn wp_create_nonce(ctx: &Ctx, action: &str) -> String {
    providers(ctx)
        .create_nonce
        .as_ref()
        .map(|f| f(ctx, action))
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// l10n bridge.

/// `__( $text )` — the `gettext` filter (`$translation, $text, 'default'`).
#[allow(non_snake_case)]
pub fn __(ctx: &Ctx, text: &str) -> String {
    if !has_filter(ctx, "gettext") {
        return text.to_string();
    }
    apply_filters_str(ctx, "gettext", text, &[json!(text), json!("default")])
}

/// `_x( $text, $context )` — the `gettext_with_context` filter.
pub fn _x(ctx: &Ctx, text: &str, context: &str) -> String {
    if !has_filter(ctx, "gettext_with_context") {
        return text.to_string();
    }
    apply_filters_str(
        ctx,
        "gettext_with_context",
        text,
        &[json!(text), json!(context), json!("default")],
    )
}

/// `_n( $single, $plural, $number )` — the `ngettext` filter.
pub fn _n(ctx: &Ctx, single: &str, plural: &str, number: i64) -> String {
    let base = if number == 1 { single } else { plural };
    if !has_filter(ctx, "ngettext") {
        return base.to_string();
    }
    apply_filters_str(
        ctx,
        "ngettext",
        base,
        &[
            json!(single),
            json!(plural),
            json!(number),
            json!("default"),
        ],
    )
}

/// `esc_html__( $text )`.
pub fn esc_html__(ctx: &Ctx, text: &str) -> String {
    rf_core::escape::esc_html(&__(ctx, text))
}

/// `get_user_meta( $user_id, $key, true )` — `None` when missing (PHP returns `''`), or
/// when the user id is 0 (PHP returns `false`).
pub fn get_user_meta(ctx: &Ctx, user_id: u64, key: &str) -> Option<Value> {
    if let Some(f) = &providers(ctx).user_meta {
        return f(ctx, user_id, key);
    }
    if user_id == 0 || !ctx.app.has_db() {
        return None;
    }
    let sql = format!(
        "SELECT meta_value FROM {} WHERE user_id = ? AND meta_key = ? ORDER BY umeta_id ASC LIMIT 1",
        ctx.db().usermeta()
    );
    match ctx.db().get_var(&sql, (user_id, key)) {
        Ok(Some(v)) => Some(rf_core::php::maybe_unserialize(&v)),
        _ => None,
    }
}

/// `get_user_option( $option, $user )` (single site: `{prefix}{option}` then `{option}`).
pub fn get_user_option(ctx: &Ctx, option: &str, user_id: u64) -> Option<Value> {
    if user_id == 0 {
        return None;
    }
    let prefix = &ctx.cfg().table_prefix;
    get_user_meta(ctx, user_id, &format!("{prefix}{option}"))
        .or_else(|| get_user_meta(ctx, user_id, option))
}

/// `get_locale()`.
pub fn get_locale(ctx: &Ctx) -> String {
    if let Some(f) = &providers(ctx).locale {
        return f(ctx);
    }
    let mut locale = ctx.cfg().constant("WPLANG").unwrap_or("").to_string();
    if ctx.app.has_db() {
        let db_locale = rf_core::options::get_option_str(ctx, "WPLANG");
        if !db_locale.is_empty() {
            locale = db_locale;
        }
    }
    if locale.is_empty() {
        locale = "en_US".into();
    }
    apply_filters_str(ctx, "locale", locale, &[])
}

/// `get_user_locale()`.
pub fn get_user_locale(ctx: &Ctx) -> String {
    if let Some(f) = &providers(ctx).user_locale {
        return f(ctx);
    }
    let uid = ctx.current_user_id();
    if uid > 0
        && let Some(Value::String(l)) = get_user_meta(ctx, uid, "locale")
        && !l.is_empty()
    {
        return apply_filters_str(ctx, "locale", l, &[]);
    }
    get_locale(ctx)
}

/// `determine_locale()`.
pub fn determine_locale(ctx: &Ctx) -> String {
    if let Some(f) = &providers(ctx).determine_locale {
        return f(ctx);
    }
    let pre = apply_filters(ctx, "pre_determine_locale", Value::Null, &[]);
    if let Value::String(s) = &pre
        && !s.is_empty()
    {
        return s.clone();
    }
    let mut locale = if is_admin(ctx) {
        get_user_locale(ctx)
    } else {
        get_locale(ctx)
    };
    if let Some(l) = ctx.req.query("_locale")
        && l == "user"
        && wp_is_rest_endpoint(ctx)
    {
        locale = get_user_locale(ctx);
    }
    if pagenow(ctx) == "wp-login.php" {
        if let Some(wl) = ctx.req.query("wp_lang").filter(|s| !s.is_empty()) {
            locale = rf_core::util::urldecode(wl)
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '@')
                .collect();
        } else if let Some(c) = ctx.req.cookie("wp_lang").filter(|s| !s.is_empty()) {
            locale = c
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '@')
                .collect();
        }
    }
    apply_filters_str(ctx, "determine_locale", locale, &[])
}

/// `is_rtl()` — `'rtl' === _x( 'ltr', 'text direction' )`.
pub fn is_rtl(ctx: &Ctx) -> bool {
    _x(ctx, "ltr", "text direction") == "rtl"
}

/// The `$wp_locale` data (`WP_Locale::init()`), translated through the l10n bridge.
#[derive(Debug, Clone)]
pub struct WpLocale {
    pub weekday: Vec<String>,
    pub weekday_initial: Vec<String>,
    pub weekday_abbrev: Vec<String>,
    pub month: Vec<String>,
    pub month_abbrev: Vec<String>,
    /// `am`, `pm`, `AM`, `PM` (keys, translated values).
    pub meridiem: Vec<(String, String)>,
    pub text_direction: String,
}

impl WpLocale {
    /// `WP_Locale::is_rtl()`.
    pub fn is_rtl(&self) -> bool {
        self.text_direction == "rtl"
    }
}

/// Build `$wp_locale`.
pub fn wp_locale(ctx: &Ctx) -> WpLocale {
    let t = |s: &str| __(ctx, s);
    let weekday = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ]
    .iter()
    .map(|s| t(s))
    .collect();
    let weekday_initial = [
        ("S", "Sunday initial"),
        ("M", "Monday initial"),
        ("T", "Tuesday initial"),
        ("W", "Wednesday initial"),
        ("T", "Thursday initial"),
        ("F", "Friday initial"),
        ("S", "Saturday initial"),
    ]
    .iter()
    .map(|(s, c)| _x(ctx, s, c))
    .collect();
    let weekday_abbrev = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
        .iter()
        .map(|s| t(s))
        .collect();
    let month = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ]
    .iter()
    .map(|s| t(s))
    .collect();
    let month_abbrev = [
        ("Jan", "January abbreviation"),
        ("Feb", "February abbreviation"),
        ("Mar", "March abbreviation"),
        ("Apr", "April abbreviation"),
        ("May", "May abbreviation"),
        ("Jun", "June abbreviation"),
        ("Jul", "July abbreviation"),
        ("Aug", "August abbreviation"),
        ("Sep", "September abbreviation"),
        ("Oct", "October abbreviation"),
        ("Nov", "November abbreviation"),
        ("Dec", "December abbreviation"),
    ]
    .iter()
    .map(|(s, c)| _x(ctx, s, c))
    .collect();
    let meridiem = ["am", "pm", "AM", "PM"]
        .iter()
        .map(|k| (k.to_string(), t(k)))
        .collect();
    let text_direction = if is_rtl(ctx) {
        "rtl".to_string()
    } else {
        "ltr".to_string()
    };
    WpLocale {
        weekday,
        weekday_initial,
        weekday_abbrev,
        month,
        month_abbrev,
        meridiem,
        text_direction,
    }
}

/// Convert whole-number floats to integers so `wp_json_encode` matches PHP's
/// `json_encode()` (which prints `1.0` as `1`). See the crate docs (rf-core issue).
pub fn php_json_value(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.is_finite() && f == f.trunc() && f.abs() < 1e15 {
                Value::from(f as i64)
            } else {
                Value::Number(n)
            }
        }
        Value::Array(a) => Value::Array(a.into_iter().map(php_json_value).collect()),
        Value::Object(m) => {
            Value::Object(m.into_iter().map(|(k, v)| (k, php_json_value(v))).collect())
        }
        other => other,
    }
}

/// `wp_json_encode( $data, JSON_HEX_TAG | JSON_UNESCAPED_SLASHES )` — the flags used for
/// every localization in the script loader.
pub fn json_hex_tag_unescaped_slashes(v: &Value) -> String {
    let v = php_json_value(v.clone());
    rf_core::util::php_json_encode(
        &v,
        rf_core::util::JsonFlags {
            unescaped_slashes: true,
            hex_tag: true,
            ..Default::default()
        },
    )
}

/// `wp_json_encode( $data )` with default flags (PHP-compatible floats).
pub fn json_default(v: &Value) -> String {
    rf_core::util::wp_json_encode(&php_json_value(v.clone()))
}
