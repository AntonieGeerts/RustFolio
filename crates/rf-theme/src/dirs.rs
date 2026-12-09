//! Theme roots, directories and URIs (theme.php / link-template.php):
//! `register_theme_directory()`, `search_theme_directories()`, `get_theme_roots()`,
//! `get_theme_root()`, `get_theme_root_uri()`, `get_raw_theme_root()`, `get_stylesheet()`,
//! `get_template()`, `get_stylesheet_directory(_uri)`, `get_template_directory(_uri)`,
//! `get_stylesheet_uri()`, `get_locale_stylesheet_uri()`, `locale_stylesheet()`,
//! `get_theme_file_uri()`, `get_parent_theme_file_uri()`, `get_theme_file_path()`,
//! `get_parent_theme_file_path()`, `wp_set_template_globals()`, `is_child_theme()`.

use crate::util::{file_exists, is_dir, scandir};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::options::{get_option, get_option_str, get_site_transient, set_site_transient};
use rf_core::php::truthy;
use rf_core::{AppBuilder, Ctx, Value, json};

/// `$wp_theme_directories` registered at boot (plugins may add more with
/// [`register_theme_directory`]).
#[derive(Debug, Clone, Default)]
pub struct ThemeDirectories {
    pub dirs: Vec<String>,
}

/// Per-request additions to `$wp_theme_directories` and the `search_theme_directories()` cache.
#[derive(Default)]
struct DirState {
    extra: Vec<String>,
    found: Option<IndexMap<String, FoundTheme>>,
}

/// One entry of `search_theme_directories()`.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundTheme {
    /// `theme_file`, e.g. `twentytwentyfive/style.css`.
    pub theme_file: String,
    /// `theme_root` (absolute).
    pub theme_root: String,
}

/// `WP_CONTENT_DIR`.
pub fn wp_content_dir(ctx: &Ctx) -> String {
    ctx.cfg().content_dir().to_string_lossy().into_owned()
}

/// `ABSPATH` (with a trailing slash).
pub fn abspath(ctx: &Ctx) -> String {
    rf_core::util::trailingslashit(&ctx.cfg().web_root.to_string_lossy())
}

/// `register_theme_directory( $directory )` at boot. Relative directories are resolved
/// against `WP_CONTENT_DIR`; returns false when the directory does not exist.
pub fn register_theme_directory(b: &mut AppBuilder, directory: &str) -> bool {
    let content_dir = b.cfg.content_dir().to_string_lossy().into_owned();
    let Some(dir) = resolve_theme_directory(&content_dir, directory) else { return false };
    let reg = b.registry::<ThemeDirectories>();
    // wp-settings.php registers `get_theme_root()` (WP_CONTENT_DIR/themes) before plugins
    // load: keep it first.
    let default_root = format!("{content_dir}/themes");
    if reg.dirs.is_empty() && dir != default_root {
        reg.dirs.push(default_root);
    }
    if !dir.is_empty() && !reg.dirs.contains(&dir) {
        reg.dirs.push(dir);
    }
    true
}

/// `register_theme_directory( $directory )` during a request.
pub fn register_theme_directory_at_request(ctx: &Ctx, directory: &str) -> bool {
    let Some(dir) = resolve_theme_directory(&wp_content_dir(ctx), directory) else { return false };
    if !dir.is_empty() && !theme_directories(ctx).contains(&dir) {
        ctx.st::<DirState>().borrow_mut().extra.push(dir);
    }
    true
}

fn resolve_theme_directory(content_dir: &str, directory: &str) -> Option<String> {
    let mut directory = directory.to_string();
    if !file_exists(&directory) {
        directory = format!("{content_dir}/{directory}");
        if !file_exists(&directory) {
            return None;
        }
    }
    Some(rf_core::util::untrailingslashit(&directory))
}

/// `$wp_theme_directories`: the boot registrations (defaulting to `get_theme_root()`, i.e.
/// `WP_CONTENT_DIR/themes`, like wp-settings.php) plus request additions.
pub fn theme_directories(ctx: &Ctx) -> Vec<String> {
    let mut dirs = match ctx.reg::<ThemeDirectories>() {
        Some(r) if !r.dirs.is_empty() => r.dirs.clone(),
        _ => vec![format!("{}/themes", wp_content_dir(ctx))],
    };
    for d in &ctx.st::<DirState>().borrow().extra {
        if !dirs.contains(d) {
            dirs.push(d.clone());
        }
    }
    dirs
}

