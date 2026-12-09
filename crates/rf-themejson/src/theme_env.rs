//! The active-theme environment needed by theme.json code.
//!
//! RustFolio's full `WP_Theme` port lives in a later crate; theme.json only needs a handful
//! of facts about the active theme (directories, URIs, theme supports, whether it is a block
//! theme). [`ThemeEnv`] carries those facts. By default it is derived per request from the
//! `stylesheet` / `template` options and `ctx.cfg().themes_dir()`; other crates may install
//! a fully populated environment with [`set_theme_env`] (for example after running a classic
//! theme's `add_theme_support()` calls).

use indexmap::IndexMap;
use rf_core::hooks::apply_filters_str;
use rf_core::options::get_option_str;
use rf_core::{Ctx, Value, json};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Facts about the active theme (a slice of `WP_Theme`).
#[derive(Debug, Clone, Default)]
pub struct ThemeEnv {
    /// `get_stylesheet()`.
    pub stylesheet: String,
    /// `get_template()`.
    pub template: String,
    /// `get_stylesheet_directory()`.
    pub stylesheet_dir: PathBuf,
    /// `get_template_directory()`.
    pub template_dir: PathBuf,
    /// `get_stylesheet_directory_uri()`.
    pub stylesheet_uri: String,
    /// `get_template_directory_uri()`.
    pub template_uri: String,
    /// `wp_get_theme()->get( 'TextDomain' )`.
    pub text_domain: String,
    /// `$_wp_theme_features`: feature → stored value (`true` or the args array).
    pub theme_supports: IndexMap<String, Value>,
}

impl ThemeEnv {
    /// Builds the environment for a theme directory pair the way WordPress resolves it.
    pub fn from_dirs(ctx: &Ctx, themes_dir: &Path, stylesheet: &str, template: &str) -> Self {
        let theme_root_uri = rf_core::links::content_url(ctx, "/themes");
        let theme_root_uri = apply_filters_str(
            ctx,
            "theme_root_uri",
            theme_root_uri,
            &[json!(get_option_str(ctx, "siteurl")), json!(stylesheet)],
        );
        let enc = |s: &str| rf_core::util::rawurlencode(s).replace("%2F", "/");
        let ss_enc = enc(stylesheet);
        let tp_enc = enc(template);
        let stylesheet_uri = format!("{theme_root_uri}/{ss_enc}");
        let stylesheet_uri = apply_filters_str(
            ctx,
            "stylesheet_directory_uri",
            stylesheet_uri,
            &[json!(ss_enc), json!(theme_root_uri)],
        );
        let template_uri = format!("{theme_root_uri}/{tp_enc}");
        let template_uri = apply_filters_str(
            ctx,
            "template_directory_uri",
            template_uri,
            &[json!(tp_enc), json!(theme_root_uri)],
        );
        let stylesheet_dir = themes_dir.join(stylesheet);
        let template_dir = themes_dir.join(template);
        let text_domain = read_style_header(&stylesheet_dir, "Text Domain")
            .unwrap_or_else(|| stylesheet.to_string());
        let mut env = ThemeEnv {
            stylesheet: stylesheet.to_string(),
            template: template.to_string(),
            stylesheet_dir,
            template_dir,
            stylesheet_uri,
            template_uri,
            text_domain,
            theme_supports: IndexMap::new(),
        };
        env.add_default_theme_supports();
        env
    }

    /// `WP_Theme::is_block_theme()`.
    pub fn is_block_theme(&self) -> bool {
        ["templates/index.html", "block-templates/index.html"]
            .iter()
            .any(|f| self.file_path(f).is_file())
    }

    /// `WP_Theme::get_file_path( $file )` (child first, then parent).
    pub fn file_path(&self, file: &str) -> PathBuf {
        let file = file.trim_start_matches('/');
        let child = self.stylesheet_dir.join(file);
        if self.stylesheet_dir != self.template_dir && child.exists() {
            child
        } else {
            self.template_dir.join(file)
        }
    }

    /// `wp_get_theme()->parent()->get( 'TextDomain' )` (the theme's own domain without a parent).
    pub fn template_text_domain(&self, _ctx: &Ctx) -> String {
        if !self.has_parent() {
            return self.text_domain.clone();
        }
        read_style_header(&self.template_dir, "Text Domain")
            .unwrap_or_else(|| self.template.clone())
    }

