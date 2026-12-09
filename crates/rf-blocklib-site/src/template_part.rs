//! `core/template-part` (wp-includes/blocks/template-part.php): rendering (customized
//! `wp_template_part` post → theme file fallback, recursion guard, area lookup) and the
//! area / instance block variations.

use crate::util::*;
use rf_blocks::Block;
use rf_core::hooks::do_action;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value, json};
use std::collections::HashSet;

/// `static $seen_ids` of `render_block_core_template_part()` (per request).
#[derive(Default)]
struct SeenIds(HashSet<String>);

/// `WP_TEMPLATE_PART_AREA_UNCATEGORIZED`.
const UNCATEGORIZED: &str = "uncategorized";

/// `render_block_core_template_part( $attributes )`.
pub fn render_block_core_template_part(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let attributes = as_map(attributes);
    let attrs_v = Value::Object(attributes.clone());
    let mut template_part_id: Option<String> = None;
    let mut content: Option<String> = None;
    let mut area = UNCATEGORIZED.to_string();
    let stylesheet = rf_theme::get_stylesheet(ctx);
    let theme = attributes.get("theme").filter(|v| !v.is_null()).map(to_php_string).unwrap_or_else(|| stylesheet.clone());

    if isset(&attributes, "slug") && stylesheet == theme {
        let slug = s(&attributes, "slug");
        let id = format!("{theme}//{slug}");
        template_part_id = Some(id.clone());
        if let Some(post) = crate::navigation::query_template_part_post(ctx, &slug, &theme) {
            if let Ok(block_template) = rf_theme::block_templates::_build_block_template_result_from_post(ctx, &post) {
                content = Some(block_template.content.clone());
                if let Some(a) = block_template.area {
                    area = a;
                }
            } else {
                // A `WP_Error` has no `content` property: `$content` becomes null.
                content = None;
            }
            do_action(
                ctx,
                "render_block_core_template_part_post",
                &[json!(id), attrs_v.clone(), post.to_value(), content.clone().map(Value::String).unwrap_or(Value::Null)],
            );
        } else {
            let mut template_part_file_path = String::new();
            if rf_query::template::validate_file_ok(&slug) {
                if let Some(block_template) = rf_theme::block_templates::get_block_file_template(ctx, &id, "wp_template_part") {
                    content = Some(block_template.content.clone());
                    if let Some(a) = block_template.area {
                        area = a;
                    }
                }
                if let Some(file) = rf_theme::block_templates::_get_block_template_file(ctx, "wp_template_part", &slug) {
                    template_part_file_path = file.path;
                }
            }
            match &content {
                Some(c) if !c.is_empty() => do_action(
                    ctx,
                    "render_block_core_template_part_file",
                    &[json!(id), attrs_v.clone(), json!(template_part_file_path), json!(c)],
                ),
                _ => do_action(ctx, "render_block_core_template_part_none", &[json!(id), attrs_v.clone(), json!(template_part_file_path)]),
            }
        }
    }

    let is_debug = is_debug_display(ctx);
    let Some(content) = content else {
        if is_debug && isset(&attributes, "slug") {
            return rf_core::util::sprintf(&t(ctx, "Template part has been deleted or is unavailable: %s"), &[&s(&attributes, "slug")]);
        }
        return String::new();
    };

    // `$seen_ids[ null ]` is `$seen_ids['']`.
    let seen_key = template_part_id.clone().unwrap_or_default();
    let seen = ctx.st::<SeenIds>();
    if seen.borrow().0.contains(&seen_key) {
        return if is_debug { t(ctx, "[block rendering halted]") } else { String::new() };
    }

    let defined_areas = rf_theme::block_templates::get_allowed_block_template_part_areas(ctx);
    let area_definition = defined_areas.iter().find(|d| d.get("area").and_then(Value::as_str) == Some(area.as_str())).cloned();
    if area_definition.is_none() {
        area = UNCATEGORIZED.to_string();
    }

    let content = {
        let (s1, s2) = (seen.clone(), seen.clone());
        let (k1, k2) = (seen_key.clone(), seen_key.clone());
        crate::content_filters::_wp_apply_block_content_filters(
            ctx,
            &content,
            &format!("template_part_{area}"),
            move || {
                s1.borrow_mut().0.insert(k1);
            },
            move || {
                s2.borrow_mut().0.remove(&k2);
            },
        )
    };

    let tag_name = s(&attributes, "tagName");
    let html_tag = if empty(&attributes, "tagName") || rf_formatting::escape::tag_escape(ctx, &tag_name) != tag_name {
        area_definition
            .as_ref()
            .and_then(|d| d.get("area_tag"))
            .filter(|v| !v.is_null())
            .map(to_php_string)
            .unwrap_or_else(|| "div".into())
    } else {
        esc_attr(ctx, &tag_name)
    };
    let wrapper_attributes = wrapper(ctx, &[]);
    format!("<{html_tag} {wrapper_attributes}>{}</{html_tag}>", content.replace("]]>", "]]&gt;"))
}