/// `search_theme_directories( $force )` — every directory containing a `style.css`
/// (one level of nesting allowed), keyed by stylesheet. Also maintains the `theme_roots`
/// site transient exactly like WordPress.
pub fn search_theme_directories(ctx: &Ctx, force: bool) -> IndexMap<String, FoundTheme> {
    if !force && let Some(f) = ctx.st::<DirState>().borrow().found.clone() {
        return f;
    }
    let dirs = theme_directories(ctx);
    let content_dir = wp_content_dir(ctx);
    // Relative theme roots: "/themes" for roots inside WP_CONTENT_DIR.
    let mut relative_theme_roots: IndexMap<String, String> = IndexMap::new();
    for theme_root in &dirs {
        if theme_root.starts_with(&content_dir) {
            relative_theme_roots.insert(theme_root.replacen(&content_dir, "", 1), theme_root.clone());
        } else {
            relative_theme_roots.insert(theme_root.clone(), theme_root.clone());
        }
    }
    let mut found: IndexMap<String, FoundTheme> = IndexMap::new();
    let cache_expiration = apply_filters(ctx, "wp_cache_themes_persistently", Value::Bool(false), &[json!("search_theme_directories")]);
    let mut expiration = 30 * 60;
    if truthy(&cache_expiration) {
        if let Value::Object(cached_roots) = get_site_transient(ctx, "theme_roots") {
            for (theme_dir, theme_root) in cached_roots {
                let theme_root = rf_core::php::to_php_string(&theme_root);
                let Some(abs) = relative_theme_roots.get(&theme_root) else { continue };
                found.insert(theme_dir.clone(), FoundTheme { theme_file: format!("{theme_dir}/style.css"), theme_root: abs.clone() });
            }
            ctx.st::<DirState>().borrow_mut().found = Some(found.clone());
            return found;
        }
        if let Some(n) = cache_expiration.as_i64() {
            expiration = n;
        }
    }
    for theme_root in &dirs {
        let Some(entries) = scandir(theme_root) else {
            tracing::warn!("search_theme_directories(): {theme_root} is not readable");
            continue;
        };
        for dir in entries {
            if !is_dir(&format!("{theme_root}/{dir}")) || dir.starts_with('.') || dir == "CVS" {
                continue;
            }
            if file_exists(&format!("{theme_root}/{dir}/style.css")) {
                found.insert(dir.clone(), FoundTheme { theme_file: format!("{dir}/style.css"), theme_root: theme_root.clone() });
            } else {
                let mut found_theme = false;
                let Some(sub_dirs) = scandir(&format!("{theme_root}/{dir}")) else {
                    tracing::warn!("search_theme_directories(): {theme_root}/{dir} is not readable");
                    continue;
                };
                for sub_dir in sub_dirs {
                    // WordPress checks `$dir[0]` (not `$sub_dir[0]`) here.
                    if !is_dir(&format!("{theme_root}/{dir}/{sub_dir}")) || dir.starts_with('.') || dir == "CVS" {
                        continue;
                    }
                    if !file_exists(&format!("{theme_root}/{dir}/{sub_dir}/style.css")) {
                        continue;
                    }
                    found.insert(
                        format!("{dir}/{sub_dir}"),
                        FoundTheme { theme_file: format!("{dir}/{sub_dir}/style.css"), theme_root: theme_root.clone() },
                    );
                    found_theme = true;
                }
                if !found_theme {
                    found.insert(dir.clone(), FoundTheme { theme_file: format!("{dir}/style.css"), theme_root: theme_root.clone() });
                }
            }
        }
    }
    // asort( $found_themes ): sort by value (theme_file, then theme_root), keeping keys.
    found.sort_by(|_, a, _, b| (a.theme_file.as_str(), a.theme_root.as_str()).cmp(&(b.theme_file.as_str(), b.theme_root.as_str())));
    let flipped: IndexMap<String, String> = relative_theme_roots.iter().map(|(k, v)| (v.clone(), k.clone())).collect();
    let mut theme_roots = rf_core::Map::new();
    for (theme_dir, data) in &found {
        let rel = flipped.get(&data.theme_root).cloned().unwrap_or_default();
        theme_roots.insert(theme_dir.clone(), Value::String(rel));
    }
    let theme_roots = Value::Object(theme_roots);
    if ctx.app.has_db() && get_site_transient(ctx, "theme_roots") != theme_roots {
        let _ = set_site_transient(ctx, "theme_roots", theme_roots, expiration);
    }
    ctx.st::<DirState>().borrow_mut().found = Some(found.clone());
    found
}

