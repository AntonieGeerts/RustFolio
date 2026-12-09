//! `WP_Theme` (wp-includes/class-wp-theme.php).
//!
//! A theme is read from `<theme_root>/<stylesheet>/style.css` exactly like WordPress:
//! headers via `get_file_data()` (with the `extra_theme_headers` filter), the same error
//! codes (`theme_not_found`, `theme_no_stylesheet`, `theme_child_invalid`, `theme_no_index`,
//! `theme_no_parent`, `theme_parent_invalid`, `theme_root_missing`), the per-request
//! `themes` cache group (`theme-{hash}`, `screenshot-{hash}`, `post_templates-{hash}`), and
//! the `wp_theme_files_patterns-{hash}` site transient for `get_block_patterns()`.

use crate::util::{basename, dirname, file_exists, is_dir, is_file, is_readable, scandir, strip_tags, strnatcasecmp};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, WpError, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// `WP_Theme::$file_headers` (field → `style.css` header name).
pub const FILE_HEADERS: &[(&str, &str)] = &[
    ("Name", "Theme Name"),
    ("ThemeURI", "Theme URI"),
    ("Description", "Description"),
    ("Author", "Author"),
    ("AuthorURI", "Author URI"),
    ("Version", "Version"),
    ("Template", "Template"),
    ("Status", "Status"),
    ("Tags", "Tags"),
    ("TextDomain", "Text Domain"),
    ("DomainPath", "Domain Path"),
    ("RequiresWP", "Requires at least"),
    ("RequiresPHP", "Requires PHP"),
    ("UpdateURI", "Update URI"),
];

/// `WP_Theme::$default_themes`.
pub const DEFAULT_THEMES: &[(&str, &str)] = &[
    ("classic", "WordPress Classic"),
    ("default", "WordPress Default"),
    ("twentyten", "Twenty Ten"),
    ("twentyeleven", "Twenty Eleven"),
    ("twentytwelve", "Twenty Twelve"),
    ("twentythirteen", "Twenty Thirteen"),
    ("twentyfourteen", "Twenty Fourteen"),
    ("twentyfifteen", "Twenty Fifteen"),
    ("twentysixteen", "Twenty Sixteen"),
    ("twentyseventeen", "Twenty Seventeen"),
    ("twentynineteen", "Twenty Nineteen"),
    ("twentytwenty", "Twenty Twenty"),
    ("twentytwentyone", "Twenty Twenty-One"),
    ("twentytwentytwo", "Twenty Twenty-Two"),
    ("twentytwentythree", "Twenty Twenty-Three"),
    ("twentytwentyfour", "Twenty Twenty-Four"),
    ("twentytwentyfive", "Twenty Twenty-Five"),
];

/// Block template folders (`wp_template` → `templates`, `wp_template_part` → `parts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockTemplateFolders {
    pub wp_template: String,
    pub wp_template_part: String,
}

impl Default for BlockTemplateFolders {
    fn default() -> Self {
        BlockTemplateFolders { wp_template: "templates".into(), wp_template_part: "parts".into() }
    }
}

impl BlockTemplateFolders {
    /// The folder for a template type (`wp_template` / `wp_template_part`).
    pub fn get(&self, template_type: &str) -> &str {
        if template_type == "wp_template_part" { &self.wp_template_part } else { &self.wp_template }
    }
    /// As the PHP array.
    pub fn to_value(&self) -> Value {
        json!({"wp_template": self.wp_template, "wp_template_part": self.wp_template_part})
    }
}

/// The `theme-{hash}` cache entry.
#[derive(Debug, Clone, Default)]
struct ThemeCacheEntry {
    block_template_folders: Option<BlockTemplateFolders>,
    block_theme: Option<bool>,
    errors: Option<WpError>,
    headers: IndexMap<String, String>,
    template: Option<String>,
    theme_root_template: Option<String>,
}

/// Per-request `themes` cache group.
#[derive(Default)]
struct ThemesCache {
    theme: HashMap<String, ThemeCacheEntry>,
    /// `screenshot-{hash}`: `Some(file)` or `None` for "no screenshot" (PHP `0`).
    screenshot: HashMap<String, Option<String>>,
    post_templates: HashMap<String, IndexMap<String, IndexMap<String, String>>>,
}

fn cache(ctx: &Ctx) -> Rc<RefCell<ThemesCache>> {
    ctx.st::<ThemesCache>()
}

/// Forget every cached theme of this request (`wp_cache_flush_group( 'themes' )`).
pub fn flush_themes_cache(ctx: &Ctx) {
    *cache(ctx).borrow_mut() = ThemesCache::default();
}

/// `WP_Theme`.
#[derive(Debug)]
pub struct WpTheme {
    theme_root: String,
    stylesheet: String,
    template: Option<String>,
    headers: IndexMap<String, String>,
    errors: RefCell<Option<WpError>>,
    parent: RefCell<Option<Rc<WpTheme>>>,
    block_theme: Cell<Option<bool>>,
    block_template_folders: RefCell<Option<BlockTemplateFolders>>,
    cache_hash: String,
    name_translated: RefCell<Option<String>>,
    textdomain_loaded: Cell<Option<bool>>,
    theme_root_uri: RefCell<Option<String>>,
    headers_sanitized: RefCell<HashMap<String, Value>>,
}

fn error(code: &str, message: String) -> WpError {
    WpError::new(code, message)
}

impl WpTheme {
    /// `new WP_Theme( $theme_dir, $theme_root )`.
    pub fn new(ctx: &Ctx, theme_dir: &str, theme_root: &str) -> Rc<WpTheme> {
        let (theme, _) = Self::construct(ctx, theme_dir, theme_root, None);
        Rc::new(theme)
    }

    fn blank(theme_root: String, stylesheet: String) -> WpTheme {
        let cache_hash = rf_core::util::md5_hex(format!("{theme_root}/{stylesheet}").as_bytes());
        WpTheme {
            theme_root,
            stylesheet,
            template: None,
            headers: IndexMap::new(),
            errors: RefCell::new(None),
            parent: RefCell::new(None),
            block_theme: Cell::new(None),
            block_template_folders: RefCell::new(None),
            cache_hash,
            name_translated: RefCell::new(None),
            textdomain_loaded: Cell::new(None),
            theme_root_uri: RefCell::new(None),
            headers_sanitized: RefCell::new(HashMap::new()),
        }
    }

    fn cache_add(&self, ctx: &Ctx, entry: ThemeCacheEntry) {
        cache(ctx).borrow_mut().theme.entry(self.cache_hash.clone()).or_insert(entry);
    }

