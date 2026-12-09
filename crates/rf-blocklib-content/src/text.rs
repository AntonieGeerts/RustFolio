//! Text and design blocks: blocks/paragraph.php, heading.php, list.php, details.php,
//! button.php, shortcode.php, footnotes.php and icon.php (with the icons API of
//! icons.php / class-wp-icons-registry.php that `core/icon` needs).

use crate::util::{__, esc_attr, get, get_str, isset, not_empty, wrapper};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_blocks::Block;
use rf_blocks::php_json::php_empty;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use rf_html::TagProcessor;
use rf_html::types::TagQuery;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// `block_core_paragraph_add_class( $block_content )` (`render_block_core/paragraph`).
pub fn block_core_paragraph_add_class(block_content: &str) -> String {
    if block_content.is_empty() || block_content == "0" {
        return block_content.to_string();
    }
    let mut p = TagProcessor::new(block_content);
    if p.next_tag("p") {
        p.add_class("wp-block-paragraph");
    }
    p.get_updated_html()
}

fn add_class_to_first_of(content: &str, tags: &[&str], class: &str) -> String {
    if content.is_empty() || content == "0" {
        return content.to_string();
    }
    let mut p = TagProcessor::new(content);
    while p.next_tag(()) {
        if p.get_tag().is_some_and(|t| tags.contains(&t.as_str())) {
            p.add_class(class);
            break;
        }
    }
    p.get_updated_html()
}

/// `block_core_heading_render( $attributes, $content )`.
pub fn block_core_heading_render(
    _ctx: &Ctx,
    _attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    add_class_to_first_of(
        content,
        &["H1", "H2", "H3", "H4", "H5", "H6"],
        "wp-block-heading",
    )
}

/// `block_core_list_render( $attributes, $content )`.
pub fn block_core_list_render(
    _ctx: &Ctx,
    _attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    add_class_to_first_of(content, &["OL", "UL"], "wp-block-list")
}

/// `block_core_details_set_img_fetchpriority_low( $block_content, $block )`.
pub fn block_core_details_set_img_fetchpriority_low(block_content: &str, block: &Value) -> String {
    if block
        .get("attrs")
        .and_then(|a| a.get("showContent"))
        .is_some_and(|v| !v.is_null() && truthy(v))
    {
        return block_content.to_string();
    }
    set_img_fetchpriority_low(block_content)
}

/// Sets `fetchpriority="low"` on every IMG.
pub fn set_img_fetchpriority_low(content: &str) -> String {
    let mut p = TagProcessor::new(content);
    while p.next_tag("IMG") {
        p.set_attribute("fetchpriority", "low");
    }
    p.get_updated_html()
}

/// `render_block_core_shortcode( $attributes, $content )`.
pub fn render_block_core_shortcode(
    _ctx: &Ctx,
    _attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    rf_formatting::wpautop(content, true)
}

// ---------------------------------------------------------------------------------------
// core/button