/// `get_theme_roots()`: `/themes` with a single theme directory, else the `theme_roots`
/// site transient (stylesheet → relative root).
pub fn get_theme_roots(ctx: &Ctx) -> Value {
    if theme_directories(ctx).len() <= 1 {
        return Value::String("/themes".into());
    }
    let mut roots = get_site_transient(ctx, "theme_roots");
    if roots == Value::Bool(false) || roots.is_null() {
        search_theme_directories(ctx, true);
        roots = get_site_transient(ctx, "theme_roots");
    }
    roots
}

/// `get_raw_theme_root( $stylesheet_or_template, $skip_cache )`. `None` = PHP `false`.
pub fn get_raw_theme_root(ctx: &Ctx, stylesheet_or_template: &str, skip_cache: bool) -> Option<String> {
    if theme_directories(ctx).len() <= 1 {
        return Some("/themes".into());
    }
    let mut theme_root = Value::Bool(false);
    if !skip_cache {
        if get_option_str(ctx, "stylesheet") == stylesheet_or_template {
            theme_root = get_option(ctx, "stylesheet_root");
        } else if get_option_str(ctx, "template") == stylesheet_or_template {
            theme_root = get_option(ctx, "template_root");
        }
    }
    if !truthy(&theme_root)
        && let Value::Object(roots) = get_theme_roots(ctx)
        && let Some(r) = roots.get(stylesheet_or_template).filter(|v| truthy(v))
    {
        theme_root = r.clone();
    }
    truthy(&theme_root).then(|| rf_core::php::to_php_string(&theme_root))
}

/// `get_theme_root( $stylesheet_or_template )`.
pub fn get_theme_root(ctx: &Ctx, stylesheet_or_template: &str) -> String {
    let dirs = theme_directories(ctx);
    let mut theme_root = String::new();
    if !stylesheet_or_template.is_empty()
        && let Some(r) = get_raw_theme_root(ctx, stylesheet_or_template, false)
        && !r.is_empty()
    {
        // Always prepend WP_CONTENT_DIR unless the root currently registered as a theme directory.
        theme_root = if dirs.contains(&r) { r } else { format!("{}{r}", wp_content_dir(ctx)) };
    }
    if theme_root.is_empty() {
        theme_root = format!("{}/themes", wp_content_dir(ctx));
    }
    apply_filters_str(ctx, "theme_root", theme_root, &[])
}

/// `get_theme_root_uri( $stylesheet_or_template, $theme_root )`.
pub fn get_theme_root_uri(ctx: &Ctx, stylesheet_or_template: &str, theme_root: &str) -> String {
    let mut theme_root = theme_root.to_string();
    if !stylesheet_or_template.is_empty() && theme_root.is_empty() {
        theme_root = get_raw_theme_root(ctx, stylesheet_or_template, false).unwrap_or_default();
    }
    let uri = if !stylesheet_or_template.is_empty() && !theme_root.is_empty() {
        if theme_directories(ctx).contains(&theme_root) {
            let content_dir = wp_content_dir(ctx);
            let abs = abspath(ctx);
            let plugin_dir = ctx.cfg().plugins_dir().to_string_lossy().into_owned();
            let mu_dir = format!("{content_dir}/mu-plugins");
            if theme_root.starts_with(&content_dir) {
                rf_core::links::content_url(ctx, &theme_root.replacen(&content_dir, "", 1))
            } else if theme_root.starts_with(&abs) {
                rf_core::links::site_url(ctx, &theme_root.replacen(&abs, "", 1))
            } else if theme_root.starts_with(&plugin_dir) || theme_root.starts_with(&mu_dir) {
                rf_core::links::plugins_url(ctx, &crate::util::basename(&theme_root), "")
            } else {
                theme_root.clone()
            }
        } else {
            rf_core::links::content_url(ctx, &theme_root)
        }
    } else {
        rf_core::links::content_url(ctx, "themes")
    };
    apply_filters_str(ctx, "theme_root_uri", uri, &[json!(get_option_str(ctx, "siteurl")), json!(stylesheet_or_template)])
}