    fn cache_entry(&self, with_template: bool) -> ThemeCacheEntry {
        ThemeCacheEntry {
            block_template_folders: self.block_template_folders.borrow().clone(),
            block_theme: self.block_theme.get(),
            errors: self.errors.borrow().clone(),
            headers: self.headers.clone(),
            template: if with_template { self.template.clone() } else { None },
            theme_root_template: None,
        }
    }

    /// The constructor. `child` is the theme constructing this one as its parent; the
    /// returned flag tells the child that it must take the `theme_parent_invalid` error.
    fn construct(ctx: &Ctx, theme_dir: &str, theme_root: &str, child: Option<&WpTheme>) -> (WpTheme, bool) {
        let dirs = crate::dirs::theme_directories(ctx);
        let mut theme_root = theme_root.to_string();
        let mut stylesheet = theme_dir.to_string();
        // Correct 'some-directory/some-theme' passed as part of the root.
        if !dirs.contains(&theme_root) && dirs.contains(&dirname(&theme_root)) {
            stylesheet = format!("{}/{stylesheet}", basename(&theme_root));
            theme_root = dirname(&theme_root);
        }
        let mut t = WpTheme::blank(theme_root, stylesheet);
        let theme_file = format!("{}/style.css", t.stylesheet);
        let cached = cache(ctx).borrow().theme.get(&t.cache_hash).cloned();
        let mut theme_root_template: Option<String> = None;

        if let Some(c) = &cached {
            if let Some(f) = &c.block_template_folders {
                *t.block_template_folders.borrow_mut() = Some(f.clone());
            }
            if c.block_theme.is_some() {
                t.block_theme.set(c.block_theme);
            }
            if c.errors.is_some() {
                *t.errors.borrow_mut() = c.errors.clone();
            }
            t.headers = c.headers.clone();
            if c.template.is_some() {
                t.template = c.template.clone();
            }
            if t.errors.borrow().is_some() {
                return (t, false);
            }
            theme_root_template = c.theme_root_template.clone();
        } else if !file_exists(&format!("{}/{theme_file}", t.theme_root)) {
            t.headers.insert("Name".into(), t.stylesheet.clone());
            let err = if !file_exists(&format!("{}/{}", t.theme_root, t.stylesheet)) {
                error(
                    "theme_not_found",
                    crate::sprintf::sprintf(
                        &rf_l10n::__(ctx, "The theme directory \"%s\" does not exist.", "default"),
                        &[&rf_formatting::esc_html(ctx, &t.stylesheet)],
                    ),
                )
            } else {
                error("theme_no_stylesheet", rf_l10n::__(ctx, "Stylesheet is missing.", "default"))
            };
            *t.errors.borrow_mut() = Some(err);
            t.template = Some(t.stylesheet.clone());
            t.block_theme.set(Some(false));
            *t.block_template_folders.borrow_mut() = Some(BlockTemplateFolders::default());
            t.cache_add(ctx, t.cache_entry(true));
            if !file_exists(&t.theme_root) {
                // Don't cache this one.
                if let Some(e) = t.errors.borrow_mut().as_mut() {
                    e.add(
                        "theme_root_missing",
                        rf_l10n::__(ctx, "<strong>Error:</strong> The themes directory is either empty or does not exist. Please check your installation.", "default"),
                        None,
                    );
                }
            }
            return (t, false);
        } else if !is_readable(&format!("{}/{theme_file}", t.theme_root)) {
            t.headers.insert("Name".into(), t.stylesheet.clone());
            *t.errors.borrow_mut() = Some(error("theme_stylesheet_not_readable", rf_l10n::__(ctx, "Stylesheet is not readable.", "default")));
            t.template = Some(t.stylesheet.clone());
            t.block_theme.set(Some(false));
            *t.block_template_folders.borrow_mut() = Some(BlockTemplateFolders::default());
            t.cache_add(ctx, t.cache_entry(true));
            return (t, false);
        } else {
            t.headers = read_theme_headers(ctx, &format!("{}/{theme_file}", t.theme_root));
            // Default themes always trump their pretenders.
            let name = t.headers.get("Name").cloned().unwrap_or_default();
            if let Some((slug, _)) = DEFAULT_THEMES.iter().find(|(_, n)| *n == name)
                && basename(&t.stylesheet) != *slug
            {
                t.headers.insert("Name".into(), format!("{name}/{}", t.stylesheet));
            }
        }

        let header_template = t.headers.get("Template").cloned().unwrap_or_default();
        if t.template.as_deref().is_none_or(str::is_empty) && t.stylesheet == header_template {
            *t.errors.borrow_mut() = Some(error(
                "theme_child_invalid",
                crate::sprintf::sprintf(
                    &rf_l10n::__(ctx, "The theme defines itself as its parent theme. Please check the %s header.", "default"),
                    &["<code>Template</code>"],
                ),
            ));
            t.get_block_template_folders();
            t.is_block_theme(ctx);
            t.cache_add(ctx, t.cache_entry(false));
            return (t, false);
        }

        // (If template is set from cache [and there are no errors], we know it's good.)
        if t.template.as_deref().is_none_or(str::is_empty) {
            t.template = Some(header_template);
        }

        if t.template.as_deref().is_none_or(str::is_empty) {
            t.template = Some(t.stylesheet.clone());
            let theme_path = format!("{}/{}", t.theme_root, t.stylesheet);
            if !t.is_block_theme(ctx) && !file_exists(&format!("{theme_path}/index.php")) {
                let msg = crate::sprintf::sprintf(
                    &rf_l10n::__(
                        ctx,
                        "Template is missing. Standalone themes need to have a %1$s or %2$s template file. <a href=\"%3$s\">Child themes</a> need to have a %4$s header in the %5$s stylesheet.",
                        "default",
                    ),
                    &[
                        "<code>templates/index.html</code>",
                        "<code>index.php</code>",
                        &rf_l10n::__(ctx, "https://developer.wordpress.org/themes/advanced-topics/child-themes/", "default"),
                        "<code>Template</code>",
                        "<code>style.css</code>",
                    ],
                );
                *t.errors.borrow_mut() = Some(error("theme_no_index", msg));
                t.get_block_template_folders();
                t.cache_add(ctx, t.cache_entry(true));
                return (t, false);
            }
        }

        let template = t.template.clone().unwrap_or_default();
        // If we got our data from cache, we can assume that 'template' is pointing to the right place.
        if cached.is_none() && template != t.stylesheet && !file_exists(&format!("{}/{template}/index.php", t.theme_root)) {
            // If we're in a directory of themes inside /themes, look for the parent nearby.
            let parent_dir = dirname(&t.stylesheet);
            let directories = crate::dirs::search_theme_directories(ctx, false);
            if parent_dir != "." && file_exists(&format!("{}/{parent_dir}/{template}/index.php", t.theme_root)) {
                t.template = Some(format!("{parent_dir}/{template}"));
            } else if let Some(found) = directories.get(&template) {
                // Look for the template in the search_theme_directories() results, in case it is in another theme root.
                theme_root_template = Some(found.theme_root.clone());
            } else {
                // Parent theme is missing.
                *t.errors.borrow_mut() = Some(error(
                    "theme_no_parent",
                    crate::sprintf::sprintf(
                        &rf_l10n::__(ctx, "The parent theme is missing. Please install the \"%s\" parent theme.", "default"),
                        &[&rf_formatting::esc_html(ctx, &template)],
                    ),
                ));
                t.get_block_template_folders();
                t.is_block_theme(ctx);
                t.cache_add(ctx, t.cache_entry(true));
                let (parent, _) = WpTheme::construct(ctx, &template, &t.theme_root.clone(), Some(&t));
                *t.parent.borrow_mut() = Some(Rc::new(parent));
                return (t, false);
            }
        }

        let template = t.template.clone().unwrap_or_default();
        let mut child_invalid = false;
        // Set the parent, if we're a child theme.
        if template != t.stylesheet {
            // If we are a parent, then there is a problem. Only two generations allowed! Cancel things out.
            if let Some(c) = child
                && c.template.as_deref() == Some(t.stylesheet.as_str())
            {
                child_invalid = true;
                // The two themes actually reference each other with the Template header.
                if c.stylesheet == template {
                    *t.errors.borrow_mut() = Some(error(
                        "theme_parent_invalid",
                        crate::sprintf::sprintf(
                            &rf_l10n::__(ctx, "The \"%s\" theme is not a valid parent theme.", "default"),
                            &[&rf_formatting::esc_html(ctx, &template)],
                        ),
                    ));
                    t.get_block_template_folders();
                    t.is_block_theme(ctx);
                    t.cache_add(ctx, t.cache_entry(true));
                }
                return (t, child_invalid);
            }
            // Set the parent. Pass the current instance so we can do the checks above and assess errors.
            let root = theme_root_template.clone().unwrap_or_else(|| t.theme_root.clone());
            let (parent, parent_says_invalid) = WpTheme::construct(ctx, &template, &root, Some(&t));
            *t.parent.borrow_mut() = Some(Rc::new(parent));
            if parent_says_invalid {
                *t.errors.borrow_mut() = Some(error(
                    "theme_parent_invalid",
                    crate::sprintf::sprintf(
                        &rf_l10n::__(ctx, "The \"%s\" theme is not a valid parent theme.", "default"),
                        &[&rf_formatting::esc_html(ctx, &template)],
                    ),
                ));
                t.get_block_template_folders();
                t.is_block_theme(ctx);
                // $_child->cache_add() inside the parent's constructor.
                t.cache_add(ctx, t.cache_entry(true));
                return (t, false);
            }
        }

        // We're good. If we didn't retrieve from cache, set it.
        if cached.is_none() {
            t.is_block_theme(ctx);
            t.get_block_template_folders();
            let mut entry = t.cache_entry(true);
            entry.theme_root_template = theme_root_template;
            t.cache_add(ctx, entry);
        }
        (t, child_invalid)
    }