/// `render_block_core_button( $attributes, $content )`.
pub fn render_block_core_button(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    let mut p = TagProcessor::new(content);
    let mut tag: Option<String> = None;
    while p.next_tag(()) {
        let t = p.get_tag();
        if matches!(t.as_deref(), Some("A") | Some("BUTTON")) {
            tag = t;
            break;
        }
        tag = t;
    }
    // PHP leaves `$tag` at the last visited tag when no A/BUTTON exists; it is null only
    // when there are no tags at all.
    let Some(tag) = tag else {
        return content.to_string();
    };
    let mut is_empty = true;
    while p.next_token() && p.get_token_name().as_deref() != Some(tag.as_str()) && is_empty {
        if p.get_token_type().as_deref() != Some("#comment") {
            is_empty = false;
        }
    }
    if is_empty {
        return String::new();
    }

    let Some(width) = get(attributes, &["style", "dimensions", "width"])
        .filter(|v| truthy(v))
        .map(to_php_string)
    else {
        return content.to_string();
    };
    let mut resolved_width = width.clone();
    let prefix = "var:preset|dimension|";
    let is_preset = width.starts_with(prefix);
    let slug = if is_preset {
        width[prefix.len()..].to_string()
    } else {
        String::new()
    };
    if is_preset {
        let gctx = rf_themejson::global_styles::GlobalContext {
            block_name: Some("core/button".into()),
            ..Default::default()
        };
        let presets = rf_themejson::global_styles::wp_get_global_settings(
            ctx,
            &["dimensions", "dimensionSizes"],
            &gctx,
        );
        if presets.is_object() || presets.is_array() {
            'outer: for origin in ["custom", "theme", "default"] {
                let Some(list) = presets
                    .get(origin)
                    .filter(|l| !php_empty(l) && (l.is_array() || l.is_object()))
                else {
                    continue;
                };
                for preset in rf_blocks::php_json::php_values(list) {
                    if preset
                        .get("slug")
                        .is_some_and(|s| !s.is_null() && to_php_string(s) == slug)
                    {
                        resolved_width = preset
                            .get("size")
                            .filter(|s| !s.is_null())
                            .map(to_php_string)
                            .unwrap_or_else(|| width.clone());
                        break 'outer;
                    }
                }
            }
        }
    }
    let is_percentage = resolved_width.ends_with('%');
    let mut p = TagProcessor::new(content);
    let mut q = TagQuery::new();
    q.class_name = Some("wp-block-button".into());
    if p.next_tag(q) {
        p.add_class("has-custom-width");
        let existing = p.get_attribute_str("style").unwrap_or_default();
        let suffix = if existing.is_empty() || existing == "0" {
            String::new()
        } else {
            format!(" {existing}")
        };
        if is_percentage {
            let numeric_width =
                rf_core::php::float_to_string(rf_core::php::floatval(&resolved_width));
            p.add_class("wp-block-button__width");
            let legacy = match resolved_width.as_str() {
                "25%" => Some("wp-block-button__width-25"),
                "50%" => Some("wp-block-button__width-50"),
                "75%" => Some("wp-block-button__width-75"),
                "100%" => Some("wp-block-button__width-100"),
                _ => None,
            };
            if let Some(l) = legacy {
                p.add_class(l);
            }
            p.set_attribute_ctx(
                ctx,
                "style",
                format!("--wp--block-button--width: {numeric_width};{suffix}"),
            );
        } else {
            let css_value = if is_preset {
                format!(
                    "var(--wp--preset--dimension--{})",
                    rf_themejson::util::wp_to_kebab_case(&slug)
                )
            } else {
                width.clone()
            };
            p.set_attribute_ctx(ctx, "style", format!("width: {css_value};{suffix}"));
        }
        return p.get_updated_html();
    }
    content.to_string()
}

// ---------------------------------------------------------------------------------------
// core/footnotes

/// `render_block_core_footnotes( $attributes, $content, $block )`.
pub fn render_block_core_footnotes(
    ctx: &Ctx,
    _attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    let Some(post_id) = block
        .context
        .get("postId")
        .filter(|v| !php_empty(v))
        .map(|v| value_intval(v).max(0) as u64)
    else {
        return String::new();
    };
    if crate::comment_template::post_password_required(ctx, post_id) {
        return String::new();
    }
    let footnotes =
        rf_models::meta::get_post_meta(ctx, post_id, "footnotes", true).unwrap_or(Value::Null);
    if !truthy(&footnotes) {
        return String::new();
    }
    let Some(decoded) = rf_blocks::php_json::php_json_decode_assoc(&to_php_string(&footnotes))
    else {
        return String::new();
    };
    let list = match &decoded {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        _ => return String::new(),
    };
    if list.is_empty() {
        return String::new();
    }
    let wrapper_attributes = wrapper(ctx, &[]);
    let mut block_content = String::new();
    for (i, footnote) in list.iter().enumerate() {
        let aria_label = crate::util::sprintf(
            &__(ctx, "Jump to footnote reference %1$d"),
            &[&(i + 1).to_string()],
        );
        let id = esc_attr(ctx, &get_str(footnote, &["id"]));
        block_content.push_str(&format!(
            "<li id=\"{id}\">{} <a href=\"#{id}-link\" aria-label=\"{}\">↩︎</a></li>",
            rf_formatting::kses::wp_kses_post(ctx, &get_str(footnote, &["content"])),
            esc_attr(ctx, &aria_label)
        ));
    }
    format!("<ol {wrapper_attributes}>{block_content}</ol>")
}