/// `get_stylesheet()`.
pub fn get_stylesheet(ctx: &Ctx) -> String {
    let opt = if ctx.app.has_db() { get_option_str(ctx, "stylesheet") } else { String::new() };
    apply_filters_str(ctx, "stylesheet", opt, &[])
}

/// `get_template()`.
pub fn get_template(ctx: &Ctx) -> String {
    let opt = if ctx.app.has_db() { get_option_str(ctx, "template") } else { String::new() };
    apply_filters_str(ctx, "template", opt, &[])
}

/// `get_stylesheet_directory()`.
pub fn get_stylesheet_directory(ctx: &Ctx) -> String {
    let stylesheet = get_stylesheet(ctx);
    let theme_root = get_theme_root(ctx, &stylesheet);
    let dir = format!("{theme_root}/{stylesheet}");
    apply_filters_str(ctx, "stylesheet_directory", dir, &[json!(stylesheet), json!(theme_root)])
}

/// `get_template_directory()`.
pub fn get_template_directory(ctx: &Ctx) -> String {
    let template = get_template(ctx);
    let theme_root = get_theme_root(ctx, &template);
    let dir = format!("{theme_root}/{template}");
    apply_filters_str(ctx, "template_directory", dir, &[json!(template), json!(theme_root)])
}

fn encode_dir(s: &str) -> String {
    rf_core::util::rawurlencode(s).replace("%2F", "/")
}

/// `get_stylesheet_directory_uri()`.
pub fn get_stylesheet_directory_uri(ctx: &Ctx) -> String {
    let stylesheet = encode_dir(&get_stylesheet(ctx));
    let theme_root_uri = get_theme_root_uri(ctx, &stylesheet, "");
    let uri = format!("{theme_root_uri}/{stylesheet}");
    apply_filters_str(ctx, "stylesheet_directory_uri", uri, &[json!(stylesheet), json!(theme_root_uri)])
}

/// `get_template_directory_uri()`.
pub fn get_template_directory_uri(ctx: &Ctx) -> String {
    let template = encode_dir(&get_template(ctx));
    let theme_root_uri = get_theme_root_uri(ctx, &template, "");
    let uri = format!("{theme_root_uri}/{template}");
    apply_filters_str(ctx, "template_directory_uri", uri, &[json!(template), json!(theme_root_uri)])
}

/// `get_stylesheet_uri()`.
pub fn get_stylesheet_uri(ctx: &Ctx) -> String {
    let dir_uri = get_stylesheet_directory_uri(ctx);
    let uri = format!("{dir_uri}/style.css");
    apply_filters_str(ctx, "stylesheet_uri", uri, &[json!(dir_uri)])
}

/// `get_locale_stylesheet_uri()`.
pub fn get_locale_stylesheet_uri(ctx: &Ctx) -> String {
    let dir_uri = get_stylesheet_directory_uri(ctx);
    let dir = get_stylesheet_directory(ctx);
    let locale = rf_l10n::get_locale(ctx);
    let text_direction = rf_l10n::wp_locale(ctx).text_direction.clone();
    let uri = if file_exists(&format!("{dir}/{locale}.css")) {
        format!("{dir_uri}/{locale}.css")
    } else if !text_direction.is_empty() && file_exists(&format!("{dir}/{text_direction}.css")) {
        format!("{dir_uri}/{text_direction}.css")
    } else {
        String::new()
    };
    apply_filters_str(ctx, "locale_stylesheet_uri", uri, &[json!(dir_uri)])
}

/// `locale_stylesheet()` — echoes the locale stylesheet `<link>` if there is one.
pub fn locale_stylesheet(ctx: &Ctx) {
    let stylesheet = get_locale_stylesheet_uri(ctx);
    if stylesheet.is_empty() {
        return;
    }
    ctx.echo(&format!("<link rel=\"stylesheet\" href=\"{stylesheet}\" media=\"screen\" />"));
}