    /// `__toString()`: the display name.
    pub fn to_display_string(&self, ctx: &Ctx) -> String {
        to_php_string(&self.display(ctx, "Name", true, true))
    }

    /// `WP_Theme::errors()`.
    pub fn errors(&self) -> Option<WpError> {
        self.errors.borrow().clone()
    }

    /// `WP_Theme::exists()`.
    pub fn exists(&self) -> bool {
        !self.errors.borrow().as_ref().is_some_and(|e| e.get_error_codes().contains(&"theme_not_found"))
    }

    /// `WP_Theme::parent()`.
    pub fn parent(&self) -> Option<Rc<WpTheme>> {
        self.parent.borrow().clone()
    }

    /// `WP_Theme::cache_delete()`: clears the theme's cache entries (and pattern cache).
    pub fn cache_delete(&self, ctx: &Ctx) {
        {
            let c = cache(ctx);
            let mut c = c.borrow_mut();
            c.theme.remove(&self.cache_hash);
            c.screenshot.remove(&self.cache_hash);
            c.post_templates.remove(&self.cache_hash);
        }
        self.delete_pattern_cache(ctx);
    }

    /// The raw (unsanitized) header values read from `style.css`.
    pub fn raw_headers(&self) -> &IndexMap<String, String> {
        &self.headers
    }

    /// `WP_Theme::get( $header )`: the sanitized header (`false` when unknown). `Tags` is an
    /// array.
    pub fn get(&self, ctx: &Ctx, header: &str) -> Value {
        let Some(raw) = self.headers.get(header) else { return Value::Bool(false) };
        if let Some(v) = self.headers_sanitized.borrow().get(header) {
            return v.clone();
        }
        let v = sanitize_header(ctx, header, raw);
        self.headers_sanitized.borrow_mut().insert(header.to_string(), v.clone());
        v
    }

    /// `WP_Theme::get( $header )` as a string (`""` for `false`).
    pub fn get_str(&self, ctx: &Ctx, header: &str) -> String {
        match self.get(ctx, header) {
            Value::Bool(false) => String::new(),
            v => to_php_string(&v),
        }
    }

    /// `WP_Theme::display( $header, $markup, $translate )`.
    pub fn display(&self, ctx: &Ctx, header: &str, markup: bool, translate: bool) -> Value {
        let mut value = self.get(ctx, header);
        if value == Value::Bool(false) {
            return value;
        }
        let mut translate = translate;
        if translate && (!truthy(&value) || !self.load_textdomain(ctx)) {
            translate = false;
        }
        if translate {
            value = self.translate_header(ctx, header, value);
        }
        if markup {
            value = self.markup_header(ctx, header, value, translate);
        }
        value
    }

