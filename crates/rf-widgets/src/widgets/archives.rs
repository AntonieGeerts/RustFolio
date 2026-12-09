//! `WP_Widget_Archives` (class-wp-widget-archives.php).

use crate::util::{__, arg, checked1, esc_attr, esc_html, get, not_empty, parse_args, s, sanitize_text_field, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct Archives;

/// `new WP_Widget_Archives()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_archive", "description": __(ctx, "A monthly archive of your site&#8217;s Posts."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Archives", "archives", &__(ctx, "Archives"), ops, json!({}), Arc::new(Archives))
}

impl WidgetImpl for Archives {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let default_title = __(ctx, "Archives");
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { default_title.clone() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        let count = if not_empty(instance, "count") { "1" } else { "0" };
        let dropdown = not_empty(instance, "dropdown");
        ctx.echo(&arg(args, "before_widget"));
        if truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        if dropdown {
            let dropdown_id = format!("{}-dropdown-{}", w.id_base, w.number_s());
            ctx.echo(&t(
                "\t\t<label class=\"screen-reader-text\" for=\"@@\">@@</label>\n\t\t<select id=\"@@\" name=\"archive-dropdown\">\n\t\t\t",
                &[&esc_attr(ctx, &dropdown_id), &title, &esc_attr(ctx, &dropdown_id)],
            ));
            let dropdown_args = apply_filters(ctx, "widget_archives_dropdown_args", json!({"type": "monthly", "format": "option", "show_post_count": count}), std::slice::from_ref(instance));
            let label = match s(get(&dropdown_args, "type")).as_str() {
                "yearly" => __(ctx, "Select Year"),
                "monthly" => __(ctx, "Select Month"),
                "daily" => __(ctx, "Select Day"),
                "weekly" => __(ctx, "Select Week"),
                _ => __(ctx, "Select Post"),
            };
            ctx.echo(&t("\n\t\t\t<option value=\"\">@@</option>\n\t\t\t", &[&esc_html(ctx, &label)]));
            rf_query::general_template::wp_get_archives(ctx, &dropdown_args);
            ctx.echo("\n\t\t</select>\n\n\t\t\t");
            let script = format!("{}\n\t\t\t", super::dropdown_script("\t\t\tif ( dropdown.value ) {\n\t\t\t\tdocument.location.href = dropdown.value;\n\t\t\t}\n", &dropdown_id));
            super::print_script(ctx, &script, "WP_Widget_Archives::widget");
        } else {
            let html5 = super::nav_open(ctx, &title, &default_title);
            ctx.echo("\n\t\t\t<ul>\n\t\t\t\t");
            let a = apply_filters(ctx, "widget_archives_args", json!({"type": "monthly", "show_post_count": count}), std::slice::from_ref(instance));
            rf_query::general_template::wp_get_archives(ctx, &a);
            ctx.echo("\t\t\t</ul>\n\n\t\t\t");
            if html5 {
                ctx.echo("</nav>");
            }
        }
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = crate::util::to_map(old);
        let new = Value::Object(parse_args(new, &json!({"title": "", "count": 0, "dropdown": ""})));
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(&new, "title")))));
        instance.insert("count".into(), json!(if truthy(get(&new, "count")) { 1 } else { 0 }));
        instance.insert("dropdown".into(), json!(if truthy(get(&new, "dropdown")) { 1 } else { 0 }));
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"title": "", "count": 0, "dropdown": ""})));
        let (did, cid) = (w.get_field_id("dropdown"), w.get_field_id("count"));
        ctx.echo(&super::title_p(ctx, w, &s(get(&i, "title"))));
        ctx.echo(&t(
            "\t\t<p>\n\t\t\t<input class=\"checkbox\" type=\"checkbox\"@@ id=\"@@\" name=\"@@\" />\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<br />\n\t\t\t<input class=\"checkbox\" type=\"checkbox\"@@ id=\"@@\" name=\"@@\" />\n\t\t\t<label for=\"@@\">@@</label>\n\t\t</p>\n\t\t",
            &[
                &checked1(get(&i, "dropdown")),
                &did,
                &w.get_field_name("dropdown"),
                &did,
                &__(ctx, "Display as dropdown"),
                &checked1(get(&i, "count")),
                &cid,
                &w.get_field_name("count"),
                &cid,
                &__(ctx, "Show post counts"),
            ],
        ));
        Value::Null
    }
}