/// `get_theme_file_uri( $file )`.
pub fn get_theme_file_uri(ctx: &Ctx, file: &str) -> String {
    let file = file.trim_start_matches('/');
    let stylesheet_directory = get_stylesheet_directory(ctx);
    let url = if file.is_empty() {
        get_stylesheet_directory_uri(ctx)
    } else if get_template_directory(ctx) != stylesheet_directory && file_exists(&format!("{stylesheet_directory}/{file}")) {
        format!("{}/{file}", get_stylesheet_directory_uri(ctx))
    } else {
        format!("{}/{file}", get_template_directory_uri(ctx))
    };
    apply_filters_str(ctx, "theme_file_uri", url, &[json!(file)])
}

/// `get_parent_theme_file_uri( $file )`.
pub fn get_parent_theme_file_uri(ctx: &Ctx, file: &str) -> String {
    let file = file.trim_start_matches('/');
    let url = if file.is_empty() { get_template_directory_uri(ctx) } else { format!("{}/{file}", get_template_directory_uri(ctx)) };
    apply_filters_str(ctx, "parent_theme_file_uri", url, &[json!(file)])
}

/// `get_theme_file_path( $file )`.
pub fn get_theme_file_path(ctx: &Ctx, file: &str) -> String {
    let file = file.trim_start_matches('/');
    let stylesheet_directory = get_stylesheet_directory(ctx);
    let template_directory = get_template_directory(ctx);
    let path = if file.is_empty() {
        stylesheet_directory
    } else if stylesheet_directory != template_directory && file_exists(&format!("{stylesheet_directory}/{file}")) {
        format!("{stylesheet_directory}/{file}")
    } else {
        format!("{template_directory}/{file}")
    };
    apply_filters_str(ctx, "theme_file_path", path, &[json!(file)])
}

/// `get_parent_theme_file_path( $file )`.
pub fn get_parent_theme_file_path(ctx: &Ctx, file: &str) -> String {
    let file = file.trim_start_matches('/');
    let path = if file.is_empty() { get_template_directory(ctx) } else { format!("{}/{file}", get_template_directory(ctx)) };
    apply_filters_str(ctx, "parent_theme_file_path", path, &[json!(file)])
}

/// `$wp_stylesheet_path` / `$wp_template_path`.
#[derive(Debug, Clone, Default)]
pub struct TemplateGlobals {
    pub stylesheet_path: Option<String>,
    pub template_path: Option<String>,
}

/// `wp_set_template_globals()`.
pub fn wp_set_template_globals(ctx: &Ctx) {
    let ss = get_stylesheet_directory(ctx);
    let tp = get_template_directory(ctx);
    let st = ctx.st::<TemplateGlobals>();
    let mut g = st.borrow_mut();
    g.stylesheet_path = Some(ss);
    g.template_path = Some(tp);
}

/// The template globals (`$wp_stylesheet_path`, `$wp_template_path`).
/// Initialized on first use when wp-settings.php's `wp_set_template_globals()` call has not
/// happened yet in this request.
pub fn template_globals(ctx: &Ctx) -> TemplateGlobals {
    let unset = {
        let g = ctx.st::<TemplateGlobals>();
        let g = g.borrow();
        g.stylesheet_path.is_none() && g.template_path.is_none()
    };
    if unset {
        wp_set_template_globals(ctx);
    }
    ctx.st::<TemplateGlobals>().borrow().clone()
}

/// `is_child_theme()`.
pub fn is_child_theme(ctx: &Ctx) -> bool {
    let g = template_globals(ctx);
    g.stylesheet_path != g.template_path
}

/// `wp_get_active_and_valid_themes()`: the child theme directory (if any) then the
/// template directory; empty while installing (unless on `wp-activate.php`).
pub fn wp_get_active_and_valid_themes(ctx: &Ctx) -> Vec<String> {
    if ctx.installing() && ctx.env().pagenow != "wp-activate.php" {
        return Vec::new();
    }
    let g = template_globals(ctx);
    let mut themes = Vec::new();
    if g.stylesheet_path != g.template_path
        && let Some(s) = g.stylesheet_path.clone()
    {
        themes.push(s);
    }
    themes.push(g.template_path.unwrap_or_default());
    themes
}