/// `build_template_part_block_area_variations( $instance_variations )`.
pub fn build_template_part_block_area_variations(ctx: &Ctx, instance_variations: &[Value]) -> Vec<Value> {
    let mut variations = Vec::new();
    for area in rf_theme::block_templates::get_allowed_block_template_part_areas(ctx) {
        let a = area.get("area").map(to_php_string).unwrap_or_default();
        if a == UNCATEGORIZED || a == "navigation-overlay" {
            continue;
        }
        let has_instance_for_area = instance_variations.iter().any(|v| v.get("attributes").and_then(|x| x.get("area")) == area.get("area"));
        let scope = if has_instance_for_area { json!([]) } else { json!(["inserter"]) };
        variations.push(json!({
            "name": format!("area_{a}"),
            "title": area.get("label").cloned().unwrap_or(Value::Null),
            "description": area.get("description").cloned().unwrap_or(Value::Null),
            "attributes": { "area": area.get("area").cloned().unwrap_or(Value::Null) },
            "scope": scope,
            "icon": area.get("icon").cloned().unwrap_or(Value::Null),
        }));
    }
    variations
}

/// `build_template_part_block_instance_variations()`.
pub fn build_template_part_block_instance_variations(ctx: &Ctx) -> Vec<Value> {
    if rf_l10n::state::wp_installing(ctx) {
        return Vec::new();
    }
    if !rf_theme::current_theme_supports(ctx, "block-templates", &[]) && !rf_theme::current_theme_supports(ctx, "block-template-parts", &[]) {
        return Vec::new();
    }
    let query = rf_theme::block_templates::TemplateQuery { post_type: Some("wp_template_part".into()), ..Default::default() };
    let template_parts = rf_theme::block_templates::get_block_templates(ctx, &query, "wp_template_part");
    let defined_areas = rf_theme::block_templates::get_allowed_block_template_part_areas(ctx);
    let icon_by_area = |area: &Option<String>| -> Value {
        let key = area.clone().unwrap_or_default();
        // array_combine(): later duplicates win.
        defined_areas
            .iter()
            .rev()
            .find(|d| d.get("area").map(to_php_string).as_deref() == Some(key.as_str()))
            .and_then(|d| d.get("icon").cloned())
            .unwrap_or(Value::Null)
    };
    let mut variations = Vec::new();
    for tp in template_parts {
        let scope = if tp.area.as_deref() == Some("navigation-overlay") { json!([]) } else { json!(["inserter"]) };
        let slug = tp.slug.clone().unwrap_or_default();
        let attrs = json!({ "slug": tp.slug, "theme": tp.theme, "area": tp.area });
        // `$template_part->description || '&nbsp;'` is a boolean expression in PHP: always true.
        variations.push(json!({
            "name": format!("instance_{}", rf_formatting::sanitize::sanitize_title(ctx, &slug, "", "save")),
            "title": tp.title,
            "description": true,
            "attributes": attrs.clone(),
            "scope": scope,
            "icon": icon_by_area(&tp.area),
            "example": { "attributes": attrs },
        }));
    }
    variations
}

/// `build_template_part_block_variations()` — the `variation_callback`.
pub fn build_template_part_block_variations(ctx: &Ctx) -> Vec<Value> {
    let instance_variations = build_template_part_block_instance_variations(ctx);
    let mut out = build_template_part_block_area_variations(ctx, &instance_variations);
    out.extend(instance_variations);
    out
}