    fn markup_header(&self, ctx: &Ctx, header: &str, value: Value, translate: bool) -> Value {
        match header {
            "Name" => {
                if !truthy(&value) {
                    return Value::String(rf_formatting::esc_html(ctx, &self.stylesheet));
                }
                value
            }
            "Description" => Value::String(rf_formatting::wptexturize(ctx, &to_php_string(&value))),
            "Author" => {
                if truthy(&self.get(ctx, "AuthorURI")) {
                    let uri = to_php_string(&self.display(ctx, "AuthorURI", true, translate));
                    Value::String(format!("<a href=\"{uri}\">{}</a>", to_php_string(&value)))
                } else if !truthy(&value) {
                    Value::String(rf_l10n::__(ctx, "Anonymous", "default"))
                } else {
                    value
                }
            }
            "Tags" => {
                let comma = rf_l10n::wp_get_list_item_separator(ctx);
                let items: Vec<String> = values_of(&value).iter().map(to_php_string).collect();
                Value::String(items.join(&comma))
            }
            "ThemeURI" | "AuthorURI" => Value::String(rf_formatting::esc_url(ctx, &to_php_string(&value))),
            _ => value,
        }
    }

    /// `WP_Theme::translate_header()`.
    fn translate_header(&self, ctx: &Ctx, header: &str, value: Value) -> Value {
        let domain = self.get_str(ctx, "TextDomain");
        match header {
            "Name" => {
                if let Some(n) = self.name_translated.borrow().clone() {
                    return Value::String(n);
                }
                let n = rf_l10n::translate(ctx, &to_php_string(&value), &domain);
                *self.name_translated.borrow_mut() = Some(n.clone());
                Value::String(n)
            }
            "Tags" => {
                // `get_theme_feature_list()` only exists in the admin.
                if !truthy(&value) || !ctx.is_admin() {
                    return value;
                }
                let tags_list = theme_tags_list(ctx);
                let map_tag = |tag: &str| -> String {
                    if let Some(t) = tags_list.get(tag) {
                        t.clone()
                    } else if let Some(mapped) = match tag {
                        "fixed-width" => Some("fixed-layout"),
                        "flexible-width" => Some("fluid-layout"),
                        _ => None,
                    } {
                        tags_list.get(mapped).cloned().unwrap_or_default()
                    } else {
                        tag.to_string()
                    }
                };
                match value {
                    Value::Array(a) => Value::Array(a.iter().map(|t| Value::String(map_tag(&to_php_string(t)))).collect()),
                    Value::Object(o) => Value::Object(o.iter().map(|(k, t)| (k.clone(), Value::String(map_tag(&to_php_string(t))))).collect()),
                    other => other,
                }
            }
            _ => Value::String(rf_l10n::translate(ctx, &to_php_string(&value), &domain)),
        }
    }

    /// The translated name used for sorting (`$this->name_translated`).
    pub(crate) fn translate_name_for_sort(&self, ctx: &Ctx) -> String {
        let raw = self.headers.get("Name").cloned().unwrap_or_default();
        to_php_string(&self.translate_header(ctx, "Name", Value::String(raw)))
    }

    /// `WP_Theme::get_stylesheet()`.
    pub fn get_stylesheet(&self) -> &str {
        &self.stylesheet
    }

    /// `WP_Theme::get_template()`.
    pub fn get_template(&self) -> &str {
        self.template.as_deref().unwrap_or("")
    }

    /// `WP_Theme::get_stylesheet_directory()`.
    pub fn get_stylesheet_directory(&self) -> String {
        if self.errors.borrow().as_ref().is_some_and(|e| e.get_error_codes().contains(&"theme_root_missing")) {
            return String::new();
        }
        format!("{}/{}", self.theme_root, self.stylesheet)
    }

    /// `WP_Theme::get_template_directory()`.
    pub fn get_template_directory(&self) -> String {
        let root = match self.parent() {
            Some(p) => p.theme_root.clone(),
            None => self.theme_root.clone(),
        };
        format!("{root}/{}", self.get_template())
    }

    /// `WP_Theme::get_stylesheet_directory_uri()`.
    pub fn get_stylesheet_directory_uri(&self, ctx: &Ctx) -> String {
        format!("{}/{}", self.get_theme_root_uri(ctx), rf_core::util::rawurlencode(&self.stylesheet).replace("%2F", "/"))
    }

    /// `WP_Theme::get_template_directory_uri()`.
    pub fn get_template_directory_uri(&self, ctx: &Ctx) -> String {
        let root_uri = match self.parent() {
            Some(p) => p.get_theme_root_uri(ctx),
            None => self.get_theme_root_uri(ctx),
        };
        format!("{root_uri}/{}", rf_core::util::rawurlencode(self.get_template()).replace("%2F", "/"))
    }

    /// `WP_Theme::get_theme_root()`.
    pub fn get_theme_root(&self) -> &str {
        &self.theme_root
    }

    /// `WP_Theme::get_theme_root_uri()`.
    pub fn get_theme_root_uri(&self, ctx: &Ctx) -> String {
        if let Some(u) = self.theme_root_uri.borrow().clone() {
            return u;
        }
        let u = crate::dirs::get_theme_root_uri(ctx, &self.stylesheet, &self.theme_root);
        *self.theme_root_uri.borrow_mut() = Some(u.clone());
        u
    }

    /// `WP_Theme::get_screenshot( $uri )`: `'uri'` (absolute URL) or `'relative'` (file
    /// name). `None` = PHP `false`.
    pub fn get_screenshot(&self, ctx: &Ctx, uri: &str) -> Option<String> {
        let cached = cache(ctx).borrow().screenshot.get(&self.cache_hash).cloned();
        match cached {
            Some(Some(s)) => {
                return Some(if uri == "relative" { s } else { format!("{}/{s}", self.get_stylesheet_directory_uri(ctx)) });
            }
            Some(None) => return None,
            None => {}
        }
        for ext in ["png", "gif", "jpg", "jpeg", "webp", "avif"] {
            if file_exists(&format!("{}/screenshot.{ext}", self.get_stylesheet_directory())) {
                let file = format!("screenshot.{ext}");
                cache(ctx).borrow_mut().screenshot.entry(self.cache_hash.clone()).or_insert(Some(file.clone()));
                return Some(if uri == "relative" { file } else { format!("{}/{file}", self.get_stylesheet_directory_uri(ctx)) });
            }
        }
        cache(ctx).borrow_mut().screenshot.entry(self.cache_hash.clone()).or_insert(None);
        None
    }

    /// `WP_Theme::get_files( $type, $depth, $search_parent )`: relative path → absolute path.
    pub fn get_files(&self, ctx: &Ctx, types: &[&str], depth: i64, search_parent: bool) -> IndexMap<String, String> {
        let mut files = theme_scandir(ctx, &self.get_stylesheet_directory(), types, depth, "").unwrap_or_default();
        if search_parent && let Some(p) = self.parent() {
            for (k, v) in theme_scandir(ctx, &p_template_dir(self, &p), types, depth, "").unwrap_or_default() {
                files.entry(k).or_insert(v);
            }
        }
        files.retain(|_, v| !v.is_empty());
        files
    }