/// `register_block_core_footnotes_post_meta()` (`init`@20): the `footnotes` post meta for
/// every REST post type supporting the editor, custom fields and revisions. Call it once all
/// post types are registered (the integrator's `finalize` step).
pub fn register_block_core_footnotes_post_meta(b: &mut AppBuilder) {
    let types: Vec<String> = b.with_ctx(|ctx| {
        rf_models::post_types::get_post_types(ctx, &json!({"show_in_rest": true}), "and")
            .into_iter()
            .filter(|pt| {
                ["editor", "custom-fields", "revisions"]
                    .iter()
                    .all(|f| rf_models::post_types::post_type_supports(ctx, pt, f))
            })
            .collect()
    });
    for pt in types {
        rf_models::meta::register_post_meta(
            b,
            &pt,
            "footnotes",
            rf_models::meta::RegisterMetaArgs {
                r#type: "string".into(),
                single: true,
                show_in_rest: Value::Bool(true),
                revisions_enabled: true,
                ..Default::default()
            },
        );
    }
}

/// `wp_add_footnotes_to_revision( $fields )` (`_wp_post_revision_fields`).
pub fn wp_add_footnotes_to_revision(ctx: &Ctx, mut fields: Value) -> Value {
    rf_blocks::php_json::ensure_object(&mut fields)
        .insert("footnotes".into(), json!(__(ctx, "Footnotes")));
    fields
}

/// `wp_get_footnotes_from_revision( $revision_field, $field, $revision )`
/// (`_wp_post_revision_field_footnotes`).
pub fn wp_get_footnotes_from_revision(ctx: &Ctx, field: &str, revision: &Value) -> Value {
    let id = revision.get("ID").map(value_intval).unwrap_or(0).max(0) as u64;
    rf_models::meta::get_metadata(ctx, "post", id, field, true).unwrap_or(Value::Null)
}

// ---------------------------------------------------------------------------------------
// Icons API (icons.php, class-wp-icons-registry.php)

/// One registered icon (`label` and either `content` or `file_path`).
#[derive(Debug, Clone)]
pub struct Icon {
    pub name: String,
    pub collection: String,
    pub label: String,
    pub content: Option<String>,
    pub file_path: Option<String>,
}

/// `WP_Icons_Registry` (boot registry; core icons registered by [`register_default_icons`]).
#[derive(Default)]
pub struct IconsRegistry {
    pub icons: indexmap::IndexMap<String, Icon>,
    /// Lazily loaded and sanitized file contents.
    content_cache: Mutex<HashMap<String, Option<String>>>,
}

impl IconsRegistry {
    /// `WP_Icons_Registry::register()` (validation of the name and properties as in PHP;
    /// invalid registrations are ignored and logged).
    pub fn register(
        &mut self,
        icon_name: &str,
        label: &str,
        content: Option<String>,
        file_path: Option<String>,
    ) -> bool {
        let Some((collection, unqualified)) = icon_name.split_once('/') else {
            tracing::debug!("_doing_it_wrong: Icon name must be namespaced: {icon_name}");
            return false;
        };
        static NAME: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"^[a-z0-9](?:[a-z0-9_-]*[a-z0-9])?$").unwrap());
        if !NAME.is_match(unqualified)
            || content.is_some() == file_path.is_some()
            || self.icons.contains_key(icon_name)
        {
            tracing::debug!("_doing_it_wrong: invalid icon registration {icon_name}");
            return false;
        }
        self.icons.insert(
            icon_name.to_string(),
            Icon {
                name: icon_name.to_string(),
                collection: collection.to_string(),
                label: label.to_string(),
                content,
                file_path,
            },
        );
        true
    }
}

