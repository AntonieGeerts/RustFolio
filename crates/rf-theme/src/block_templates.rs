//! Block templates: `WP_Block_Template` (class-wp-block-template.php),
//! `WP_Block_Templates_Registry` (class-wp-block-templates-registry.php) and the utilities of
//! block-template-utils.php (`get_block_templates()`, `get_block_template()`,
//! `get_block_file_template()`, `_build_block_template_result_from_file/post()` ...).

use indexmap::IndexMap;
use rf_blocks::{HookedBlocksCallback, ParsedBlock};
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Map, Value, WpError, json};
use std::collections::HashMap;

/// `WP_TEMPLATE_PART_AREA_HEADER`.
pub const WP_TEMPLATE_PART_AREA_HEADER: &str = "header";
/// `WP_TEMPLATE_PART_AREA_FOOTER`.
pub const WP_TEMPLATE_PART_AREA_FOOTER: &str = "footer";
/// `WP_TEMPLATE_PART_AREA_SIDEBAR`.
pub const WP_TEMPLATE_PART_AREA_SIDEBAR: &str = "sidebar";
/// `WP_TEMPLATE_PART_AREA_UNCATEGORIZED`.
pub const WP_TEMPLATE_PART_AREA_UNCATEGORIZED: &str = "uncategorized";
/// `WP_TEMPLATE_PART_AREA_NAVIGATION_OVERLAY`.
pub const WP_TEMPLATE_PART_AREA_NAVIGATION_OVERLAY: &str = "navigation-overlay";

// ---------------------------------------------------------------------------------------
// WP_Block_Template
// ---------------------------------------------------------------------------------------

/// `WP_Block_Template`. `None` stands for PHP `null`.
#[derive(Debug, Clone, PartialEq)]
pub struct WpBlockTemplate {
    /// `wp_template` or `wp_template_part`.
    pub r#type: Option<String>,
    pub theme: Option<String>,
    pub slug: Option<String>,
    /// `{theme}//{slug}`.
    pub id: Option<String>,
    pub title: String,
    pub content: String,
    pub description: String,
    /// `theme`, `custom` or `plugin`.
    pub source: String,
    pub origin: Option<String>,
    pub wp_id: Option<u64>,
    pub status: Option<String>,
    pub has_theme_file: Option<bool>,
    pub is_custom: bool,
    /// Post author ID (a numeric string in PHP; `null` for files).
    pub author: Option<Value>,
    pub plugin: Option<String>,
    pub post_types: Option<Vec<String>>,
    pub area: Option<String>,
    pub modified: Option<String>,
    pub date: Option<String>,
}

impl Default for WpBlockTemplate {
    fn default() -> Self {
        WpBlockTemplate {
            r#type: None,
            theme: None,
            slug: None,
            id: None,
            title: String::new(),
            content: String::new(),
            description: String::new(),
            source: "theme".into(),
            origin: None,
            wp_id: None,
            status: None,
            has_theme_file: None,
            is_custom: true,
            author: None,
            plugin: None,
            post_types: None,
            area: None,
            modified: None,
            date: None,
        }
    }
}

fn opt_str(v: &Option<String>) -> Value {
    v.as_ref().map(|s| Value::String(s.clone())).unwrap_or(Value::Null)
}

impl WpBlockTemplate {
    /// `(array) $template` (property declaration order).
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("type".into(), opt_str(&self.r#type));
        m.insert("theme".into(), opt_str(&self.theme));
        m.insert("slug".into(), opt_str(&self.slug));
        m.insert("id".into(), opt_str(&self.id));
        m.insert("title".into(), json!(self.title));
        m.insert("content".into(), json!(self.content));
        m.insert("description".into(), json!(self.description));
        m.insert("source".into(), json!(self.source));
        m.insert("origin".into(), opt_str(&self.origin));
        m.insert("wp_id".into(), self.wp_id.map(|i| json!(i)).unwrap_or(Value::Null));
        m.insert("status".into(), opt_str(&self.status));
        m.insert("has_theme_file".into(), self.has_theme_file.map(Value::Bool).unwrap_or(Value::Null));
        m.insert("is_custom".into(), Value::Bool(self.is_custom));
        m.insert("author".into(), self.author.clone().unwrap_or(Value::Null));
        m.insert("plugin".into(), opt_str(&self.plugin));
        m.insert("post_types".into(), self.post_types.as_ref().map(|p| json!(p)).unwrap_or(Value::Null));
        m.insert("area".into(), opt_str(&self.area));
        m.insert("modified".into(), opt_str(&self.modified));
        m.insert("date".into(), opt_str(&self.date));
        Value::Object(m)
    }

    /// The inverse of [`Self::to_value`] (for values returned by filters).
    pub fn from_value(v: &Value) -> Option<WpBlockTemplate> {
        let o = v.as_object()?;
        let s = |k: &str| o.get(k).filter(|v| !v.is_null()).map(to_php_string);
        Some(WpBlockTemplate {
            r#type: s("type"),
            theme: s("theme"),
            slug: s("slug"),
            id: s("id"),
            title: s("title").unwrap_or_default(),
            content: s("content").unwrap_or_default(),
            description: s("description").unwrap_or_default(),
            source: s("source").unwrap_or_else(|| "theme".into()),
            origin: s("origin"),
            wp_id: o.get("wp_id").filter(|v| !v.is_null()).map(|v| rf_core::php::value_intval(v).max(0) as u64),
            status: s("status"),
            has_theme_file: o.get("has_theme_file").filter(|v| !v.is_null()).map(truthy),
            is_custom: o.get("is_custom").is_none_or(truthy),
            author: o.get("author").filter(|v| !v.is_null()).cloned(),
            plugin: s("plugin"),
            post_types: o.get("post_types").filter(|v| !v.is_null()).map(|v| crate::theme::values_of(v).iter().map(to_php_string).collect()),
            area: s("area"),
            modified: s("modified"),
            date: s("date"),
        })
    }

    fn slug_str(&self) -> &str {
        self.slug.as_deref().unwrap_or("")
    }
}

// ---------------------------------------------------------------------------------------
// WP_Block_Templates_Registry
// ---------------------------------------------------------------------------------------

/// Arguments of `register_block_template()`.
#[derive(Debug, Clone, Default)]
pub struct BlockTemplateArgs {
    pub title: Option<String>,
    pub description: Option<String>,
    pub content: Option<String>,
    pub post_types: Option<Vec<String>>,
}

/// Templates registered at boot (`register_block_template()` from plugins' `init`).
#[derive(Debug, Clone, Default)]
pub struct BootBlockTemplates(pub Vec<(String, BlockTemplateArgs)>);

/// `WP_Block_Templates_Registry::get_instance()` (per request; seeded from the boot list).
#[derive(Debug, Clone, Default)]
pub struct BlockTemplatesRegistry {
    initialized: bool,
    pub registered_templates: IndexMap<String, WpBlockTemplate>,
}

fn registry(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<BlockTemplatesRegistry>> {
    let rc = ctx.st::<BlockTemplatesRegistry>();
    if !rc.borrow().initialized {
        rc.borrow_mut().initialized = true;
        let boot = ctx.reg::<BootBlockTemplates>().map(|b| b.0.clone()).unwrap_or_default();
        for (name, args) in boot {
            let _ = register_block_template(ctx, &name, args);
        }
    }
    rc
}

/// `register_block_template()` at boot (applied to every request's registry).
pub fn register_block_template_at_boot(b: &mut AppBuilder, template_name: &str, args: BlockTemplateArgs) {
    b.registry::<BootBlockTemplates>().0.push((template_name.to_string(), args));
}

/// `register_block_template( $template_name, $args )` /
/// `WP_Block_Templates_Registry::register()`.
pub fn register_block_template(ctx: &Ctx, template_name: &str, args: BlockTemplateArgs) -> Result<WpBlockTemplate, WpError> {
    static UPPER: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"[A-Z]+").unwrap());
    static NAME: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"^[a-z0-9_\-]+//[a-z0-9_\-]+$").unwrap());
    let is_registered = ctx.st::<BlockTemplatesRegistry>().borrow().registered_templates.contains_key(template_name);
    let (code, message) = if UPPER.is_match(template_name) {
        ("template_name_no_uppercase", rf_l10n::__(ctx, "Template names must not contain uppercase characters.", "default"))
    } else if !NAME.is_match(template_name) {
        ("template_no_prefix", rf_l10n::__(ctx, "Template names must contain a namespace prefix. Example: my-plugin//my-custom-template", "default"))
    } else if is_registered {
        (
            "template_already_registered",
            crate::sprintf::sprintf(&rf_l10n::__(ctx, "Template \"%s\" is already registered.", "default"), &[template_name]),
        )
    } else {
        ("", String::new())
    };
    if !message.is_empty() {
        crate::util::doing_it_wrong(ctx, "WP_Block_Templates_Registry::register", &message, "6.7.0");
        return Err(WpError::new(code, message));
    }
    let theme_name = crate::dirs::get_stylesheet(ctx);
    let (plugin, slug) = template_name.split_once("//").unwrap_or((template_name, ""));
    let default_template_types = get_default_block_template_types(ctx);
    let template = WpBlockTemplate {
        id: Some(format!("{theme_name}//{slug}")),
        theme: Some(theme_name),
        plugin: Some(plugin.to_string()),
        author: None,
        content: args.content.unwrap_or_default(),
        source: "plugin".into(),
        slug: Some(slug.to_string()),
        r#type: Some("wp_template".into()),
        title: args.title.unwrap_or_else(|| template_name.to_string()),
        description: args.description.unwrap_or_default(),
        status: Some("publish".into()),
        origin: Some("plugin".into()),
        is_custom: !default_template_types.contains_key(template_name),
        post_types: Some(args.post_types.unwrap_or_default()),
        ..Default::default()
    };
    ctx.st::<BlockTemplatesRegistry>().borrow_mut().registered_templates.insert(template_name.to_string(), template.clone());
    Ok(template)
}