    /// `WP_Theme::get_post_templates()`: post type → template file → name.
    pub fn get_post_templates(&self, ctx: &Ctx) -> IndexMap<String, IndexMap<String, String>> {
        // If you screw up your active theme and we invalidate your parent, most things still work. Let it slide.
        if let Some(e) = self.errors()
            && e.get_error_codes() != vec!["theme_parent_invalid"]
        {
            return IndexMap::new();
        }
        let cached = cache(ctx).borrow().post_templates.get(&self.cache_hash).cloned();
        let mut post_templates = match cached {
            Some(p) => p,
            None => {
                let mut post_templates: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
                for (file, full_path) in self.get_files(ctx, &["php"], 1, true) {
                    let headers = rf_l10n::get_file_data(ctx, &full_path, &[("TemplateName", "Template Name"), ("TemplatePostType", "Template Post Type")], "theme");
                    let name = headers.get("TemplateName").cloned().unwrap_or_default();
                    if name.is_empty() {
                        continue;
                    }
                    let types: Vec<String> = match headers.get("TemplatePostType").filter(|s| !s.is_empty()) {
                        Some(t) => t.split(',').map(str::to_string).collect(),
                        None => vec!["page".into()],
                    };
                    for ty in types {
                        let ty = rf_formatting::sanitize_key(ctx, &ty);
                        post_templates.entry(ty).or_default().insert(file.clone(), name.clone());
                    }
                }
                cache(ctx).borrow_mut().post_templates.entry(self.cache_hash.clone()).or_insert(post_templates.clone());
                post_templates
            }
        };
        if crate::supports::current_theme_supports(ctx, "block-templates", &[]) {
            let block_templates = crate::block_templates::get_block_templates(ctx, &crate::block_templates::TemplateQuery::default(), "wp_template");
            for ty in rf_models::post_types::get_post_types(ctx, &json!({"public": true}), "and") {
                for bt in &block_templates {
                    if !bt.is_custom {
                        continue;
                    }
                    if let Some(pts) = &bt.post_types
                        && !pts.contains(&ty)
                    {
                        continue;
                    }
                    post_templates.entry(ty.clone()).or_default().insert(bt.slug.clone().unwrap_or_default(), bt.title.clone());
                }
            }
        }
        if self.load_textdomain(ctx) {
            let domain = self.get_str(ctx, "TextDomain");
            for templates in post_templates.values_mut() {
                for name in templates.values_mut() {
                    *name = rf_l10n::translate(ctx, name, &domain);
                }
            }
        }
        post_templates
    }

    /// `WP_Theme::get_page_templates( $post, $post_type )` (filters `theme_templates` and
    /// `theme_{$post_type}_templates`). `post` is the post as a value (or null).
    pub fn get_page_templates(&self, ctx: &Ctx, post: Option<&rf_models::Post>, post_type: &str) -> IndexMap<String, String> {
        let post_type = match post {
            Some(p) => p.post_type.clone(),
            None => post_type.to_string(),
        };
        let templates = self.get_post_templates(ctx).get(&post_type).cloned().unwrap_or_default();
        let post_v = post.map(|p| json!(p.id)).unwrap_or(Value::Null);
        let as_value = |m: &IndexMap<String, String>| Value::Object(m.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect());
        let theme_v = Value::String(self.stylesheet.clone());
        let v = apply_filters(ctx, "theme_templates", as_value(&templates), &[theme_v.clone(), post_v.clone(), json!(post_type)]);
        let v = apply_filters(ctx, &format!("theme_{post_type}_templates"), v, &[theme_v, post_v, json!(post_type)]);
        match v {
            Value::Object(o) => o.into_iter().map(|(k, v)| (k, to_php_string(&v))).collect(),
            _ => IndexMap::new(),
        }
    }

    /// `WP_Theme::load_textdomain()`.
    pub fn load_textdomain(&self, ctx: &Ctx) -> bool {
        if let Some(v) = self.textdomain_loaded.get() {
            return v;
        }
        let textdomain = self.get_str(ctx, "TextDomain");
        if textdomain.is_empty() {
            self.textdomain_loaded.set(Some(false));
            return false;
        }
        if rf_l10n::is_textdomain_loaded(ctx, &textdomain) {
            self.textdomain_loaded.set(Some(true));
            return true;
        }
        let mut path = self.get_stylesheet_directory();
        let domainpath = self.get_str(ctx, "DomainPath");
        if domainpath.is_empty() {
            path.push_str("/languages");
        } else {
            path.push_str(&domainpath);
        }
        let loaded = rf_l10n::load_theme_textdomain(ctx, &textdomain, Some(&path));
        self.textdomain_loaded.set(Some(loaded));
        loaded
    }

    /// `WP_Theme::is_allowed()` — always true on a single site.
    pub fn is_allowed(&self) -> bool {
        true
    }

    /// `WP_Theme::is_block_theme()`.
    pub fn is_block_theme(&self, ctx: &Ctx) -> bool {
        if let Some(b) = self.block_theme.get() {
            return b;
        }
        let paths = [self.get_file_path(ctx, "/templates/index.html"), self.get_file_path(ctx, "/block-templates/index.html")];
        let b = paths.iter().any(|p| is_file(p) && is_readable(p));
        self.block_theme.set(Some(b));
        b
    }

    /// `WP_Theme::get_file_path( $file )` (filter `theme_file_path`).
    pub fn get_file_path(&self, ctx: &Ctx, file: &str) -> String {
        let file = file.trim_start_matches('/');
        let stylesheet_directory = self.get_stylesheet_directory();
        let template_directory = self.get_template_directory();
        let path = if file.is_empty() {
            stylesheet_directory
        } else if stylesheet_directory != template_directory && file_exists(&format!("{stylesheet_directory}/{file}")) {
            format!("{stylesheet_directory}/{file}")
        } else {
            format!("{template_directory}/{file}")
        };
        apply_filters_str(ctx, "theme_file_path", path, &[json!(file)])
    }

    /// `WP_Theme::get_block_template_folders()`.
    pub fn get_block_template_folders(&self) -> BlockTemplateFolders {
        if let Some(f) = self.block_template_folders.borrow().clone() {
            return f;
        }
        let dir = self.get_stylesheet_directory();
        let f = if file_exists(&format!("{dir}/block-templates")) || file_exists(&format!("{dir}/block-template-parts")) {
            BlockTemplateFolders { wp_template: "block-templates".into(), wp_template_part: "block-template-parts".into() }
        } else {
            BlockTemplateFolders::default()
        };
        *self.block_template_folders.borrow_mut() = Some(f.clone());
        f
    }