    /// Whether the active theme has a parent (`wp_get_theme()->parent()`).
    pub fn has_parent(&self) -> bool {
        self.stylesheet != self.template
    }

    /// `_add_default_theme_supports()` (block themes only).
    pub fn add_default_theme_supports(&mut self) {
        if !self.is_block_theme() {
            return;
        }
        self.add_theme_support("post-thumbnails", None);
        self.add_theme_support("responsive-embeds", None);
        self.add_theme_support("editor-styles", None);
        self.add_theme_support(
            "html5",
            Some(vec![json!([
                "comment-form",
                "comment-list",
                "search-form",
                "gallery",
                "caption",
                "style",
                "script"
            ])]),
        );
        self.add_theme_support("automatic-feed-links", None);
    }

    /// `add_theme_support( $feature, ...$args )` (simplified storage: `true` or the args list).
    pub fn add_theme_support(&mut self, feature: &str, args: Option<Vec<Value>>) {
        let v = match args {
            None => Value::Bool(true),
            Some(a) => Value::Array(a),
        };
        self.theme_supports.insert(feature.to_string(), v);
    }

    /// `remove_theme_support( $feature )`.
    pub fn remove_theme_support(&mut self, feature: &str) {
        self.theme_supports.shift_remove(feature);
    }

    /// `get_theme_support( $feature )` (false when unsupported).
    pub fn get_theme_support(&self, feature: &str) -> Value {
        self.theme_supports
            .get(feature)
            .cloned()
            .unwrap_or(Value::Bool(false))
    }

    /// `current_theme_supports( $feature )` without the per-feature argument checks.
    pub fn current_theme_supports(&self, feature: &str) -> bool {
        self.theme_supports.contains_key(feature)
    }
}

static TEXT_DOMAIN_HEADER: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
    regex::Regex::new(r"(?mi)^(?:[ \t]*<\?php)?[ \t/*#@]*Text Domain:(.*)$").expect("valid regex")
});