/// `unregister_block_template( $template_name )`.
pub fn unregister_block_template(ctx: &Ctx, template_name: &str) -> Result<WpBlockTemplate, WpError> {
    let reg = registry(ctx);
    let removed = reg.borrow_mut().registered_templates.shift_remove(template_name);
    match removed {
        Some(t) => Ok(t),
        None => {
            let msg = crate::sprintf::sprintf(&rf_l10n::__(ctx, "Template \"%s\" is not registered.", "default"), &[template_name]);
            crate::util::doing_it_wrong(ctx, "WP_Block_Templates_Registry::unregister", &msg, "6.7.0");
            Err(WpError::new("template_not_registered", msg))
        }
    }
}

/// `WP_Block_Templates_Registry::get_all_registered()`.
pub fn get_all_registered_block_templates(ctx: &Ctx) -> IndexMap<String, WpBlockTemplate> {
    registry(ctx).borrow().registered_templates.clone()
}

/// `WP_Block_Templates_Registry::get_registered( $template_name )`.
pub fn get_registered_block_template(ctx: &Ctx, template_name: &str) -> Option<WpBlockTemplate> {
    registry(ctx).borrow().registered_templates.get(template_name).cloned()
}

/// `WP_Block_Templates_Registry::is_registered( $template_name )`.
pub fn is_block_template_registered(ctx: &Ctx, template_name: &str) -> bool {
    registry(ctx).borrow().registered_templates.contains_key(template_name)
}

/// `WP_Block_Templates_Registry::get_by_slug( $template_slug )`.
pub fn get_registered_block_template_by_slug(ctx: &Ctx, slug: &str) -> Option<WpBlockTemplate> {
    registry(ctx).borrow().registered_templates.values().find(|t| t.slug_str() == slug).cloned()
}

/// `WP_Block_Templates_Registry::get_by_query( $query )`.
pub fn get_registered_block_templates_by_query(ctx: &Ctx, query: &TemplateQuery) -> IndexMap<String, WpBlockTemplate> {
    let post_type = query.post_type.clone().unwrap_or_default();
    registry(ctx)
        .borrow()
        .registered_templates
        .iter()
        .filter(|(_, t)| {
            if !query.slug__in.is_empty() && !query.slug__in.iter().any(|s| s == t.slug_str()) {
                return false;
            }
            if !query.slug__not_in.is_empty() && query.slug__not_in.iter().any(|s| s == t.slug_str()) {
                return false;
            }
            if !post_type.is_empty() && !t.post_types.as_ref().is_some_and(|p| p.contains(&post_type)) {
                return false;
            }
            true
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

// ---------------------------------------------------------------------------------------
// Folders, areas and default types
// ---------------------------------------------------------------------------------------

/// The `$query` argument of `get_block_templates()`.
#[allow(non_snake_case)]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TemplateQuery {
    /// `slug__in`.
    pub slug__in: Vec<String>,
    /// `slug__not_in`.
    pub slug__not_in: Vec<String>,
    /// `area` (template parts only).
    pub area: Option<String>,
    /// `post_type`.
    pub post_type: Option<String>,
    /// `wp_id`.
    pub wp_id: Option<u64>,
}

impl TemplateQuery {
    /// The PHP array form (only the keys that are set).
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        if !self.slug__in.is_empty() {
            m.insert("slug__in".into(), json!(self.slug__in));
        }
        if !self.slug__not_in.is_empty() {
            m.insert("slug__not_in".into(), json!(self.slug__not_in));
        }
        if let Some(a) = &self.area {
            m.insert("area".into(), json!(a));
        }
        if let Some(p) = &self.post_type {
            m.insert("post_type".into(), json!(p));
        }
        if let Some(i) = self.wp_id {
            m.insert("wp_id".into(), json!(i));
        }
        Value::Object(m)
    }
}

/// `get_block_theme_folders( $theme_stylesheet )`.
pub fn get_block_theme_folders(ctx: &Ctx, theme_stylesheet: &str) -> crate::theme::BlockTemplateFolders {
    let theme = crate::themes::wp_get_theme(ctx, theme_stylesheet, "");
    if !theme.exists() {
        // Return the default folders if the theme doesn't exist.
        return crate::theme::BlockTemplateFolders::default();
    }
    theme.get_block_template_folders()
}

/// `get_allowed_block_template_part_areas()` (filter `default_wp_template_part_areas`).
pub fn get_allowed_block_template_part_areas(ctx: &Ctx) -> Vec<Value> {
    let x = |t: &str| rf_l10n::_x(ctx, t, "template part area", "default");
    let t = |s: &str| rf_l10n::__(ctx, s, "default");
    let defaults = json!([
        {
            "area": WP_TEMPLATE_PART_AREA_UNCATEGORIZED,
            "label": x("General"),
            "description": t("General templates often perform a specific role like displaying post content, and are not tied to any particular area."),
            "icon": "layout",
            "area_tag": "div",
        },
        {
            "area": WP_TEMPLATE_PART_AREA_HEADER,
            "label": x("Header"),
            "description": t("The Header template defines a page area that typically contains a title, logo, and main navigation."),
            "icon": "header",
            "area_tag": "header",
        },
        {
            "area": WP_TEMPLATE_PART_AREA_FOOTER,
            "label": x("Footer"),
            "description": t("The Footer template defines a page area that typically contains site credits, social links, or any other combination of blocks."),
            "icon": "footer",
            "area_tag": "footer",
        },
        {
            "area": WP_TEMPLATE_PART_AREA_NAVIGATION_OVERLAY,
            "label": x("Navigation Overlay"),
            "description": t("The Navigation Overlay template defines an overlay area that typically contains navigation links and can be toggled open and closed."),
            "icon": "navigation-overlay",
            "area_tag": "div",
        },
    ]);
    crate::theme::values_of(&apply_filters(ctx, "default_wp_template_part_areas", defaults, &[]))
}

/// `get_default_block_template_types()` (filter `default_template_types`): slug →
/// `{title, description}`.
pub fn get_default_block_template_types(ctx: &Ctx) -> IndexMap<String, Value> {
    let x = |s: &str| rf_l10n::_x(ctx, s, "Template name", "default");
    let t = |s: &str| rf_l10n::__(ctx, s, "default");
    let mut types: Vec<(String, Value)> = vec![
        ("index".into(), json!({"title": x("Index"), "description": t("Used as a fallback template for all pages when a more specific template is not defined.")})),
        ("home".into(), json!({"title": x("Blog Home"), "description": t("Displays the latest posts as either the site homepage or as the \"Posts page\" as defined under reading settings. If it exists, the Front Page template overrides this template when posts are shown on the homepage.")})),
        ("front-page".into(), json!({"title": x("Front Page"), "description": t("Displays your site's homepage, whether it is set to display latest posts or a static page. The Front Page template takes precedence over all templates.")})),
        ("singular".into(), json!({"title": x("Single Entries"), "description": t("Displays any single entry, such as a post or a page. This template will serve as a fallback when a more specific template (e.g. Single Post, Page, or Attachment) cannot be found.")})),
        ("single".into(), json!({"title": x("Single Posts"), "description": t("Displays a single post on your website unless a custom template has been applied to that post or a dedicated template exists.")})),
        ("page".into(), json!({"title": x("Pages"), "description": t("Displays a static page unless a custom template has been applied to that page or a dedicated template exists.")})),
        ("archive".into(), json!({"title": x("All Archives"), "description": t("Displays any archive, including posts by a single author, category, tag, taxonomy, custom post type, and date. This template will serve as a fallback when more specific templates (e.g. Category or Tag) cannot be found.")})),
        ("author".into(), json!({"title": x("Author Archives"), "description": t("Displays a single author's post archive. This template will serve as a fallback when a more specific template (e.g. Author: Admin) cannot be found.")})),
        ("category".into(), json!({"title": x("Category Archives"), "description": t("Displays a post category archive. This template will serve as a fallback when a more specific template (e.g. Category: Recipes) cannot be found.")})),
        ("taxonomy".into(), json!({"title": x("Taxonomy"), "description": t("Displays a custom taxonomy archive. Like categories and tags, taxonomies have terms which you use to classify things. For example: a taxonomy named \"Art\" can have multiple terms, such as \"Modern\" and \"18th Century.\" This template will serve as a fallback when a more specific template (e.g. Taxonomy: Art) cannot be found.")})),
        ("date".into(), json!({"title": x("Date Archives"), "description": t("Displays a post archive when a specific date is visited (e.g., example.com/2023/).")})),
        ("tag".into(), json!({"title": x("Tag Archives"), "description": t("Displays a post tag archive. This template will serve as a fallback when a more specific template (e.g. Tag: Pizza) cannot be found.")})),
        ("attachment".into(), json!({"title": t("Attachment Pages"), "description": t("Displays when a visitor views the dedicated page that exists for any media attachment.")})),
        ("search".into(), json!({"title": x("Search Results"), "description": t("Displays when a visitor performs a search on your website.")})),
        ("privacy-policy".into(), json!({"title": t("Privacy Policy"), "description": t("Displays your site's Privacy Policy page.")})),
        ("404".into(), json!({"title": x("Page: 404"), "description": t("Displays when a visitor views a non-existent page, such as a dead link or a mistyped URL.")})),
    ];
    // Add a title and description to post format templates.
    for (slug, name) in get_post_format_strings(ctx) {
        types.push((
            format!("taxonomy-post_format-post-format-{slug}"),
            json!({
                "title": crate::sprintf::sprintf(&x("Post Format: %s"), &[&name]),
                "description": crate::sprintf::sprintf(&t("Displays the %s post format archive."), &[&name]),
            }),
        ));
    }
    let v = apply_filters(ctx, "default_template_types", Value::Object(types.into_iter().collect()), &[]);
    match v {
        Value::Object(o) => o.into_iter().collect(),
        _ => IndexMap::new(),
    }
}

/// `get_post_format_strings()` (translated with the `Post format` context).
pub fn get_post_format_strings(ctx: &Ctx) -> IndexMap<String, String> {
    rf_models::posts::formats::get_post_format_strings()
        .into_iter()
        .map(|(k, v)| (k.to_string(), rf_l10n::_x(ctx, v, "Post format", "default")))
        .collect()
}

/// `_filter_block_template_part_area( $type )`.
pub fn _filter_block_template_part_area(ctx: &Ctx, ty: &str) -> String {
    let allowed: Vec<String> = get_allowed_block_template_part_areas(ctx).iter().map(|i| i.get("area").map(to_php_string).unwrap_or_default()).collect();
    if allowed.iter().any(|a| a == ty) {
        return ty.to_string();
    }
    let warning = crate::sprintf::sprintf(
        &rf_l10n::__(ctx, "\"%1$s\" is not a supported wp_template_part area value and has been added as \"%2$s\".", "default"),
        &[ty, WP_TEMPLATE_PART_AREA_UNCATEGORIZED],
    );
    crate::util::wp_trigger_error(ctx, "_filter_block_template_part_area", &warning);
    WP_TEMPLATE_PART_AREA_UNCATEGORIZED.to_string()
}

#[derive(Default)]
struct TemplatePathCache(HashMap<String, Vec<String>>);

fn walk_html(dir: &str, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = format!("{dir}/{name}");
        let is_dir = e.file_type().map(|t| t.is_dir() || (t.is_symlink() && std::path::Path::new(&path).is_dir())).unwrap_or(false);
        if is_dir {
            walk_html(&path, out);
        } else if name.len() > 5 && name.to_ascii_lowercase().ends_with(".html") {
            out.push(path);
        }
    }
}

