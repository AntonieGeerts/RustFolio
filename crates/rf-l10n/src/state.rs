//! Boot-time registry ([`L10nRegistry`]) and per-request localization state
//! ([`L10nState`]) — the RustFolio home of WordPress' `$l10n`, `$l10n_unloaded`,
//! `$locale`, `$wp_locale`, `$wp_locale_switcher`, `$wp_textdomain_registry` globals and
//! the `WP_Translation_Controller` singleton.

use crate::controller::TranslationController;
use crate::locale::{LocaleSwitcher, WpLocale};
use crate::textdomain_registry::TextdomainRegistry;
use crate::translation_file::TranslationFileCache;
use once_cell::sync::Lazy;
use rf_core::{Ctx, Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Process-wide localization registry, installed by [`crate::register`].
///
/// Holds the parsed-translation-file cache shared by all requests. At boot,
/// `register()` parses every language pack found in `WP_LANG_DIR` (and its
/// `plugins/` and `themes/` subdirectories) so requests only do hash lookups.
#[derive(Default)]
pub struct L10nRegistry {
    /// `WP_LANG_DIR` resolved at boot.
    pub lang_dir: Option<PathBuf>,
    /// Parsed `.mo` / `.l10n.php` files keyed by real path.
    pub files: TranslationFileCache,
}

/// Fallback cache when [`crate::register`] was not called (unit tests of other crates).
static GLOBAL_FILES: Lazy<TranslationFileCache> = Lazy::new(TranslationFileCache::default);

/// The parsed-file cache for this app.
pub fn file_cache(ctx: &Ctx) -> &TranslationFileCache {
    match ctx.reg::<L10nRegistry>() {
        Some(r) => &r.files,
        None => &GLOBAL_FILES,
    }
}

/// What `$l10n[ $domain ]` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainTranslations {
    /// `NOOP_Translations` (nothing loaded / just-in-time loading failed).
    Noop,
    /// `WP_Translations` backed by the translation controller.
    Translations,
}