    /// `WP_Theme::get_block_patterns()`: file (relative to `patterns/`) → pattern header data.
    pub fn get_block_patterns(&self, ctx: &Ctx) -> IndexMap<String, Map<String, Value>> {
        let can_use_cached = !rf_themejson::theme_env::wp_is_development_mode(ctx, "theme");
        if let Some(data) = self.get_pattern_cache(ctx) {
            if can_use_cached {
                return data;
            }
            self.delete_pattern_cache(ctx);
        }
        let dirpath = format!("{}/patterns", self.get_stylesheet_directory());
        let mut pattern_data: IndexMap<String, Map<String, Value>> = IndexMap::new();
        if !file_exists(&dirpath) {
            if can_use_cached {
                self.set_pattern_cache(ctx, &pattern_data);
            }
            return pattern_data;
        }
        let files = theme_scandir(ctx, &dirpath, &["php"], -1, "").unwrap_or_default();
        let files_v = Value::Object(files.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect());
        let files_v = apply_filters(ctx, "theme_block_pattern_files", files_v, &[json!(dirpath)]);
        let files: Vec<String> = values_of(&files_v).iter().map(to_php_string).collect();
        let dirpath_slash = rf_core::util::trailingslashit(&dirpath);
        if files.is_empty() {
            if can_use_cached {
                self.set_pattern_cache(ctx, &pattern_data);
            }
            return pattern_data;
        }
        const DEFAULT_HEADERS: &[(&str, &str)] = &[
            ("title", "Title"),
            ("slug", "Slug"),
            ("description", "Description"),
            ("viewportWidth", "Viewport Width"),
            ("inserter", "Inserter"),
            ("categories", "Categories"),
            ("keywords", "Keywords"),
            ("blockTypes", "Block Types"),
            ("postTypes", "Post Types"),
            ("templateTypes", "Template Types"),
        ];
        const PROPERTIES_TO_PARSE: &[&str] = &["categories", "keywords", "blockTypes", "postTypes", "templateTypes"];
        static SLUG_RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^[A-z0-9/_-]+$").expect("valid regex"));
        for file in files {
            let headers = rf_l10n::get_file_data(ctx, &file, DEFAULT_HEADERS, "");
            let mut pattern: Map<String, Value> = headers.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect();
            let slug = headers.get("slug").cloned().unwrap_or_default();
            if slug.is_empty() {
                crate::util::doing_it_wrong(
                    ctx,
                    "get_block_patterns",
                    &crate::sprintf::sprintf(&rf_l10n::__(ctx, "Could not register file \"%s\" as a block pattern (\"Slug\" field missing)", "default"), &[&file]),
                    "6.0.0",
                );
                continue;
            }
            if !SLUG_RE.is_match(&slug) {
                crate::util::doing_it_wrong(
                    ctx,
                    "get_block_patterns",
                    &crate::sprintf::sprintf(&rf_l10n::__(ctx, "Could not register file \"%1$s\" as a block pattern (invalid slug \"%2$s\")", "default"), &[&file, &slug]),
                    "6.0.0",
                );
            }
            if headers.get("title").is_none_or(String::is_empty) {
                crate::util::doing_it_wrong(
                    ctx,
                    "get_block_patterns",
                    &crate::sprintf::sprintf(&rf_l10n::__(ctx, "Could not register file \"%s\" as a block pattern (\"Title\" field missing)", "default"), &[&file]),
                    "6.0.0",
                );
                continue;
            }
            for property in PROPERTIES_TO_PARSE {
                let v = headers.get(*property).cloned().unwrap_or_default();
                if php_nonempty_str(&v) {
                    // array_filter( wp_parse_list( ... ) ) keeps the original keys.
                    let list: Vec<String> = crate::util::wp_parse_list(&v);
                    let filtered: Vec<(usize, String)> = list.into_iter().enumerate().filter(|(_, s)| php_nonempty_str(s)).collect();
                    pattern.insert((*property).into(), keyed_list(filtered));
                } else {
                    pattern.shift_remove(*property);
                }
            }
            let vw = headers.get("viewportWidth").cloned().unwrap_or_default();
            if php_nonempty_str(&vw) {
                pattern.insert("viewportWidth".into(), json!(rf_core::php::intval(&vw)));
            } else {
                pattern.shift_remove("viewportWidth");
            }
            let ins = headers.get("inserter").cloned().unwrap_or_default();
            if php_nonempty_str(&ins) {
                let l = ins.to_lowercase();
                pattern.insert("inserter".into(), Value::Bool(l == "yes" || l == "true"));
            } else {
                pattern.shift_remove("inserter");
            }
            let key = file.replace(&dirpath_slash, "");
            pattern_data.insert(key, pattern);
        }
        if can_use_cached {
            self.set_pattern_cache(ctx, &pattern_data);
        }
        pattern_data
    }

    fn get_pattern_cache(&self, ctx: &Ctx) -> Option<IndexMap<String, Map<String, Value>>> {
        if !self.exists() || !ctx.app.has_db() {
            return None;
        }
        let data = rf_core::options::get_site_transient(ctx, &format!("wp_theme_files_patterns-{}", self.cache_hash));
        let Value::Object(m) = data else { return None };
        if m.get("version").map(to_php_string) != Some(self.get_str(ctx, "Version")) || !m.get("version").is_some_and(|v| v.is_string()) {
            return None;
        }
        let mut out = IndexMap::new();
        match m.get("patterns") {
            Some(Value::Object(p)) => {
                for (k, v) in p {
                    if let Value::Object(o) = v {
                        out.insert(k.clone(), o.clone());
                    }
                }
            }
            Some(Value::Array(a)) if a.is_empty() => {}
            _ => return None,
        }
        Some(out)
    }

    fn set_pattern_cache(&self, ctx: &Ctx, patterns: &IndexMap<String, Map<String, Value>>) {
        if !ctx.app.has_db() {
            return;
        }
        let patterns_v = if patterns.is_empty() {
            Value::Array(Vec::new())
        } else {
            Value::Object(patterns.iter().map(|(k, v)| (k.clone(), Value::Object(v.clone()))).collect())
        };
        let data = json!({"version": self.get(ctx, "Version"), "patterns": patterns_v});
        let mut expiration = rf_core::hooks::apply_filters_i64(ctx, "wp_theme_files_cache_ttl", 1800, &[json!("theme_block_patterns")]);
        if expiration <= 0 {
            crate::util::doing_it_wrong(
                ctx,
                "WP_Theme::set_pattern_cache",
                &crate::sprintf::sprintf(&rf_l10n::__(ctx, "The %1$s filter must return an integer value greater than 0.", "default"), &["<code>wp_theme_files_cache_ttl</code>"]),
                "6.6.0",
            );
            expiration = 1800;
        }
        let _ = rf_core::options::set_site_transient(ctx, &format!("wp_theme_files_patterns-{}", self.cache_hash), data, expiration);
    }