/// Reads a header from the theme's `style.css` (`get_file_data()` semantics, simplified).
fn read_style_header(dir: &Path, header: &str) -> Option<String> {
    let content = std::fs::read(dir.join("style.css")).ok()?;
    let content = String::from_utf8_lossy(&content[..content.len().min(8192)]).replace('\r', "\n");
    let compiled;
    let re = if header == "Text Domain" {
        &*TEXT_DOMAIN_HEADER
    } else {
        compiled = regex::Regex::new(&format!(r"(?mi)^(?:[ \t]*<\?php)?[ \t/*#@]*{}:(.*)$", regex::escape(header))).ok()?;
        &compiled
    };
    let v = re.captures(&content)?.get(1)?.as_str();
    let v = v.trim();
    let v = v.strip_suffix("*/").unwrap_or(v).trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

#[derive(Default)]
struct ThemeEnvState {
    env: Option<Rc<ThemeEnv>>,
    /// `WP_Theme::is_block_theme()` of `env` (computed once per environment).
    is_block_theme: Option<bool>,
}

/// Key of an App-level cached theme environment: everything [`ThemeEnv::from_dirs`]
/// depends on when none of its URI filters is hooked.
#[derive(Clone, PartialEq, Eq, Hash)]
struct ThemeEnvKey {
    themes_dir: PathBuf,
    stylesheet: String,
    template: String,
    theme_root_uri: String,
}

/// A derived environment shared by all requests of the App.
struct CachedThemeEnv {
    env: ThemeEnv,
    is_block_theme: bool,
}

/// App-level cache of derived theme environments (installed by [`crate::register`]).
///
/// Building a [`ThemeEnv`] reads the theme's `style.css` and probes its templates; it only
/// changes when the active theme (the `stylesheet`/`template` options or filters), the
/// themes directory or the content URL change, which are all part of the key — switching
/// themes therefore builds (and caches) a new environment. Requests that hook
/// `theme_root_uri`, `stylesheet_directory_uri` or `template_directory_uri`, and
/// `WP_DEVELOPMENT_MODE=theme`, always build a fresh one.
#[derive(Default)]
pub struct ThemeEnvCache {
    map: std::sync::Mutex<std::collections::HashMap<ThemeEnvKey, std::sync::Arc<CachedThemeEnv>>>,
}

impl ThemeEnvCache {
    /// Drop every cached environment (e.g. after a theme's files changed on disk).
    pub fn clear(&self) {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Number of cached environments.
    pub fn len(&self) -> usize {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

const URI_FILTERS: [&str; 3] = ["theme_root_uri", "stylesheet_directory_uri", "template_directory_uri"];

/// The active theme environment for this request (derived from options unless overridden).
pub fn theme_env(ctx: &Ctx) -> Rc<ThemeEnv> {
    let st = ctx.st::<ThemeEnvState>();
    if let Some(e) = st.borrow().env.clone() {
        return e;
    }
    let stylesheet = apply_filters_str(ctx, "stylesheet", get_option_str(ctx, "stylesheet"), &[]);
    let template = apply_filters_str(ctx, "template", get_option_str(ctx, "template"), &[]);
    let template = if template.is_empty() {
        stylesheet.clone()
    } else {
        template
    };
    let themes_dir = ctx.cfg().themes_dir();
    let cache = ctx.reg::<ThemeEnvCache>().filter(|_| {
        !URI_FILTERS.iter().any(|t| rf_core::hooks::has_filter(ctx, t)) && !wp_is_development_mode(ctx, "theme")
    });
    let (env, is_block) = match cache {
        Some(cache) => {
            let key = ThemeEnvKey {
                themes_dir: themes_dir.clone(),
                stylesheet: stylesheet.clone(),
                template: template.clone(),
                theme_root_uri: rf_core::links::content_url(ctx, "/themes"),
            };
            let hit = cache.map.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
            let cached = match hit {
                Some(c) => c,
                None => {
                    let env = ThemeEnv::from_dirs(ctx, &themes_dir, &stylesheet, &template);
                    let is_block_theme = env.is_block_theme();
                    let c = std::sync::Arc::new(CachedThemeEnv { env, is_block_theme });
                    cache.map.lock().unwrap_or_else(|e| e.into_inner()).insert(key, c.clone());
                    c
                }
            };
            (Rc::new(cached.env.clone()), Some(cached.is_block_theme))
        }
        None => (Rc::new(ThemeEnv::from_dirs(ctx, &themes_dir, &stylesheet, &template)), None),
    };
    let mut s = st.borrow_mut();
    s.env = Some(env.clone());
    s.is_block_theme = is_block;
    env
}

/// `WP_Theme::is_block_theme()` of the request's environment (cached per environment).
fn env_is_block_theme(ctx: &Ctx) -> bool {
    let env = theme_env(ctx);
    let st = ctx.st::<ThemeEnvState>();
    if let Some(b) = st.borrow().is_block_theme {
        return b;
    }
    let b = env.is_block_theme();
    st.borrow_mut().is_block_theme = Some(b);
    b
}

/// Installs a theme environment for the rest of the request (and clears derived caches).
pub fn set_theme_env(ctx: &Ctx, env: ThemeEnv) {
    {
        let st = ctx.st::<ThemeEnvState>();
        let mut st = st.borrow_mut();
        st.env = Some(Rc::new(env));
        st.is_block_theme = None;
    }
    ctx.st::<ThemeHasJsonCache>().borrow_mut().0.clear();
}

/// Mutates the active theme environment in place (e.g. to `add_theme_support()`).
pub fn update_theme_env(ctx: &Ctx, f: impl FnOnce(&mut ThemeEnv)) {
    let mut env = (*theme_env(ctx)).clone();
    let unchanged_dirs = |e: &ThemeEnv, o: &ThemeEnv| e.stylesheet_dir == o.stylesheet_dir && e.template_dir == o.template_dir;
    let before = env.clone();
    f(&mut env);
    let keep = unchanged_dirs(&env, &before).then(|| ctx.st::<ThemeEnvState>().borrow().is_block_theme).flatten();
    set_theme_env(ctx, env);
    ctx.st::<ThemeEnvState>().borrow_mut().is_block_theme = keep;
}

#[derive(Default)]
struct ThemeHasJsonCache(std::collections::HashMap<String, bool>);

/// `get_stylesheet()`.
pub fn get_stylesheet(ctx: &Ctx) -> String {
    theme_env(ctx).stylesheet.clone()
}

/// `get_template()`.
pub fn get_template(ctx: &Ctx) -> String {
    theme_env(ctx).template.clone()
}

/// `get_stylesheet_directory()`.
pub fn get_stylesheet_directory(ctx: &Ctx) -> PathBuf {
    theme_env(ctx).stylesheet_dir.clone()
}

/// `get_template_directory()`.
pub fn get_template_directory(ctx: &Ctx) -> PathBuf {
    theme_env(ctx).template_dir.clone()
}

/// `get_theme_file_uri( $file )`.
pub fn get_theme_file_uri(ctx: &Ctx, file: &str) -> String {
    let env = theme_env(ctx);
    let file = file.trim_start_matches('/');
    let url = if file.is_empty() {
        env.stylesheet_uri.clone()
    } else if env.stylesheet_dir != env.template_dir && env.stylesheet_dir.join(file).exists() {
        format!("{}/{file}", env.stylesheet_uri)
    } else {
        format!("{}/{file}", env.template_uri)
    };
    apply_filters_str(ctx, "theme_file_uri", url, &[json!(file)])
}

/// `get_theme_file_path( $file )`.
pub fn get_theme_file_path(ctx: &Ctx, file: &str) -> String {
    let env = theme_env(ctx);
    let file = file.trim_start_matches('/');
    let path = if file.is_empty() {
        env.stylesheet_dir.to_string_lossy().into_owned()
    } else if env.stylesheet_dir != env.template_dir && env.stylesheet_dir.join(file).exists() {
        format!("{}/{file}", env.stylesheet_dir.to_string_lossy())
    } else {
        format!("{}/{file}", env.template_dir.to_string_lossy())
    };
    apply_filters_str(ctx, "theme_file_path", path, &[json!(file)])
}

/// `wp_get_theme()->get_file_path( $file )`: the child theme's file when it exists, else the
/// parent's, passed through the `theme_file_path` filter.
pub fn wp_theme_get_file_path(ctx: &Ctx, file: &str) -> PathBuf {
    let env = theme_env(ctx);
    let file = file.trim_start_matches('/');
    let path = if file.is_empty() {
        env.stylesheet_dir.clone()
    } else {
        env.file_path(file)
    };
    PathBuf::from(apply_filters_str(
        ctx,
        "theme_file_path",
        path.to_string_lossy().into_owned(),
        &[json!(file)],
    ))
}

/// `wp_get_theme()->parent()->get_file_path( $file )` (`None` without a parent theme).
pub fn wp_theme_parent_get_file_path(ctx: &Ctx, file: &str) -> Option<PathBuf> {
    let env = theme_env(ctx);
    if !env.has_parent() {
        return None;
    }
    let file = file.trim_start_matches('/');
    let path = if file.is_empty() {
        env.template_dir.clone()
    } else {
        env.template_dir.join(file)
    };
    Some(PathBuf::from(apply_filters_str(
        ctx,
        "theme_file_path",
        path.to_string_lossy().into_owned(),
        &[json!(file)],
    )))
}

/// `current_theme_supports( $feature )` — includes the
/// `current_theme_supports-{$feature}` filter, like WordPress.
pub fn current_theme_supports(ctx: &Ctx, feature: &str) -> bool {
    current_theme_supports_args(ctx, feature, &[])
}

/// `current_theme_supports( $feature, ...$args )`: the per-feature argument checks
/// (`post-thumbnails` post types, `html5`/`post-formats` types, `custom-logo`/
/// `custom-header`/`custom-background` capabilities) and the
/// `current_theme_supports-{$feature}` filter (`true, $args, $_wp_theme_features[ $feature ]`).
pub fn current_theme_supports_args(ctx: &Ctx, feature: &str, args: &[Value]) -> bool {
    if feature == "custom-header-uploads" {
        return current_theme_supports_args(ctx, "custom-header", &[json!("uploads")]);
    }
    let env = theme_env(ctx);
    let Some(stored) = env.theme_supports.get(feature).cloned() else {
        return false;
    };
    let first_arg = || match &stored {
        Value::Array(a) => a.first().cloned(),
        Value::Object(m) => m.get("0").cloned(),
        _ => None,
    };
    let in_first = |needle: &Value| {
        first_arg().is_some_and(|list| match list {
            Value::Array(a) => a.contains(needle),
            Value::Object(m) => m.values().any(|v| v == needle),
            _ => false,
        })
    };
    if !args.is_empty() {
        match feature {
            "post-thumbnails" => {
                if stored == Value::Bool(true) {
                    return true;
                }
                return in_first(&args[0]);
            }
            "html5" | "post-formats" => return in_first(&args[0]),
            "custom-logo" | "custom-header" | "custom-background" => {
                let key = rf_core::php::to_php_string(&args[0]);
                return first_arg().is_some_and(|f| match f {
                    Value::Object(m) => m.get(&key).is_some_and(rf_core::php::truthy),
                    Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)).is_some_and(rf_core::php::truthy),
                    _ => false,
                });
            }
            _ => {}
        }
    }
    let tag = format!("current_theme_supports-{feature}");
    if !rf_core::hooks::has_filter(ctx, &tag) {
        return true;
    }
    rf_core::php::truthy(&rf_core::hooks::apply_filters(ctx, &tag, Value::Bool(true), &[Value::Array(args.to_vec()), stored]))
}

/// `get_theme_support( $feature )`.
pub fn get_theme_support(ctx: &Ctx, feature: &str) -> Value {
    theme_env(ctx).get_theme_support(feature)
}

/// `wp_is_block_theme()`.
pub fn wp_is_block_theme(ctx: &Ctx) -> bool {
    if !rf_core::hooks::has_filter(ctx, "theme_file_path") {
        return env_is_block_theme(ctx);
    }
    // WP_Theme::is_block_theme() resolves the index templates through get_file_path().
    ["templates/index.html", "block-templates/index.html"]
        .iter()
        .any(|f| wp_theme_get_file_path(ctx, f).is_file())
}

/// `wp_get_development_mode()`.
pub fn wp_get_development_mode(ctx: &Ctx) -> String {
    let mode = ctx.cfg().constant("WP_DEVELOPMENT_MODE").unwrap_or("");
    if ["core", "plugin", "theme", "all", ""].contains(&mode) {
        mode.to_string()
    } else {
        String::new()
    }
}

/// `wp_is_development_mode( $mode )`.
pub fn wp_is_development_mode(ctx: &Ctx, mode: &str) -> bool {
    let current = wp_get_development_mode(ctx);
    if current.is_empty() {
        return false;
    }
    current == "all" || current == mode
}

/// `wp_theme_has_theme_json()`.
pub fn wp_theme_has_theme_json(ctx: &Ctx) -> bool {
    let stylesheet = get_stylesheet(ctx);
    let cache = ctx.st::<ThemeHasJsonCache>();
    if !wp_is_development_mode(ctx, "theme")
        && let Some(v) = cache.borrow().0.get(&stylesheet)
    {
        return *v;
    }
    let env = theme_env(ctx);
    let child = env.stylesheet_dir.join("theme.json");
    let path = if env.stylesheet_dir != env.template_dir && child.exists() {
        child
    } else {
        env.template_dir.join("theme.json")
    };
    let path = apply_filters_str(
        ctx,
        "theme_file_path",
        path.to_string_lossy().into_owned(),
        &[json!("theme.json")],
    );
    let has = Path::new(&path).exists();
    cache.borrow_mut().0.insert(stylesheet, has);
    has
}

/// `get_classic_theme_supports_block_editor_settings()`.
pub fn get_classic_theme_supports_block_editor_settings(ctx: &Ctx) -> Value {
    let env = theme_env(ctx);
    let mut s = rf_core::Map::new();
    s.insert(
        "disableCustomColors".into(),
        env.get_theme_support("disable-custom-colors"),
    );
    s.insert(
        "disableCustomFontSizes".into(),
        env.get_theme_support("disable-custom-font-sizes"),
    );
    s.insert(
        "disableCustomGradients".into(),
        env.get_theme_support("disable-custom-gradients"),
    );
    s.insert(
        "disableLayoutStyles".into(),
        env.get_theme_support("disable-layout-styles"),
    );
    s.insert(
        "enableCustomLineHeight".into(),
        env.get_theme_support("custom-line-height"),
    );
    s.insert(
        "enableCustomSpacing".into(),
        env.get_theme_support("custom-spacing"),
    );
    s.insert(
        "enableCustomUnits".into(),
        env.get_theme_support("custom-units"),
    );
    // current( (array) get_theme_support( ... ) ).
    let first = |f: &str| -> Value {
        match env.get_theme_support(f) {
            Value::Array(a) => a.first().cloned().unwrap_or(Value::Bool(false)),
            Value::Object(o) => o.values().next().cloned().unwrap_or(Value::Bool(false)),
            other => other,
        }
    };
    for (feature, key) in [
        ("editor-color-palette", "colors"),
        ("editor-font-sizes", "fontSizes"),
        ("editor-gradient-presets", "gradients"),
        ("editor-spacing-sizes", "spacingSizes"),
    ] {
        let v = first(feature);
        if v != Value::Bool(false) {
            s.insert(key.into(), v);
        }
    }
    Value::Object(s)
}