/// Overrides of the request facts WordPress derives from globals/constants (`is_admin()`,
/// `$pagenow`, `wp_installing()`, `$GLOBALS['text_direction']`). Unset (`None`) fields are
/// read from rf-core's per-request [`rf_core::ReqEnv`] (`ctx.env()`), which the bootstrap
/// fills, so syncing these fields is no longer necessary; `text_direction` and
/// `local_package` have no `ReqEnv` equivalent. Set with [`set_request_env`] (before the
/// first translation call).
#[derive(Debug, Clone, Default)]
pub struct RequestEnv {
    pub is_admin: Option<bool>,
    pub is_network_admin: Option<bool>,
    pub installing: Option<bool>,
    pub pagenow: Option<String>,
    pub text_direction: Option<String>,
    /// `$wp_local_package`.
    pub local_package: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Boot {
    #[default]
    NotStarted,
    InProgress,
    Done,
}

/// Per-request localization state (see the module docs).
#[derive(Default)]
pub struct L10nState {
    /// The `$locale` global cached by `get_locale()`.
    pub(crate) locale: Option<String>,
    pub(crate) controller: TranslationController,
    /// `$l10n`.
    pub(crate) l10n: HashMap<String, DomainTranslations>,
    /// `$l10n_unloaded`.
    pub(crate) l10n_unloaded: HashSet<String>,
    pub(crate) registry: TextdomainRegistry,
    pub(crate) wp_locale: Option<Rc<WpLocale>>,
    pub(crate) switcher: Option<LocaleSwitcher>,
    pub(crate) boot: Boot,
    pub(crate) env: RequestEnv,
    pub(crate) lang_dir: Option<PathBuf>,
}

/// The per-request state handle.
pub fn state(ctx: &Ctx) -> Rc<RefCell<L10nState>> {
    ctx.st::<L10nState>()
}

/// Overrides request facts (`is_admin()`, `$pagenow` ...) used by `determine_locale()`.
/// Call before the first translation of the request.
pub fn set_request_env(ctx: &Ctx, env: RequestEnv) {
    state(ctx).borrow_mut().env = env;
}

/// The current [`RequestEnv`].
pub fn request_env(ctx: &Ctx) -> RequestEnv {
    state(ctx).borrow().env.clone()
}

/// `get_option()` that also works on offline apps (no database): then only the
/// `pre_option_{$name}` / `default_option_{$name}` filters are consulted, which lets unit
/// tests provide option values.
pub fn option(ctx: &Ctx, name: &str) -> Value {
    if ctx.app.has_db() {
        return rf_core::options::get_option(ctx, name);
    }
    let pre = rf_core::hooks::apply_filters(ctx, &format!("pre_option_{name}"), Value::Bool(false), &[json!(name), Value::Bool(false)]);
    let pre = rf_core::hooks::apply_filters(ctx, "pre_option", pre, &[json!(name), Value::Bool(false)]);
    if pre != Value::Bool(false) {
        return pre;
    }
    rf_core::hooks::apply_filters(ctx, &format!("default_option_{name}"), Value::Bool(false), &[json!(name), Value::Bool(false)])
}

/// Whether the bootstrap populated `ctx.env()` (it always sets `$pagenow`). A bare `Ctx`
/// (unit tests, tools) has default flags; then request facts are derived from the path.
fn env_populated(ctx: &Ctx) -> bool {
    !ctx.env().pagenow.is_empty()
}

/// `is_admin()`: a [`set_request_env`] override, else `ctx.is_admin()` (rf-core's
/// [`rf_core::ReqEnv`]); for a never-bootstrapped `Ctx`, requests under `/wp-admin/`.
pub fn is_admin(ctx: &Ctx) -> bool {
    if let Some(v) = state(ctx).borrow().env.is_admin {
        return v;
    }
    if ctx.is_admin() {
        return true;
    }
    if env_populated(ctx) {
        return false;
    }
    ctx.req.path.contains("/wp-admin/") || ctx.req.path.ends_with("/wp-admin")
}

/// `is_network_admin()`: a [`set_request_env`] override, else `ReqEnv::is_network_admin`.
pub fn is_network_admin(ctx: &Ctx) -> bool {
    if let Some(v) = state(ctx).borrow().env.is_network_admin {
        return v;
    }
    ctx.env().is_network_admin
}

/// `wp_installing()`: a [`set_request_env`] override, else `ReqEnv::installing` or the
/// `WP_INSTALLING` constant.
pub fn wp_installing(ctx: &Ctx) -> bool {
    if let Some(v) = state(ctx).borrow().env.installing {
        return v;
    }
    ctx.installing() || ctx.cfg().constant_bool("WP_INSTALLING", false)
}

/// `$pagenow`: a [`set_request_env`] override, else `ReqEnv::pagenow`, else the basename
/// of the requested PHP script.
pub fn pagenow(ctx: &Ctx) -> String {
    if let Some(p) = state(ctx).borrow().env.pagenow.clone() {
        return p;
    }
    {
        let env = ctx.env();
        if !env.pagenow.is_empty() {
            return env.pagenow.clone();
        }
    }
    let path = ctx.req.path.split('?').next().unwrap_or("");
    let base = path.rsplit('/').next().unwrap_or("");
    if base.ends_with(".php") { base.to_string() } else { "index.php".to_string() }
}

/// `wp_is_json_media_type()`.
pub fn wp_is_json_media_type(media_type: &str) -> bool {
    static RE: Lazy<regex::Regex> = Lazy::new(|| {
        regex::Regex::new(r"(?i)(^|\s|,)application/([\w!#\$&\-\^\.\+]+\+)?json(\+oembed)?($|\s|;|,)").unwrap()
    });
    RE.is_match(media_type)
}

/// `wp_is_json_request()`.
pub fn wp_is_json_request(ctx: &Ctx) -> bool {
    if let Some(a) = ctx.req.header("accept")
        && wp_is_json_media_type(a) {
            return true;
        }
    if let Some(c) = ctx.req.header("content-type")
        && wp_is_json_media_type(c) {
            return true;
        }
    false
}

/// `WP_LANG_DIR` (`wp_set_lang_dir()`): the `WP_LANG_DIR` constant, else
/// `WP_CONTENT_DIR/languages` if it exists or `wp-includes/languages` does not, else
/// `ABSPATH/wp-includes/languages`.
pub fn compute_lang_dir(cfg: &rf_core::Config) -> PathBuf {
    if let Some(d) = cfg.constant("WP_LANG_DIR") {
        return PathBuf::from(d);
    }
    let content = cfg.content_dir().join("languages");
    let inc = cfg.includes_dir().join("languages");
    if content.is_dir() || !inc.is_dir() { content } else { inc }
}

/// `WP_LANG_DIR` for this request (as a string without trailing slash).
pub fn wp_lang_dir(ctx: &Ctx) -> String {
    if let Some(d) = ctx.reg::<L10nRegistry>().and_then(|r| r.lang_dir.clone()) {
        return path_str(&d);
    }
    let st = state(ctx);
    if let Some(d) = st.borrow().lang_dir.clone() {
        return path_str(&d);
    }
    let d = compute_lang_dir(ctx.cfg());
    st.borrow_mut().lang_dir = Some(d.clone());
    path_str(&d)
}

pub(crate) fn path_str(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('/').to_string()
}

/// `ABSPATH` (with trailing slash).
pub fn abspath(ctx: &Ctx) -> String {
    format!("{}/", path_str(&ctx.cfg().web_root))
}

/// `WP_PLUGIN_DIR`.
pub fn wp_plugin_dir(ctx: &Ctx) -> String {
    path_str(&ctx.cfg().plugins_dir())
}

/// `WPMU_PLUGIN_DIR`.
pub fn wpmu_plugin_dir(ctx: &Ctx) -> String {
    match ctx.cfg().constant("WPMU_PLUGIN_DIR") {
        Some(d) => d.trim_end_matches('/').to_string(),
        None => path_str(&ctx.cfg().content_dir().join("mu-plugins")),
    }
}

/// `get_theme_root()` (the `theme_root` filter applied; registered extra roots are not
/// consulted — RustFolio uses the single `WP_CONTENT_DIR/themes` root).
pub fn get_theme_root(ctx: &Ctx) -> String {
    let root = path_str(&ctx.cfg().themes_dir());
    rf_core::hooks::apply_filters_str(ctx, "theme_root", root, &[])
}

/// `get_template_directory()`.
pub fn get_template_directory(ctx: &Ctx) -> String {
    let template = rf_core::php::to_php_string(&option(ctx, "template"));
    let template = rf_core::hooks::apply_filters_str(ctx, "template", template, &[]);
    let root = get_theme_root(ctx);
    let dir = format!("{root}/{template}");
    rf_core::hooks::apply_filters_str(ctx, "template_directory", dir, &[json!(template), json!(root)])
}

/// `get_stylesheet_directory()`.
pub fn get_stylesheet_directory(ctx: &Ctx) -> String {
    let stylesheet = rf_core::php::to_php_string(&option(ctx, "stylesheet"));
    let stylesheet = rf_core::hooks::apply_filters_str(ctx, "stylesheet", stylesheet, &[]);
    let root = get_theme_root(ctx);
    let dir = format!("{root}/{stylesheet}");
    rf_core::hooks::apply_filters_str(ctx, "stylesheet_directory", dir, &[json!(stylesheet), json!(root)])
}