/// `_get_block_templates_paths( $base_directory )`: all `.html` files below the directory
/// (in directory-iteration order, like `RecursiveDirectoryIterator`).
pub fn _get_block_templates_paths(ctx: &Ctx, base_directory: &str) -> Vec<String> {
    if let Some(v) = ctx.st::<TemplatePathCache>().borrow().0.get(base_directory) {
        return v.clone();
    }
    let mut list = Vec::new();
    if crate::util::is_dir(base_directory) {
        walk_html(base_directory, &mut list);
    }
    ctx.st::<TemplatePathCache>().borrow_mut().0.insert(base_directory.to_string(), list.clone());
    list
}

/// A template file found in a theme (`_get_block_template_file()` /
/// `_get_block_templates_files()` items).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TemplateFile {
    pub slug: String,
    pub path: String,
    pub theme: String,
    pub r#type: String,
    pub title: Option<String>,
    pub post_types: Option<Vec<String>>,
    pub area: Option<String>,
}

/// `_get_block_template_file( $template_type, $slug )`.
pub fn _get_block_template_file(ctx: &Ctx, template_type: &str, slug: &str) -> Option<TemplateFile> {
    if template_type != "wp_template" && template_type != "wp_template_part" {
        return None;
    }
    let mut themes: IndexMap<String, String> = IndexMap::new();
    themes.insert(crate::dirs::get_stylesheet(ctx), crate::dirs::get_stylesheet_directory(ctx));
    themes.insert(crate::dirs::get_template(ctx), crate::dirs::get_template_directory(ctx));
    for (theme_slug, theme_dir) in themes {
        let base = get_block_theme_folders(ctx, &theme_slug);
        let template_dir = format!("{theme_dir}/{}", base.get(template_type));
        let file_path = format!("{template_dir}/{slug}.html");
        let (Some(template_file), Some(template_root)) = (crate::util::realpath(&file_path), crate::util::realpath(&template_dir)) else {
            continue;
        };
        if crate::util::wp_normalize_path(&template_file).starts_with(&rf_core::util::trailingslashit(&crate::util::wp_normalize_path(&template_root))) {
            let item = TemplateFile { slug: slug.to_string(), path: template_file, theme: theme_slug, r#type: template_type.to_string(), ..Default::default() };
            if template_type == "wp_template_part" {
                return Some(_add_block_template_part_area_info(ctx, item));
            }
            return Some(_add_block_template_info(ctx, item));
        }
    }
    None
}

/// `_get_block_templates_files( $template_type, $query )`.
pub fn _get_block_templates_files(ctx: &Ctx, template_type: &str, query: &TemplateQuery) -> Vec<TemplateFile> {
    if template_type != "wp_template" && template_type != "wp_template_part" {
        return Vec::new();
    }
    let default_template_types = if template_type == "wp_template" { get_default_block_template_types(ctx) } else { IndexMap::new() };
    let post_type = query.post_type.clone().unwrap_or_default();
    let stylesheet = crate::dirs::get_stylesheet(ctx);
    let template = crate::dirs::get_template(ctx);
    let mut themes: IndexMap<String, String> = IndexMap::new();
    themes.insert(stylesheet.clone(), crate::dirs::get_stylesheet_directory(ctx));
    // Add the parent theme if it's not the same as the current theme.
    if stylesheet != template {
        themes.insert(template.clone(), crate::dirs::get_template_directory(ctx));
    }
    let mut template_files: IndexMap<String, TemplateFile> = IndexMap::new();
    for (theme_slug, theme_dir) in themes {
        let base_paths = get_block_theme_folders(ctx, &theme_slug);
        let base = base_paths.get(template_type).to_string();
        for template_file in _get_block_templates_paths(ctx, &format!("{theme_dir}/{base}")) {
            let needle = format!("{base}/");
            let start = template_file.find(&needle).map(|p| p + 1 + base.len()).unwrap_or(1 + base.len());
            let end = template_file.len().saturating_sub(5);
            let template_slug = if start <= end { template_file[start..end].to_string() } else { String::new() };
            // Skip this item if its slug doesn't match any of the slugs to include.
            if !query.slug__in.is_empty() && !query.slug__in.contains(&template_slug) {
                continue;
            }
            // Skip this item if its slug matches any of the slugs to skip.
            if !query.slug__not_in.is_empty() && query.slug__not_in.contains(&template_slug) {
                continue;
            }
            // The child theme items (stylesheet) are processed before the parent theme's
            // items (template). If a child theme defines a template, prevent the parent
            // template from being added to the list as well.
            if template_files.contains_key(&template_slug) {
                continue;
            }
            let item = TemplateFile {
                slug: template_slug.clone(),
                path: template_file.clone(),
                theme: theme_slug.clone(),
                r#type: template_type.to_string(),
                ..Default::default()
            };
            if template_type == "wp_template_part" {
                let candidate = _add_block_template_part_area_info(ctx, item);
                if query.area.is_none() || query.area == candidate.area {
                    template_files.insert(template_slug.clone(), candidate);
                }
            } else {
                let candidate = _add_block_template_info(ctx, item);
                let is_custom = !default_template_types.contains_key(&candidate.slug);
                if post_type.is_empty() || candidate.post_types.as_ref().is_some_and(|p| p.contains(&post_type)) {
                    template_files.insert(template_slug.clone(), candidate.clone());
                }
                // The custom templates with no associated post types are available for all post types.
                if !post_type.is_empty() && candidate.post_types.is_none() && is_custom {
                    template_files.insert(template_slug.clone(), candidate);
                }
            }
        }
    }
    template_files.into_values().collect()
}

/// `_add_block_template_info( $template_item )`.
pub fn _add_block_template_info(ctx: &Ctx, mut item: TemplateFile) -> TemplateFile {
    if !rf_themejson::theme_env::wp_theme_has_theme_json(ctx) {
        return item;
    }
    let theme_data = rf_themejson::global_styles::wp_get_theme_data_custom_templates(ctx);
    if let Some(d) = theme_data.get(&item.slug).filter(|v| !v.is_null()) {
        item.title = d.get("title").filter(|v| !v.is_null()).map(to_php_string);
        item.post_types = d.get("postTypes").filter(|v| !v.is_null()).map(|v| crate::theme::values_of(v).iter().map(to_php_string).collect());
    }
    item
}

/// `_add_block_template_part_area_info( $template_info )`.
pub fn _add_block_template_part_area_info(ctx: &Ctx, mut info: TemplateFile) -> TemplateFile {
    let theme_data = if rf_themejson::theme_env::wp_theme_has_theme_json(ctx) {
        rf_themejson::global_styles::wp_get_theme_data_template_parts(ctx)
    } else {
        IndexMap::new()
    };
    match theme_data.get(&info.slug).and_then(|d| d.get("area").filter(|v| !v.is_null()).map(|a| (d, a))) {
        Some((d, area)) => {
            info.title = d.get("title").filter(|v| !v.is_null()).map(to_php_string);
            info.area = Some(_filter_block_template_part_area(ctx, &to_php_string(area)));
        }
        None => info.area = Some(WP_TEMPLATE_PART_AREA_UNCATEGORIZED.to_string()),
    }
    info
}

/// `_flatten_blocks( &$blocks )`: all blocks, breadth-first (copies).
pub fn _flatten_blocks(blocks: &[ParsedBlock]) -> Vec<ParsedBlock> {
    let mut all = Vec::new();
    let mut queue: std::collections::VecDeque<&ParsedBlock> = blocks.iter().collect();
    while let Some(b) = queue.pop_front() {
        all.push(b.clone());
        queue.extend(b.inner_blocks.iter());
    }
    all
}

/// `_inject_theme_attribute_in_template_part_block( &$block )`.
pub fn _inject_theme_attribute_in_template_part_block(ctx: &Ctx, block: &mut ParsedBlock) {
    rf_blocks::block_hooks::inject_theme_attribute_in_template_part_block(ctx, block);
}

/// `_remove_theme_attribute_from_template_part_block( &$block )`.
pub fn _remove_theme_attribute_from_template_part_block(block: &mut ParsedBlock) {
    if block.block_name.as_deref() == Some("core/template-part")
        && let Value::Object(a) = &mut block.attrs
        && a.get("theme").is_some_and(|v| !v.is_null())
    {
        a.shift_remove("theme");
    }
}

fn walk_blocks_mut(blocks: &mut [ParsedBlock], f: &mut dyn FnMut(&mut ParsedBlock) -> bool) -> bool {
    let mut changed = false;
    for b in blocks.iter_mut() {
        changed |= f(b);
        changed |= walk_blocks_mut(&mut b.inner_blocks, f);
    }
    changed
}

/// `_inject_theme_attribute_in_block_template_content( $template_content )` (deprecated
/// since 6.4.0): adds the active theme as `theme` attribute to template-part blocks
/// without one. Returns the content unchanged when no block needed it.
pub fn _inject_theme_attribute_in_block_template_content(ctx: &Ctx, template_content: &str) -> String {
    crate::util::_deprecated_function(
        ctx,
        "_inject_theme_attribute_in_block_template_content",
        "6.4.0",
        "traverse_and_serialize_blocks( parse_blocks( $template_content ), \"_inject_theme_attribute_in_template_part_block\" )",
    );
    let mut blocks = rf_blocks::parse_blocks(template_content);
    let stylesheet = crate::dirs::get_stylesheet(ctx);
    let changed = walk_blocks_mut(&mut blocks, &mut |b| {
        if b.block_name.as_deref() != Some("core/template-part") {
            return false;
        }
        if !b.attrs.is_object() {
            b.attrs = Value::Object(Map::new());
        }
        let Value::Object(a) = &mut b.attrs else { return false };
        if a.get("theme").is_some_and(|v| !v.is_null()) {
            return false;
        }
        a.insert("theme".into(), json!(stylesheet));
        true
    });
    if changed { blocks.iter().map(rf_blocks::serialize::serialize_block).collect() } else { template_content.to_string() }
}

/// `_remove_theme_attribute_in_block_template_content( $template_content )` (deprecated
/// since 6.4.0): removes the `theme` attribute from template-part blocks.
pub fn _remove_theme_attribute_in_block_template_content(ctx: &Ctx, template_content: &str) -> String {
    crate::util::_deprecated_function(
        ctx,
        "_remove_theme_attribute_in_block_template_content",
        "6.4.0",
        "traverse_and_serialize_blocks( parse_blocks( $template_content ), \"_remove_theme_attribute_from_template_part_block\" )",
    );
    let mut blocks = rf_blocks::parse_blocks(template_content);
    let changed = walk_blocks_mut(&mut blocks, &mut |b| {
        if b.block_name.as_deref() != Some("core/template-part") {
            return false;
        }
        let Value::Object(a) = &mut b.attrs else { return false };
        if !a.get("theme").is_some_and(|v| !v.is_null()) {
            return false;
        }
        a.shift_remove("theme");
        true
    });
    if changed { blocks.iter().map(rf_blocks::serialize::serialize_block).collect() } else { template_content.to_string() }
}

fn apply_hooks(ctx: &Ctx, template: &WpBlockTemplate, content: &str) -> String {
    rf_blocks::apply_block_hooks_to_content(ctx, content, Some(&template.to_value()), HookedBlocksCallback::InsertAndSetIgnored)
}

fn apply_hooks_to_template(ctx: &Ctx, template: &mut WpBlockTemplate, wrapper_attrs: Value) {
    if template.r#type.as_deref() == Some("wp_template_part") {
        // In order for hooked blocks to be inserted at positions first_child and last_child
        // in a template part, we need to wrap its content a mock template part block and
        // traverse it.
        let content = rf_blocks::get_comment_delimited_block_content(Some("core/template-part"), &wrapper_attrs, &template.content);
        let content = apply_hooks(ctx, template, &content);
        template.content = rf_blocks::remove_serialized_parent_block(&content);
    } else {
        template.content = apply_hooks(ctx, template, &template.content.clone());
    }
}