    /// `WP_Theme::delete_pattern_cache()`.
    pub fn delete_pattern_cache(&self, ctx: &Ctx) {
        if ctx.app.has_db() {
            let _ = rf_core::options::delete_site_transient(ctx, &format!("wp_theme_files_patterns-{}", self.cache_hash));
        }
    }

    /// The `md5( theme_root . '/' . stylesheet )` cache key.
    pub fn cache_hash(&self) -> &str {
        &self.cache_hash
    }

    /// `WP_Theme::offsetGet( $offset )` — the legacy array interface.
    pub fn offset_get(&self, ctx: &Ctx, offset: &str) -> Value {
        match offset {
            "Name" | "Title" => self.get(ctx, "Name"),
            "Author" => self.display(ctx, "Author", true, true),
            "Author Name" => self.display(ctx, "Author", false, true),
            "Author URI" => self.display(ctx, "AuthorURI", true, true),
            "Description" => self.display(ctx, "Description", true, true),
            "Version" | "Status" => self.get(ctx, offset),
            "Template" => Value::String(self.get_template().to_string()),
            "Stylesheet" => Value::String(self.stylesheet.clone()),
            "Template Files" => files_value(&self.get_files(ctx, &["php"], 1, true)),
            "Stylesheet Files" => files_value(&self.get_files(ctx, &["css"], 0, false)),
            "Template Dir" => Value::String(self.get_template_directory()),
            "Stylesheet Dir" => Value::String(self.get_stylesheet_directory()),
            "Screenshot" => self.get_screenshot(ctx, "relative").map(Value::String).unwrap_or(Value::Bool(false)),
            "Tags" => self.get(ctx, "Tags"),
            "Theme Root" => Value::String(self.theme_root.clone()),
            "Theme Root URI" => Value::String(self.get_theme_root_uri(ctx)),
            "Parent Theme" => match self.parent() {
                Some(p) => p.get(ctx, "Name"),
                None => Value::String(String::new()),
            },
            _ => Value::Null,
        }
    }

    /// `WP_Theme::__get( $offset )` — the magic properties (`name`, `version`, ...).
    pub fn magic_get(&self, ctx: &Ctx, offset: &str) -> Value {
        match offset {
            "name" | "title" => self.get(ctx, "Name"),
            "version" => self.get(ctx, "Version"),
            "parent_theme" => match self.parent() {
                Some(p) => p.get(ctx, "Name"),
                None => Value::String(String::new()),
            },
            "template_dir" => Value::String(self.get_template_directory()),
            "stylesheet_dir" => Value::String(self.get_stylesheet_directory()),
            "template" => Value::String(self.get_template().to_string()),
            "stylesheet" => Value::String(self.stylesheet.clone()),
            "screenshot" => self.get_screenshot(ctx, "relative").map(Value::String).unwrap_or(Value::Bool(false)),
            "description" => self.display(ctx, "Description", true, true),
            "author" => self.display(ctx, "Author", true, true),
            "tags" => self.get(ctx, "Tags"),
            "theme_root" => Value::String(self.theme_root.clone()),
            "theme_root_uri" => Value::String(self.get_theme_root_uri(ctx)),
            other => self.offset_get(ctx, other),
        }
    }
}

fn p_template_dir(child: &WpTheme, _parent: &WpTheme) -> String {
    child.get_template_directory()
}

fn files_value(files: &IndexMap<String, String>) -> Value {
    Value::Object(files.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect())
}

/// PHP `! empty( $string )`.
fn php_nonempty_str(s: &str) -> bool {
    !s.is_empty() && s != "0"
}

/// A PHP array with possibly non-sequential integer keys.
fn keyed_list(items: Vec<(usize, String)>) -> Value {
    if items.iter().enumerate().all(|(i, (k, _))| i == *k) {
        Value::Array(items.into_iter().map(|(_, s)| Value::String(s)).collect())
    } else {
        Value::Object(items.into_iter().map(|(k, s)| (k.to_string(), Value::String(s))).collect())
    }
}

/// The values of a PHP array (list or map).
pub(crate) fn values_of(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.values().cloned().collect(),
        _ => Vec::new(),
    }
}

/// `get_file_data( style.css, WP_Theme::$file_headers, 'theme' )`.
fn read_theme_headers(ctx: &Ctx, file: &str) -> IndexMap<String, String> {
    rf_l10n::get_file_data(ctx, file, FILE_HEADERS, "theme")
}

/// `WP_Theme::sanitize_header()`.
fn sanitize_header(ctx: &Ctx, header: &str, value: &str) -> Value {
    use rf_formatting::kses::AllowedHtml;
    let header_tags = json!({"abbr": {"title": true}, "acronym": {"title": true}, "code": true, "em": true, "strong": true});
    let header_tags_with_a = json!({
        "a": {"href": true, "title": true},
        "abbr": {"title": true}, "acronym": {"title": true}, "code": true, "em": true, "strong": true
    });
    match header {
        "Status" if value.is_empty() || value == "0" => Value::String("publish".into()),
        "Status" | "Name" => Value::String(rf_formatting::wp_kses(ctx, value, AllowedHtml::Html(&header_tags), &[])),
        "Author" | "Description" => Value::String(rf_formatting::wp_kses(ctx, value, AllowedHtml::Html(&header_tags_with_a), &[])),
        "ThemeURI" | "AuthorURI" => Value::String(rf_formatting::sanitize_url(ctx, value, None)),
        "Tags" => {
            let stripped = strip_tags(value);
            let items: Vec<(usize, String)> = stripped
                .split(',')
                .map(|s| crate::util::php_trim(s).to_string())
                .enumerate()
                .filter(|(_, s)| php_nonempty_str(s))
                .collect();
            keyed_list(items)
        }
        "Version" | "RequiresWP" | "RequiresPHP" | "UpdateURI" => Value::String(strip_tags(value)),
        _ => Value::String(value.to_string()),
    }
}