/// Installs the core icon collection (`_wp_register_default_icons()`): every icon of
/// `wp-includes/assets/icon-library-manifest.php` as `core/<name>`.
pub fn register_default_icons(b: &mut AppBuilder) {
    let includes = b.cfg.includes_dir();
    let manifest = includes.join("assets/icon-library-manifest.php");
    let Ok(src) = std::fs::read_to_string(&manifest) else {
        tracing::warn!("Core icon collection manifest is missing or unreadable.");
        return;
    };
    static ENTRY: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"'([a-z0-9_-]+)'\s*=>\s*array\(\s*'label'\s*=>\s*_x\(\s*'((?:[^'\\]|\\.)*)'\s*,\s*'icon label'\s*\)\s*,\s*'filePath'\s*=>\s*'([^']+)'"#).unwrap()
    });
    let dir = includes.join("images/icon-library");
    let reg = b.registry::<IconsRegistry>();
    for c in ENTRY.captures_iter(&src) {
        let path = dir.join(&c[3]).to_string_lossy().into_owned();
        reg.register(
            &format!("core/{}", &c[1]),
            &c[2].replace("\\'", "'"),
            None,
            Some(path),
        );
    }
}

fn sanitize_icon_content(ctx: &Ctx, content: &str) -> String {
    let allowed = json!({
        "svg": {"class": true, "xmlns": true, "width": true, "height": true, "viewbox": true, "aria-hidden": true, "role": true, "focusable": true},
        "path": {"fill": true, "fill-rule": true, "d": true, "transform": true},
        "polygon": {"fill": true, "fill-rule": true, "points": true, "transform": true, "focusable": true},
    });
    rf_formatting::kses::wp_kses(
        ctx,
        content,
        rf_formatting::kses::AllowedHtml::Html(&allowed),
        &[],
    )
}

/// `(ctx, name) -> content` of a registered icon (see `ContentBlockSlots::get_icon_content`).
pub type GetIconContentFn = Arc<dyn Fn(&Ctx, &str) -> Option<String> + Send + Sync>;

/// `WP_Icons_Registry::get_registered_icon( $name )['content']`.
pub fn get_icon_content(ctx: &Ctx, name: &str) -> Option<String> {
    if let Some(f) = ctx
        .reg::<crate::ContentBlockSlots>()
        .and_then(|s| s.get_icon_content.clone())
    {
        return f(ctx, name);
    }
    let reg = ctx.reg::<IconsRegistry>()?;
    let icon = reg.icons.get(name)?;
    if let Some(c) = &icon.content {
        return Some(sanitize_icon_content(ctx, c));
    }
    let mut cache = reg.content_cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = cache.get(name) {
        return c.clone();
    }
    let path = icon.file_path.clone().unwrap_or_default();
    let content = std::fs::canonicalize(&path)
        .ok()
        .filter(|p| p.to_string_lossy().ends_with(".svg") && p.is_file())
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|raw| sanitize_icon_content(ctx, &raw))
        .filter(|c| !c.is_empty());
    if content.is_none() {
        tracing::warn!("Icon file is missing or unreadable: {path}");
    }
    cache.insert(name.to_string(), content.clone());
    content
}

/// `wp_get_icon( $name, $args )` (`size`: `None` = no width/height, like PHP's `null`).
pub fn wp_get_icon(ctx: &Ctx, name: &str, size: Option<i64>, class: &str, label: &str) -> String {
    if let Some(f) = ctx
        .reg::<crate::ContentBlockSlots>()
        .and_then(|s| s.wp_get_icon.clone())
    {
        return f(
            ctx,
            name,
            &json!({"size": size, "class": class, "label": label}),
        );
    }
    let Some(svg) = get_icon_content(ctx, name).filter(|s| !s.is_empty() && s != "0") else {
        return String::new();
    };
    let mut p = TagProcessor::new(svg);
    if !p.next_tag("svg") {
        return String::new();
    }
    if let Some(size) = size {
        let size = size.unsigned_abs().to_string();
        p.set_attribute("width", size.as_str());
        p.set_attribute("height", size.as_str());
    }
    if !class.is_empty() && class != "0" {
        for c in class.split_whitespace() {
            p.add_class(c);
        }
    }
    if !label.is_empty() && label != "0" {
        p.set_attribute("role", "img");
        p.set_attribute("aria-label", label);
        p.remove_attribute("aria-hidden");
        p.remove_attribute("focusable");
    } else {
        p.set_attribute("aria-hidden", "true");
        p.set_attribute("focusable", "false");
        p.remove_attribute("role");
        p.remove_attribute("aria-label");
    }
    p.get_updated_html()
}