/// `_build_block_template_result_from_file( $template_file, $template_type )`.
pub fn _build_block_template_result_from_file(ctx: &Ctx, template_file: &TemplateFile, template_type: &str) -> WpBlockTemplate {
    let default_template_types = get_default_block_template_types(ctx);
    let theme = crate::dirs::get_stylesheet(ctx);
    let mut t = WpBlockTemplate {
        id: Some(format!("{theme}//{}", template_file.slug)),
        theme: Some(theme),
        content: std::fs::read(&template_file.path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(),
        slug: Some(template_file.slug.clone()),
        source: "theme".into(),
        r#type: Some(template_type.to_string()),
        title: template_file.title.clone().filter(|s| !s.is_empty() && s != "0").unwrap_or_else(|| template_file.slug.clone()),
        status: Some("publish".into()),
        has_theme_file: Some(true),
        is_custom: true,
        modified: None,
        date: None,
        ..Default::default()
    };
    if template_type == "wp_template"
        && let Some(reg) = get_registered_block_template_by_slug(ctx, &template_file.slug)
    {
        t.plugin = reg.plugin.clone();
        if t.title.is_empty() || Some(&t.title) == t.slug.as_ref() {
            t.title = reg.title.clone();
        }
        if t.description.is_empty() {
            t.description = reg.description.clone();
        }
    }
    if template_type == "wp_template"
        && let Some(d) = default_template_types.get(&template_file.slug)
    {
        t.description = d.get("description").map(to_php_string).unwrap_or_default();
        t.title = d.get("title").map(to_php_string).unwrap_or_default();
        t.is_custom = false;
    }
    if template_type == "wp_template" && template_file.post_types.is_some() {
        t.post_types = template_file.post_types.clone();
    }
    if template_type == "wp_template_part" && template_file.area.is_some() {
        t.area = template_file.area.clone();
    }
    apply_hooks_to_template(ctx, &mut t, Value::Array(Vec::new()));
    t
}

fn wp_query_first(ctx: &Ctx, post_type: &str, field: &str, value: &str, limit: u32) -> Vec<rf_models::Post> {
    if !ctx.app.has_db() {
        return Vec::new();
    }
    let db = ctx.db();
    let sql = format!(
        "SELECT * FROM {} WHERE {field} = ? AND post_type = ? AND post_status = 'publish' ORDER BY post_date DESC LIMIT {limit}",
        db.posts()
    );
    db.get_results(&sql, (value.to_string(), post_type.to_string())).unwrap_or_default().iter().map(rf_models::Post::from_row).collect()
}

/// `_wp_build_title_and_description_for_single_post_type_block_template()`.
pub fn _wp_build_title_and_description_for_single_post_type_block_template(ctx: &Ctx, post_type: &str, slug: &str, template: &mut WpBlockTemplate) -> bool {
    let singular = rf_models::post_types::get_post_type_object(ctx, post_type).and_then(|p| p.labels.get("singular_name").cloned()).unwrap_or_default();
    let posts = wp_query_first(ctx, post_type, "post_name", slug, 1);
    let Some(post) = posts.first() else {
        template.title = crate::sprintf::sprintf(&rf_l10n::__(ctx, "Not found: %1$s (%2$s)", "default"), &[&singular, slug]);
        return false;
    };
    let post_title = post.post_title.clone();
    template.title = crate::sprintf::sprintf(&rf_l10n::__(ctx, "%1$s: %2$s", "default"), &[&singular, &post_title]);
    template.description = crate::sprintf::sprintf(&rf_l10n::__(ctx, "Template for %s", "default"), &[&post_title]);
    // WordPress queries posts with the same title with `posts_per_page => 1`, so the
    // "(slug)" disambiguation can never trigger; nothing to do.
    true
}

fn term_query(ctx: &Ctx, taxonomy: &str, field: &str, value: &str, limit: u32) -> Vec<rf_models::Term> {
    if !ctx.app.has_db() {
        return Vec::new();
    }
    let db = ctx.db();
    let sql = format!(
        "SELECT t.*, tt.* FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id WHERE tt.taxonomy = ? AND t.{field} = ? ORDER BY t.name ASC LIMIT {limit}",
        db.terms(),
        db.term_taxonomy()
    );
    db.get_results(&sql, (taxonomy.to_string(), value.to_string())).unwrap_or_default().iter().map(rf_models::Term::from_row).collect()
}

/// `_wp_build_title_and_description_for_taxonomy_block_template()`.
pub fn _wp_build_title_and_description_for_taxonomy_block_template(ctx: &Ctx, taxonomy: &str, slug: &str, template: &mut WpBlockTemplate) -> bool {
    let singular = rf_models::taxonomies::get_taxonomy(ctx, taxonomy).and_then(|t| t.labels.get("singular_name").cloned()).unwrap_or_default();
    let terms = term_query(ctx, taxonomy, "slug", slug, 1);
    let Some(term) = terms.first() else {
        template.title = crate::sprintf::sprintf(&rf_l10n::__(ctx, "Not found: %1$s (%2$s)", "default"), &[&singular, slug]);
        return false;
    };
    let term_title = term.name.clone();
    template.title = crate::sprintf::sprintf(&rf_l10n::__(ctx, "%1$s: %2$s", "default"), &[&singular, &term_title]);
    template.description = crate::sprintf::sprintf(&rf_l10n::__(ctx, "Template for %s", "default"), &[&term_title]);
    if term_query(ctx, taxonomy, "name", &term_title, 2).len() > 1 {
        template.title = crate::sprintf::sprintf(&rf_l10n::__(ctx, "%1$s (%2$s)", "default"), &[&template.title.clone(), slug]);
    }
    true
}

/// `_build_block_template_object_from_post_object( $post, $terms, $meta )`. `terms` holds
/// `wp_theme` and optionally `wp_template_part_area`; `meta` holds `origin` and
/// `is_wp_suggestion`.
pub fn _build_block_template_object_from_post_object(
    ctx: &Ctx,
    post: &rf_models::Post,
    terms: &IndexMap<String, Option<String>>,
    meta: &IndexMap<String, Value>,
) -> Result<WpBlockTemplate, WpError> {
    let Some(theme) = terms.get("wp_theme").cloned().flatten().filter(|s| !s.is_empty() && s != "0") else {
        return Err(WpError::new("template_missing_theme", rf_l10n::__(ctx, "No theme is defined for this template.", "default")));
    };
    let default_template_types = get_default_block_template_types(ctx);
    let template_file = _get_block_template_file(ctx, &post.post_type, &post.post_name);
    let has_theme_file = crate::dirs::get_stylesheet(ctx) == theme && template_file.is_some();
    let origin = meta.get("origin").filter(|v| truthy(v)).map(to_php_string);
    let mut t = WpBlockTemplate {
        wp_id: Some(post.id),
        id: Some(format!("{theme}//{}", post.post_name)),
        theme: Some(theme),
        content: post.post_content.clone(),
        slug: Some(post.post_name.clone()),
        source: "custom".into(),
        origin,
        r#type: Some(post.post_type.clone()),
        description: post.post_excerpt.clone(),
        title: post.post_title.clone(),
        status: Some(post.post_status.clone()),
        has_theme_file: Some(has_theme_file),
        is_custom: !meta.get("is_wp_suggestion").is_some_and(truthy),
        author: Some(json!(post.post_author.to_string())),
        modified: Some(post.post_modified.clone()),
        date: Some(post.post_date.clone()),
        ..Default::default()
    };
    if post.post_type == "wp_template"
        && has_theme_file
        && let Some(pt) = template_file.as_ref().and_then(|f| f.post_types.clone())
    {
        t.post_types = Some(pt);
    }
    if post.post_type == "wp_template" && default_template_types.contains_key(&post.post_name) {
        t.is_custom = false;
    }
    if post.post_type == "wp_template_part"
        && let Some(area) = terms.get("wp_template_part_area")
    {
        t.area = area.clone();
    }
    Ok(t)
}

fn first_term_name(ctx: &Ctx, post_id: u64, taxonomy: &str) -> Result<Option<String>, WpError> {
    match rf_models::terms::get_the_terms(ctx, post_id, taxonomy) {
        Ok(Ok(Some(terms))) => Ok(terms.first().map(|t| t.name.clone())),
        Ok(Ok(None)) => Ok(None),
        Ok(Err(e)) => Err(e),
        Err(e) => Err(WpError::new("db_error", e.to_string())),
    }
}

/// `_build_block_template_result_from_post( $post )`.
pub fn _build_block_template_result_from_post(ctx: &Ctx, post: &rf_models::Post) -> Result<WpBlockTemplate, WpError> {
    let mut post = post.clone();
    let post_id = rf_models::revisions::wp_is_post_revision(ctx, post.id).ok().flatten().unwrap_or(post.id);
    let parent_post = rf_models::posts::get_post(ctx, post_id).ok().flatten().unwrap_or_else(|| post.clone());
    post.post_name = parent_post.post_name.clone();
    post.post_type = parent_post.post_type.clone();
    let theme = first_term_name(ctx, parent_post.id, "wp_theme")?;
    let Some(theme) = theme else {
        return Err(WpError::new("template_missing_theme", rf_l10n::__(ctx, "No theme is defined for this template.", "default")));
    };
    let mut terms: IndexMap<String, Option<String>> = IndexMap::new();
    terms.insert("wp_theme".into(), Some(theme));
    if parent_post.post_type == "wp_template_part"
        && let Ok(Some(area)) = first_term_name(ctx, parent_post.id, "wp_template_part_area")
    {
        terms.insert("wp_template_part_area".into(), Some(area));
    }
    let mut meta = IndexMap::new();
    meta.insert("origin".into(), rf_models::meta::get_post_meta(ctx, parent_post.id, "origin", true).unwrap_or(json!("")));
    meta.insert("is_wp_suggestion".into(), rf_models::meta::get_post_meta(ctx, parent_post.id, "is_wp_suggestion", true).unwrap_or(json!("")));
    let mut t = _build_block_template_object_from_post_object(ctx, &post, &terms, &meta)?;

    // Check for a block template without a description and title or with a title equal to the slug.
    if parent_post.post_type == "wp_template" && t.description.is_empty() && (t.title.is_empty() || Some(&t.title) == t.slug.as_ref()) {
        static RE: once_cell::sync::Lazy<regex::Regex> =
            once_cell::sync::Lazy::new(|| regex::Regex::new(r"(author|page|single|tag|category|taxonomy)-(.+)").unwrap());
        let slug = t.slug_str().to_string();
        if let Some(c) = RE.captures(&slug) {
            let ty = c[1].to_string();
            let slug_remaining = c[2].to_string();
            match ty.as_str() {
                "author" => {
                    let nice_name = slug_remaining.clone();
                    let users = author_display_names(ctx, &nice_name, "user_nicename");
                    if users.is_empty() {
                        t.title = crate::sprintf::sprintf(&rf_l10n::__(ctx, "Deleted author: %s", "default"), &[&nice_name]);
                    } else {
                        let author_name = users[0].clone();
                        t.title = crate::sprintf::sprintf(&rf_l10n::__(ctx, "Author: %s", "default"), &[&author_name]);
                        t.description = crate::sprintf::sprintf(&rf_l10n::__(ctx, "Template for %s", "default"), &[&author_name]);
                        if author_display_names(ctx, &author_name, "display_name").len() > 1 {
                            t.title = crate::sprintf::sprintf(&rf_l10n::__(ctx, "%1$s (%2$s)", "default"), &[&t.title.clone(), &nice_name]);
                        }
                    }
                }
                "page" => {
                    _wp_build_title_and_description_for_single_post_type_block_template(ctx, "page", &slug_remaining, &mut t);
                }
                "single" => {
                    for post_type in rf_models::post_types::get_post_types(ctx, &json!({}), "and") {
                        let prefix = format!("{post_type}-");
                        if let Some(rest) = slug_remaining.strip_prefix(&prefix)
                            && _wp_build_title_and_description_for_single_post_type_block_template(ctx, &post_type, rest, &mut t)
                        {
                            break;
                        }
                    }
                }
                "tag" => {
                    _wp_build_title_and_description_for_taxonomy_block_template(ctx, "post_tag", &slug_remaining, &mut t);
                }
                "category" => {
                    _wp_build_title_and_description_for_taxonomy_block_template(ctx, "category", &slug_remaining, &mut t);
                }
                "taxonomy" => {
                    for taxonomy in rf_models::taxonomies::get_taxonomies(ctx, &json!({}), "and") {
                        let prefix = format!("{taxonomy}-");
                        if let Some(rest) = slug_remaining.strip_prefix(&prefix)
                            && _wp_build_title_and_description_for_taxonomy_block_template(ctx, &taxonomy, rest, &mut t)
                        {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if post.post_type == "wp_template"
        && let Some(reg) = get_registered_block_template_by_slug(ctx, t.slug_str())
    {
        t.plugin = reg.plugin.clone();
        if t.origin.as_deref() != Some("theme") && t.source != "theme" {
            t.origin = Some("plugin".into());
        }
        if t.title.is_empty() || Some(&t.title) == t.slug.as_ref() {
            t.title = reg.title.clone();
        }
        if t.description.is_empty() {
            t.description = reg.description.clone();
        }
    }

    let mut wrapper_attrs = Value::Array(Vec::new());
    if t.r#type.as_deref() == Some("wp_template_part") {
        let existing = rf_models::meta::get_post_meta(ctx, post.id, "_wp_ignored_hooked_blocks", true).unwrap_or(Value::Null);
        if truthy(&existing) {
            let decoded: Value = serde_json::from_str(&to_php_string(&existing)).unwrap_or(Value::Null);
            wrapper_attrs = json!({"metadata": {"ignoredHookedBlocks": decoded}});
        }
    }
    apply_hooks_to_template(ctx, &mut t, wrapper_attrs);
    Ok(t)
}

fn author_display_names(ctx: &Ctx, search: &str, column: &str) -> Vec<String> {
    let args = json!({"capability": "edit_posts", "search": search, "search_columns": [column], "fields": "display_name"});
    match rf_models::users::query::get_users(ctx, &args) {
        Ok(rf_models::users::query::UserQueryResult::Col(c)) => c,
        Ok(rf_models::users::query::UserQueryResult::Users(u)) => u.into_iter().map(|u| u.display_name).collect(),
        _ => Vec::new(),
    }
}

/// The `WP_Query` of `get_block_templates()` / `get_block_template()` (tax query on
/// `wp_theme` by name, optionally `wp_template_part_area`).
#[allow(clippy::too_many_arguments)]
fn query_template_posts(
    ctx: &Ctx,
    template_type: &str,
    theme: &str,
    area: Option<&str>,
    statuses: &[&str],
    names: &[String],
    p: Option<u64>,
    limit: Option<usize>,
) -> Vec<rf_models::Post> {
    if !ctx.app.has_db() {
        return Vec::new();
    }
    let db = ctx.db();
    let tt_ids = |tax: &str, name: &str| -> Vec<String> {
        let sql = format!(
            "SELECT tt.term_taxonomy_id FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id WHERE tt.taxonomy = ? AND t.name = ?",
            db.terms(),
            db.term_taxonomy()
        );
        db.get_col(&sql, (tax.to_string(), name.to_string())).unwrap_or_default()
    };
    let theme_tt = tt_ids("wp_theme", theme);
    if theme_tt.is_empty() {
        return Vec::new();
    }
    // The SQL WP_Query builds for these arguments (same joins, grouping and ordering, so
    // MySQL breaks `post_date` ties the same way).
    let posts_t = db.posts();
    let rel = db.term_relationships();
    let mut join = format!(" LEFT JOIN {rel} ON ({posts_t}.ID = {rel}.object_id)");
    let mut tax = format!("{rel}.term_taxonomy_id IN ({})", theme_tt.join(","));
    if let Some(area) = area {
        let area_tt = tt_ids("wp_template_part_area", area);
        if area_tt.is_empty() {
            return Vec::new();
        }
        join.push_str(&format!(" LEFT JOIN {rel} AS tt1 ON ({posts_t}.ID = tt1.object_id)"));
        tax = format!("{tax} AND tt1.term_taxonomy_id IN ({})", area_tt.join(","));
    }
    let mut where_ = String::new();
    if let Some(id) = p {
        where_.push_str(&format!(" AND {posts_t}.ID = {id}"));
    }
    where_.push_str(&format!(" AND ( {tax} )"));
    let mut params: Vec<String> = Vec::new();
    if !names.is_empty() {
        where_.push_str(&format!(" AND {posts_t}.post_name IN ({})", rf_core::db::placeholders(names.len())));
        params.extend(names.iter().cloned());
    }
    where_.push_str(&format!(" AND {posts_t}.post_type = ?"));
    params.push(template_type.to_string());
    let statuses_sql = statuses.iter().map(|s| format!("{posts_t}.post_status = '{s}'")).collect::<Vec<_>>().join(" OR ");
    where_.push_str(&format!(" AND (({statuses_sql}))"));
    let base = format!("FROM {posts_t}{join} WHERE 1=1{where_} GROUP BY {posts_t}.ID ORDER BY {posts_t}.post_date DESC");
    match limit {
        // WP_Query splits limited queries: IDs first, then the posts.
        Some(l) => {
            let ids = db.get_col(&format!("SELECT {posts_t}.ID {base} LIMIT 0, {l}"), rf_core::db::params(&params)).unwrap_or_default();
            ids.iter().filter_map(|id| rf_models::posts::get_post(ctx, id.parse().ok()?).ok().flatten()).collect()
        }
        None => db
            .get_results(&format!("SELECT {posts_t}.* {base}"), rf_core::db::params(&params))
            .unwrap_or_default()
            .iter()
            .map(rf_models::Post::from_row)
            .collect(),
    }
}

fn templates_from_value(v: &Value) -> Vec<WpBlockTemplate> {
    crate::theme::values_of(v).iter().filter_map(WpBlockTemplate::from_value).collect()
}

fn templates_to_value(list: &[WpBlockTemplate]) -> Value {
    Value::Array(list.iter().map(WpBlockTemplate::to_value).collect())
}

/// `get_block_templates( $query, $template_type )` (filters `pre_get_block_templates`,
/// `get_block_templates`).
pub fn get_block_templates(ctx: &Ctx, query: &TemplateQuery, template_type: &str) -> Vec<WpBlockTemplate> {
    let pre = apply_filters(ctx, "pre_get_block_templates", Value::Null, &[query.to_value(), json!(template_type)]);
    if !pre.is_null() {
        return templates_from_value(&pre);
    }
    let post_type = query.post_type.clone().unwrap_or_default();
    let area = if template_type == "wp_template_part" { query.area.as_deref() } else { None };
    let (statuses, p): (&[&str], Option<u64>) = match query.wp_id {
        // This is only needed for the regular templates/template parts post type listing and editor.
        Some(id) => (&["auto-draft", "draft", "publish"], Some(id)),
        None => (&["publish"], None),
    };
    let limit = if query.slug__in.is_empty() {
        None
    } else {
        let mut uniq: Vec<&String> = Vec::new();
        for s in &query.slug__in {
            if !uniq.contains(&s) {
                uniq.push(s);
            }
        }
        Some(uniq.len())
    };
    let posts = query_template_posts(ctx, template_type, &crate::dirs::get_stylesheet(ctx), area, statuses, &query.slug__in, p, limit);
    let mut query_result: Vec<WpBlockTemplate> = Vec::new();
    for post in posts {
        let Ok(template) = _build_block_template_result_from_post(ctx, &post) else { continue };
        if !post_type.is_empty() && !template.is_custom {
            continue;
        }
        if !post_type.is_empty() && template.post_types.as_ref().is_some_and(|pt| !pt.contains(&post_type)) {
            continue;
        }
        query_result.push(template);
    }

    if query.wp_id.is_none() {
        // If the query has found some user templates, those have priority over the theme
        // files, so we need to remove them from the theme files query.
        let mut q = query.clone();
        q.slug__not_in = query_result.iter().map(|t| t.slug_str().to_string()).collect();
        // We need to unset the post_type query param because some templates would be
        // excluded otherwise, like `page.html` when looking for `page` templates. We need
        // all templates so we can exclude duplicates from plugin-registered templates.
        let mut files_query = q.clone();
        files_query.post_type = None;
        let template_files = _get_block_templates_files(ctx, template_type, &files_query);
        let default_template_types = get_default_block_template_types(ctx);
        for template_file in &template_files {
            // If the query doesn't specify a post type, or it does and the template matches the post type, add it.
            if query.post_type.is_none() || template_file.post_types.as_ref().is_some_and(|pt| pt.contains(&post_type)) {
                query_result.push(_build_block_template_result_from_file(ctx, template_file, template_type));
            } else if template_file.post_types.is_none() {
                // The custom templates with no associated post types are available for all
                // post types as long as they are not default templates.
                let candidate = _build_block_template_result_from_file(ctx, template_file, template_type);
                if !default_template_types.contains_key(candidate.slug_str()) {
                    query_result.push(candidate);
                }
            }
        }
        if template_type == "wp_template" {
            // Add templates registered in the template registry. Filtering out the ones which have a theme file.
            let registered = get_registered_block_templates_by_query(ctx, &q);
            for (_, mut t) in registered {
                if template_files.iter().any(|f| f.slug == t.slug_str()) {
                    continue;
                }
                t.content = apply_hooks(ctx, &t, &t.content.clone());
                query_result.push(t);
            }
        }
    }
    let v = apply_filters(ctx, "get_block_templates", templates_to_value(&query_result), &[query.to_value(), json!(template_type)]);
    templates_from_value(&v)
}

/// `get_block_template( $id, $template_type )` (filters `pre_get_block_template`,
/// `get_block_template`).
pub fn get_block_template(ctx: &Ctx, id: &str, template_type: &str) -> Option<WpBlockTemplate> {
    let pre = apply_filters(ctx, "pre_get_block_template", Value::Null, &[json!(id), json!(template_type)]);
    if !pre.is_null() {
        return WpBlockTemplate::from_value(&pre);
    }
    let (theme, slug) = id.split_once("//")?;
    let posts = query_template_posts(ctx, template_type, theme, None, &["auto-draft", "draft", "publish", "trash"], &[slug.to_string()], None, Some(1));
    if let Some(post) = posts.first()
        && let Ok(t) = _build_block_template_result_from_post(ctx, post)
    {
        return Some(t);
    }
    let block_template = get_block_file_template(ctx, id, template_type);
    let v = apply_filters(
        ctx,
        "get_block_template",
        block_template.as_ref().map(WpBlockTemplate::to_value).unwrap_or(Value::Null),
        &[json!(id), json!(template_type)],
    );
    WpBlockTemplate::from_value(&v)
}

/// `get_block_file_template( $id, $template_type )` (filters `pre_get_block_file_template`,
/// `get_block_file_template`).
pub fn get_block_file_template(ctx: &Ctx, id: &str, template_type: &str) -> Option<WpBlockTemplate> {
    let pre = apply_filters(ctx, "pre_get_block_file_template", Value::Null, &[json!(id), json!(template_type)]);
    if !pre.is_null() {
        return WpBlockTemplate::from_value(&pre);
    }
    let finish = |t: Option<WpBlockTemplate>| -> Option<WpBlockTemplate> {
        let v = apply_filters(ctx, "get_block_file_template", t.as_ref().map(WpBlockTemplate::to_value).unwrap_or(Value::Null), &[json!(id), json!(template_type)]);
        WpBlockTemplate::from_value(&v)
    };
    let Some((theme, slug)) = id.split_once("//") else {
        return finish(None);
    };
    if crate::dirs::get_stylesheet(ctx) == theme
        && let Some(file) = _get_block_template_file(ctx, template_type, slug)
    {
        return finish(Some(_build_block_template_result_from_file(ctx, &file, template_type)));
    }
    let mut block_template = get_registered_block_template_by_slug(ctx, slug);
    if let Some(t) = block_template.as_mut() {
        t.content = apply_hooks(ctx, t, &t.content.clone());
    }
    finish(block_template)
}

/// `block_template_part( $part )`: echoes the rendered template part.
pub fn block_template_part(ctx: &Ctx, part: &str) {
    let Some(t) = get_block_template(ctx, &format!("{}//{part}", crate::dirs::get_stylesheet(ctx)), "wp_template_part") else { return };
    if t.content.is_empty() || t.content == "0" {
        return;
    }
    ctx.echo(&rf_blocks::do_blocks(ctx, &t.content));
}

/// `block_header_area()`.
pub fn block_header_area(ctx: &Ctx) {
    block_template_part(ctx, "header");
}

/// `block_footer_area()`.
pub fn block_footer_area(ctx: &Ctx) {
    block_template_part(ctx, "footer");
}

/// `wp_is_theme_directory_ignored( $path )`.
pub fn wp_is_theme_directory_ignored(path: &str) -> bool {
    [".DS_Store", ".svn", ".git", ".hg", ".bzr", "node_modules", "vendor"].iter().any(|d| path.starts_with(d))
}

/// `get_template_hierarchy( $slug, $is_custom, $template_prefix )`.
pub fn get_template_hierarchy(ctx: &Ctx, slug: &str, is_custom: bool, template_prefix: &str) -> Vec<String> {
    let filt = |tag: &str, list: Vec<String>| -> Vec<String> {
        let v = apply_filters(ctx, tag, json!(list), &[]);
        crate::theme::values_of(&v).iter().map(to_php_string).collect()
    };
    if slug == "index" {
        return filt("index_template_hierarchy", vec!["index".into()]);
    }
    if is_custom {
        return filt("page_template_hierarchy", vec!["page".into(), "singular".into(), "index".into()]);
    }
    if slug == "front-page" {
        return filt("frontpage_template_hierarchy", vec!["front-page".into(), "home".into(), "index".into()]);
    }
    let mut h: Vec<String> = vec![slug.to_string()];
    static RE1: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(author|category|archive|tag|page)-.+$").unwrap());
    static RE2: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(taxonomy|single)-(.+)$").unwrap());
    if !template_prefix.is_empty() && template_prefix != "0" {
        let ty = template_prefix.split('-').next().unwrap_or("");
        if template_prefix != slug && template_prefix != ty {
            h.push(template_prefix.to_string());
        }
        if slug != ty {
            h.push(ty.to_string());
        }
    } else if let Some(c) = RE1.captures(slug) {
        h.push(c[1].to_string());
    } else if let Some(c) = RE2.captures(slug) {
        let ty = c[1].to_string();
        let slug_remaining = c[2].to_string();
        let items = if ty == "single" {
            rf_models::post_types::get_post_types(ctx, &json!({}), "and")
        } else {
            rf_models::taxonomies::get_taxonomies(ctx, &json!({}), "and")
        };
        for item in items {
            if !slug_remaining.starts_with(&item) {
                continue;
            }
            if slug_remaining == item {
                h.push(ty.clone());
                break;
            }
            if slug_remaining.len() > item.len() + 1 {
                h.push(format!("{ty}-{item}"));
                h.push(ty.clone());
                break;
            }
        }
    }
    // Handle `archive` template.
    if ["author", "taxonomy", "category", "tag"].iter().any(|p| slug.starts_with(p)) || slug == "date" {
        h.push("archive".into());
    }
    // Handle `single` template.
    if slug == "attachment" {
        h.push("single".into());
    }
    // Handle `singular` template.
    if slug.starts_with("single") || slug.starts_with("page") || slug == "attachment" {
        h.push("singular".into());
    }
    h.push("index".into());
    let template_type = if !template_prefix.is_empty() && template_prefix != "0" {
        template_prefix.split('-').next().unwrap_or("").to_string()
    } else {
        slug.split('-').next().unwrap_or("").to_string()
    };
    const VALID: [&str; 18] = [
        "404", "archive", "attachment", "author", "category", "date", "embed", "frontpage", "home", "index", "page", "paged", "privacypolicy",
        "search", "single", "singular", "tag", "taxonomy",
    ];
    if VALID.contains(&template_type.as_str()) {
        return filt(&format!("{template_type}_template_hierarchy"), h);
    }
    h
}

/// `inject_ignored_hooked_blocks_metadata_attributes( $changes )` (on
/// `rest_pre_insert_wp_template` / `rest_pre_insert_wp_template_part`). `changes` is the
/// prepared post object (`ID`, `post_content`, `post_type`, `post_name`, `meta_input`,
/// `tax_input` ...). Returns the updated changes or an error.
pub fn inject_ignored_hooked_blocks_metadata_attributes(ctx: &Ctx, changes: Value) -> Result<Value, WpError> {
    let Value::Object(mut changes) = changes else { return Ok(changes) };
    let Some(post_content) = changes.get("post_content").filter(|v| !v.is_null()).map(to_php_string) else {
        return Ok(Value::Object(changes));
    };
    let hooked_blocks = rf_blocks::block_hooks::get_hooked_blocks(ctx);
    if hooked_blocks.is_empty() && !has_filter(ctx, "hooked_block_types") {
        return Ok(Value::Object(changes));
    }
    let meta: IndexMap<String, Value> = changes.get("meta_input").and_then(Value::as_object).map(|m| m.clone().into_iter().collect()).unwrap_or_default();
    let mut terms: IndexMap<String, Option<String>> = changes
        .get("tax_input")
        .and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, v)| (k.clone(), if v.is_null() { None } else { Some(to_php_string(v)) })).collect())
        .unwrap_or_default();
    let id = changes.get("ID").map(rf_core::php::value_intval).unwrap_or(0).max(0) as u64;
    let mut post: rf_models::Post;
    if id == 0 {
        // There's no post object for this template in the database for this template yet.
        post = post_from_changes(&rf_models::Post::default(), &changes);
    } else {
        // Find the existing post object.
        post = rf_models::posts::get_post(ctx, id).ok().flatten().unwrap_or_default();
        // If the post is a revision, use the parent post's post_name and post_type.
        if let Ok(Some(pid)) = rf_models::revisions::wp_is_post_revision(ctx, post.id)
            && let Ok(Some(parent)) = rf_models::posts::get_post(ctx, pid)
        {
            post.post_name = parent.post_name;
            post.post_type = parent.post_type;
        }
        // Apply the changes to the existing post object.
        post = post_from_changes(&post, &changes);
        terms.insert("wp_theme".into(), first_term_name(ctx, id, "wp_theme").ok().flatten());
    }
    // Required for the WP_Block_Template. Update the post object with the current time.
    post.post_modified = rf_l10n::current_time(ctx, "mysql", false);
    if post.post_type == "wp_template_part" && !terms.contains_key("wp_template_part_area") {
        terms.insert("wp_template_part_area".into(), first_term_name(ctx, id, "wp_template_part_area").ok().flatten());
    }
    if post.post_author == 0 {
        post.post_author = ctx.current_user_id();
    }
    let template = _build_block_template_object_from_post_object(ctx, &post, &terms, &meta)?;
    let tv = template.to_value();
    if post.post_type == "wp_template_part" {
        let mut attributes = Map::new();
        let existing = if post.id > 0 {
            rf_models::meta::get_post_meta_str(ctx, post.id, "_wp_ignored_hooked_blocks").unwrap_or_default()
        } else {
            String::new()
        };
        if !existing.is_empty() && existing != "0" {
            let decoded: Value = serde_json::from_str(&existing).unwrap_or(Value::Null);
            attributes.insert("metadata".into(), json!({"ignoredHookedBlocks": decoded}));
        }
        let content = rf_blocks::get_comment_delimited_block_content(Some("core/template-part"), &Value::Object(attributes), &post_content);
        let content = rf_blocks::apply_block_hooks_to_content(ctx, &content, Some(&tv), HookedBlocksCallback::SetIgnored);
        changes.insert("post_content".into(), json!(rf_blocks::remove_serialized_parent_block(&content)));
        let wrapper_markup = rf_blocks::extract_serialized_parent_block(&content);
        let wrapper = rf_blocks::parse_blocks(&wrapper_markup);
        let ignored = wrapper.first().and_then(|b| b.attrs.get("metadata")).and_then(|m| m.get("ignoredHookedBlocks")).cloned().unwrap_or(Value::Null);
        if truthy(&ignored) {
            let mi = changes.entry("meta_input").or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(mi) = mi {
                mi.insert("_wp_ignored_hooked_blocks".into(), json!(rf_blocks::php_json::php_json_encode_default(&ignored)));
            }
        }
    } else {
        changes.insert(
            "post_content".into(),
            json!(rf_blocks::apply_block_hooks_to_content(ctx, &post_content, Some(&tv), HookedBlocksCallback::SetIgnored)),
        );
    }
    Ok(Value::Object(changes))
}

fn post_from_changes(base: &rf_models::Post, changes: &Map<String, Value>) -> rf_models::Post {
    let mut p = base.clone();
    let s = |k: &str| changes.get(k).filter(|v| !v.is_null()).map(to_php_string);
    if let Some(v) = changes.get("ID") {
        p.id = rf_core::php::value_intval(v).max(0) as u64;
    }
    if let Some(v) = s("post_name") {
        p.post_name = v;
    }
    if let Some(v) = s("post_type") {
        p.post_type = v;
    }
    if let Some(v) = s("post_content") {
        p.post_content = v;
    }
    if let Some(v) = s("post_title") {
        p.post_title = v;
    }
    if let Some(v) = s("post_excerpt") {
        p.post_excerpt = v;
    }
    if let Some(v) = s("post_status") {
        p.post_status = v;
    }
    if let Some(v) = changes.get("post_author") {
        p.post_author = rf_core::php::value_intval(v).max(0) as u64;
    }
    if let Some(v) = s("post_date") {
        p.post_date = v;
    }
    p
}

/// `wp_filter_wp_template_unique_post_slug( $override_slug, $slug, $post_id, $post_status,
/// $post_type )` (filter `wp_unique_post_slug`): template slugs are unique per theme.
pub fn wp_filter_wp_template_unique_post_slug(ctx: &Ctx, override_slug: &str, slug: &str, post_id: u64, _post_status: &str, post_type: &str) -> String {
    if post_type != "wp_template" && post_type != "wp_template_part" {
        return override_slug.to_string();
    }
    let mut override_slug = if override_slug.is_empty() || override_slug == "0" { slug.to_string() } else { override_slug.to_string() };
    if !ctx.app.has_db() {
        return override_slug;
    }
    // Template slugs must be unique within the same theme.
    let theme = match first_term_name(ctx, post_id, "wp_theme") {
        Ok(Some(t)) => t,
        _ => crate::dirs::get_stylesheet(ctx),
    };
    let db = ctx.db();
    let tt: Vec<String> = {
        let sql = format!(
            "SELECT tt.term_taxonomy_id FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id WHERE tt.taxonomy = 'wp_theme' AND t.name = ?",
            db.terms(),
            db.term_taxonomy()
        );
        db.get_col(&sql, (theme.clone(),)).unwrap_or_default()
    };
    if tt.is_empty() {
        return override_slug;
    }
    let check = |name: &str| -> bool {
        let sql = format!(
            "SELECT p.ID FROM {} AS p WHERE p.ID IN (SELECT object_id FROM {} WHERE term_taxonomy_id IN ({})) AND p.post_name = ? AND p.post_type = ? AND p.ID NOT IN ({post_id}) AND p.post_status IN ('publish', 'future', 'draft', 'pending', 'private') LIMIT 1",
            db.posts(),
            db.term_relationships(),
            tt.join(",")
        );
        db.get_var(&sql, (name.to_string(), post_type.to_string())).ok().flatten().is_some()
    };
    if check(&override_slug) {
        let mut suffix = 2u64;
        loop {
            let max = 200usize.saturating_sub(suffix.to_string().len() + 1);
            let truncated: String = if override_slug.len() > max { override_slug[..max].trim_end_matches('-').to_string() } else { override_slug.clone() };
            let alt = format!("{truncated}-{suffix}");
            suffix += 1;
            if !check(&alt) {
                override_slug = alt;
                break;
            }
        }
    }
    override_slug
}

/// PHP `uniqid()`: seconds and microseconds of the current time in hex.
fn uniqid() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:08x}{:05x}", now.as_secs(), now.subsec_micros())
}

/// `wp_set_unique_slug_on_create_template_part( $post_id )` (on
/// `save_post_wp_template_part`): gives new auto-draft template parts a slug and the active
/// theme's `wp_theme` term.
pub fn wp_set_unique_slug_on_create_template_part(ctx: &Ctx, post_id: u64) -> rf_core::RfResult<()> {
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else { return Ok(()) };
    if post.post_status != "auto-draft" {
        return Ok(());
    }
    if post.post_name.is_empty() {
        let _ = rf_models::posts::insert::wp_update_post(ctx, &json!({"ID": post_id, "post_name": format!("custom_slug_{}", uniqid())}), true)?;
    }
    let has_terms = matches!(rf_models::terms::get_the_terms(ctx, post_id, "wp_theme")?, Ok(Some(t)) if !t.is_empty());
    if !has_terms {
        let _ = rf_models::terms::wp_set_post_terms(ctx, post_id, &json!(crate::dirs::get_stylesheet(ctx)), "wp_theme", false)?;
    }
    Ok(())
}