/// The tag → label table of `WP_Theme::translate_header( 'Tags' )` (deprecated colour/layout
/// tags plus `get_theme_feature_list( false )`).
fn theme_tags_list(ctx: &Ctx) -> IndexMap<String, String> {
    let t = |s: &str| rf_l10n::__(ctx, s, "default");
    let mut m: IndexMap<String, String> = IndexMap::new();
    for (k, v) in [
        ("black", "Black"),
        ("blue", "Blue"),
        ("brown", "Brown"),
        ("gray", "Gray"),
        ("green", "Green"),
        ("orange", "Orange"),
        ("pink", "Pink"),
        ("purple", "Purple"),
        ("red", "Red"),
        ("silver", "Silver"),
        ("tan", "Tan"),
        ("white", "White"),
        ("yellow", "Yellow"),
    ] {
        m.insert(k.into(), t(v));
    }
    m.insert("dark".into(), rf_l10n::_x(ctx, "Dark", "color scheme", "default"));
    m.insert("light".into(), rf_l10n::_x(ctx, "Light", "color scheme", "default"));
    for (k, v) in [
        ("fixed-layout", "Fixed Layout"),
        ("fluid-layout", "Fluid Layout"),
        ("responsive-layout", "Responsive Layout"),
        ("blavatar", "Blavatar"),
        ("photoblogging", "Photoblogging"),
        ("seasonal", "Seasonal"),
    ] {
        m.insert(k.into(), t(v));
    }
    for (_, tags) in get_theme_feature_list(ctx) {
        for (k, v) in tags {
            m.entry(k).or_insert(v);
        }
    }
    m
}

/// `get_theme_feature_list( false )` (wp-admin/includes/theme.php): the hard-coded list.
pub fn get_theme_feature_list(ctx: &Ctx) -> IndexMap<String, IndexMap<String, String>> {
    let t = |s: &str| rf_l10n::__(ctx, s, "default");
    let mk = |items: &[(&str, &str)]| -> IndexMap<String, String> { items.iter().map(|(k, v)| ((*k).to_string(), t(v))).collect() };
    let mut out = IndexMap::new();
    out.insert(
        t("Subject"),
        mk(&[
            ("blog", "Blog"),
            ("e-commerce", "E-Commerce"),
            ("education", "Education"),
            ("entertainment", "Entertainment"),
            ("food-and-drink", "Food & Drink"),
            ("holiday", "Holiday"),
            ("news", "News"),
            ("photography", "Photography"),
            ("portfolio", "Portfolio"),
        ]),
    );
    out.insert(
        t("Features"),
        mk(&[
            ("accessibility-ready", "Accessibility Ready"),
            ("block-patterns", "Block Editor Patterns"),
            ("block-styles", "Block Editor Styles"),
            ("custom-background", "Custom Background"),
            ("custom-colors", "Custom Colors"),
            ("custom-header", "Custom Header"),
            ("custom-logo", "Custom Logo"),
            ("editor-style", "Editor Style"),
            ("featured-image-header", "Featured Image Header"),
            ("featured-images", "Featured Images"),
            ("footer-widgets", "Footer Widgets"),
            ("full-site-editing", "Site Editor"),
            ("full-width-template", "Full Width Template"),
            ("post-formats", "Post Formats"),
            ("sticky-post", "Sticky Post"),
            ("style-variations", "Style Variations"),
            ("template-editing", "Template Editing"),
            ("theme-options", "Theme Options"),
        ]),
    );
    out.insert(
        t("Layout"),
        mk(&[
            ("grid-layout", "Grid Layout"),
            ("one-column", "One Column"),
            ("two-columns", "Two Columns"),
            ("three-columns", "Three Columns"),
            ("four-columns", "Four Columns"),
            ("left-sidebar", "Left Sidebar"),
            ("right-sidebar", "Right Sidebar"),
            ("wide-blocks", "Wide Blocks"),
        ]),
    );
    out
}

/// `WP_Theme::scandir( $path, $extensions, $depth, $relative_path )` (filter
/// `theme_scandir_exclusions`). `None` when `path` is not a directory.
pub(crate) fn theme_scandir(ctx: &Ctx, path: &str, extensions: &[&str], depth: i64, relative_path: &str) -> Option<IndexMap<String, String>> {
    if !is_dir(path) {
        return None;
    }
    let mut relative_path = rf_core::util::trailingslashit(relative_path);
    if relative_path == "/" {
        relative_path = String::new();
    }
    let results = scandir(path).unwrap_or_default();
    let exclusions_v = apply_filters(ctx, "theme_scandir_exclusions", json!(["CVS", "node_modules", "vendor", "bower_components"]), &[]);
    let exclusions: Vec<String> = values_of(&exclusions_v).iter().map(to_php_string).collect();
    let mut files: IndexMap<String, String> = IndexMap::new();
    for result in results {
        if result.starts_with('.') || exclusions.contains(&result) {
            continue;
        }
        let full = format!("{path}/{result}");
        if is_dir(&full) {
            if depth == 0 {
                continue;
            }
            if let Some(found) = theme_scandir(ctx, &full, extensions, depth - 1, &format!("{relative_path}{result}")) {
                // array_merge_recursive() with string keys: later keys overwrite... string keys
                // are unique here (relative paths), so this is a plain merge.
                for (k, v) in found {
                    files.insert(k, v);
                }
            }
        } else if extensions.is_empty() || extensions.iter().any(|e| result.ends_with(&format!(".{e}"))) {
            files.insert(format!("{relative_path}{result}"), full);
        }
    }
    Some(files)
}

/// `WP_Theme::get_core_default_theme()`: the newest bundled default theme that exists.
pub fn get_core_default_theme(ctx: &Ctx) -> Option<Rc<WpTheme>> {
    for (slug, _) in DEFAULT_THEMES.iter().rev() {
        let theme = crate::themes::wp_get_theme(ctx, slug, "");
        if theme.exists() {
            return Some(theme);
        }
    }
    None
}

/// `WP_Theme::sort_by_name( &$themes )`.
pub fn sort_by_name(ctx: &Ctx, themes: &mut IndexMap<String, Rc<WpTheme>>) {
    let locale = rf_l10n::get_user_locale(ctx, ctx.current_user_id());
    if locale.starts_with("en_") {
        themes.sort_by(|_, a, _, b| {
            strnatcasecmp(a.headers.get("Name").map(String::as_str).unwrap_or(""), b.headers.get("Name").map(String::as_str).unwrap_or(""))
        });
    } else {
        let names: HashMap<String, String> = themes.iter().map(|(k, t)| (k.clone(), t.translate_name_for_sort(ctx))).collect();
        themes.sort_by(|ka, _, kb, _| strnatcasecmp(names.get(ka).map(String::as_str).unwrap_or(""), names.get(kb).map(String::as_str).unwrap_or("")));
    }
}
