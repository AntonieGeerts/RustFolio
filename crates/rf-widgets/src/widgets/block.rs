//! `WP_Widget_Block` (class-wp-widget-block.php).

use crate::util::{__, arg, esc_textarea, get, parse_args, s, t};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct BlockWidget;

/// `new WP_Widget_Block()` (adds the `is_wide_widget_in_customizer` filter).
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_block", "description": __(ctx, "A widget containing a block."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    rf_core::hooks::add_filter(ctx, "is_wide_widget_in_customizer", "WP_Widget_Block::set_is_wide_widget_in_customizer", 10, |_ctx, is_wide, a| {
        if s(a.first().unwrap_or(&Value::Null)).starts_with("block-") { Value::Bool(false) } else { is_wide }
    });
    WpWidget::new("WP_Widget_Block", "block", &__(ctx, "Block"), ops, json!({"width": 400, "height": 350}), Arc::new(BlockWidget))
}

/// `WP_Widget_Block::get_dynamic_classname( $content )`.
pub fn get_dynamic_classname(ctx: &Ctx, content: &str) -> String {
    let blocks = rf_blocks::parse_blocks(content);
    let block_name = blocks.first().and_then(|b| b.block_name.clone());
    let classname = match block_name.as_deref() {
        Some("core/paragraph") => "widget_block widget_text",
        Some("core/calendar") => "widget_block widget_calendar",
        Some("core/search") => "widget_block widget_search",
        Some("core/html") => "widget_block widget_custom_html",
        Some("core/archives") => "widget_block widget_archive",
        Some("core/latest-posts") => "widget_block widget_recent_entries",
        Some("core/latest-comments") => "widget_block widget_recent_comments",
        Some("core/tag-cloud") => "widget_block widget_tag_cloud",
        Some("core/categories") => "widget_block widget_categories",
        Some("core/audio") => "widget_block widget_media_audio",
        Some("core/video") => "widget_block widget_media_video",
        Some("core/image") => "widget_block widget_media_image",
        Some("core/gallery") => "widget_block widget_media_gallery",
        Some("core/rss") => "widget_block widget_rss",
        _ => "widget_block",
    };
    let name = block_name.map(Value::String).unwrap_or(Value::Null);
    s(&apply_filters(ctx, "widget_block_dynamic_classname", json!(classname), &[name]))
}

impl WidgetImpl for BlockWidget {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let instance = Value::Object(parse_args(instance, &json!({"content": ""})));
        let content = s(get(&instance, "content"));
        ctx.echo(&arg(args, "before_widget").replace("widget_block", &get_dynamic_classname(ctx, &content)));
        ctx.echo(&s(&apply_filters(ctx, "widget_block_content", json!(content), &[instance.clone(), w.to_value()])));
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = parse_args(old, &json!({"content": ""}));
        // array_merge( $this->default_instance, $old_instance ): keys of the default first.
        let mut merged = Map::new();
        merged.insert("content".into(), instance.remove("content").unwrap_or(json!("")));
        merged.extend(instance);
        let content = get(new, "content").clone();
        let content = if crate::util::current_user_can(ctx, "unfiltered_html") { content } else { json!(rf_formatting::kses::wp_kses_post(ctx, &s(&content))) };
        merged.insert("content".into(), content);
        Value::Object(merged)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"content": ""})));
        let id = w.get_field_id("content");
        ctx.echo(&t(
            "\t\t<p>\n\t\t\t<label for=\"@@\">\n\t\t\t\t@@\t\t\t</label>\n\t\t\t<textarea id=\"@@\" name=\"@@\" rows=\"6\" cols=\"50\" class=\"widefat code\">@@</textarea>\n\t\t</p>\n\t\t",
            &[&id, &__(ctx, "Block HTML:"), &id, &w.get_field_name("content"), &esc_textarea(ctx, &s(get(&i, "content")))],
        ));
        Value::Null
    }
}