/// `render_block_core_icon( $attributes )`.
pub fn render_block_core_icon(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    _block: &Block,
) -> String {
    if !not_empty(attributes, &["icon"]) {
        return String::new();
    }
    let has = |k: &str| attributes.as_object().is_some_and(|m| m.contains_key(k));
    let preset_or = |key: &str, custom: Option<&Value>| -> Value {
        let preset = if has(key) {
            Some(format!(
                "var:preset|color|{}",
                to_php_string(&attributes[key])
            ))
        } else {
            None
        };
        match preset.filter(|p| !p.is_empty() && p != "0") {
            Some(p) => json!(p),
            None => custom.cloned().unwrap_or(Value::Null),
        }
    };
    let mut color = Map::new();
    color.insert(
        "text".into(),
        preset_or("textColor", get(attributes, &["style", "color", "text"])),
    );
    color.insert(
        "background".into(),
        preset_or(
            "backgroundColor",
            get(attributes, &["style", "color", "background"]),
        ),
    );
    let border = crate::media::border_styles_from_attributes(attributes);
    let mut spacing = Map::new();
    if isset(attributes, &["style", "spacing", "padding"]) {
        spacing.insert(
            "padding".into(),
            attributes["style"]["spacing"]["padding"].clone(),
        );
    }
    let mut dimensions = Map::new();
    if isset(attributes, &["style", "dimensions", "width"]) {
        dimensions.insert(
            "width".into(),
            attributes["style"]["dimensions"]["width"].clone(),
        );
    }
    let styles = rf_themejson::style_engine::wp_style_engine_get_styles(
        ctx,
        &json!({"color": color, "border": border, "spacing": spacing, "dimensions": dimensions}),
        &rf_themejson::style_engine::StyleEngineOptions::default(),
    );
    let classnames = styles.classnames.clone().unwrap_or_default();
    let css = styles.css.clone().unwrap_or_default();
    let svg = wp_get_icon(
        ctx,
        &get_str(attributes, &["icon"]),
        None,
        &classnames,
        &get_str(attributes, &["ariaLabel"]),
    );
    if svg.is_empty() {
        return String::new();
    }
    let mut svg = svg;
    let mut p = TagProcessor::new(svg.clone());
    if p.next_tag("svg") {
        if !css.is_empty() && css != "0" {
            p.set_attribute("style", css.as_str());
        }
        if attributes.get("flipHorizontal").is_some_and(truthy) {
            p.add_class("is-flip-horizontal");
        }
        if attributes.get("flipVertical").is_some_and(truthy) {
            p.add_class("is-flip-vertical");
        }
        let rotation = attributes
            .get("rotation")
            .filter(|v| !v.is_null())
            .map(value_intval)
            .unwrap_or(0);
        if rotation != 0 {
            let current = p.get_attribute_str("style").unwrap_or_default();
            let rotation_css = format!("rotate: {rotation}deg;");
            if !current.is_empty() && current != "0" {
                p.set_attribute("style", format!("{current} {rotation_css}"));
            } else {
                p.set_attribute("style", rotation_css);
            }
        }
        svg = p.get_updated_html();
    }
    let wrapper_attributes = wrapper(ctx, &[]);
    format!("<div {wrapper_attributes}>{svg}</div>")
}

/// A `wp_get_icon` replacement installed by the integrator (see [`crate::ContentBlockSlots`]).
pub type GetIconFn = Arc<dyn Fn(&Ctx, &str, &Value) -> String + Send + Sync>;
