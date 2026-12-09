//! `WP_Widget_Tag_Cloud` (class-wp-widget-tag-cloud.php).

use crate::util::{__, arg, checked, esc_attr, esc_html, get, isset, not_empty, s, sanitize_text_field, selected, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct TagCloud;

/// `new WP_Widget_Tag_Cloud()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"description": __(ctx, "A cloud of your most used tags."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Tag_Cloud", "tag_cloud", &__(ctx, "Tag Cloud"), ops, json!({}), Arc::new(TagCloud))
}

/// `WP_Widget_Tag_Cloud::_get_current_taxonomy( $instance )`.
pub fn get_current_taxonomy(ctx: &Ctx, instance: &Value) -> String {
    if not_empty(instance, "taxonomy") && rf_models::taxonomies::taxonomy_exists(ctx, &s(get(instance, "taxonomy"))) {
        return s(get(instance, "taxonomy"));
    }
    "post_tag".into()
}

impl WidgetImpl for TagCloud {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let current_taxonomy = get_current_taxonomy(ctx, instance);
        let title = if not_empty(instance, "title") {
            s(get(instance, "title"))
        } else if current_taxonomy == "post_tag" {
            __(ctx, "Tags")
        } else {
            rf_models::taxonomies::get_taxonomy(ctx, &current_taxonomy).and_then(|t| t.labels.get("name").cloned()).unwrap_or_default()
        };
        let default_title = title.clone();
        let show_count = not_empty(instance, "count");
        let a = apply_filters(ctx, "widget_tag_cloud_args", json!({"taxonomy": current_taxonomy, "echo": false, "show_count": show_count}), std::slice::from_ref(instance));
        let tag_cloud = match rf_query::category_template::wp_tag_cloud(ctx, &a) {
            Some(v) if truthy(&v) && !matches!(&v, Value::Array(a) if a.is_empty()) => v,
            _ => return,
        };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        ctx.echo(&arg(args, "before_widget"));
        if truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let html5 = super::nav_open(ctx, &title, &default_title);
        ctx.echo("<div class=\"tagcloud\">");
        ctx.echo(&s(&tag_cloud));
        ctx.echo("</div>\n");
        if html5 {
            ctx.echo("</nav>");
        }
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, _old: &Value) -> Value {
        let mut instance = Map::new();
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        instance.insert("count".into(), json!(if not_empty(new, "count") { 1 } else { 0 }));
        instance.insert("taxonomy".into(), json!(rf_formatting::phpfn::stripslashes(&s(get(new, "taxonomy")))));
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { String::new() };
        let count = isset(instance, "count") && truthy(get(instance, "count"));
        let tid = w.get_field_id("title");
        let mut out = t(
            "\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input type=\"text\" class=\"widefat\" id=\"@@\" name=\"@@\" value=\"@@\" />\n\t\t</p>\n\t\t",
            &[&tid, &__(ctx, "Title:"), &tid, &w.get_field_name("title"), &esc_attr(ctx, &title)],
        );
        let taxonomies = rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({"show_tagcloud": true}), "and");
        let current_taxonomy = get_current_taxonomy(ctx, instance);
        let (xid, xname) = (w.get_field_id("taxonomy"), w.get_field_name("taxonomy"));
        match taxonomies.len() {
            0 => out.push_str(&t(
                "\t\t\t\t<input type=\"hidden\" id=\"@@\" name=\"@@\" value=\"\" />\n\t\t\t\t<p>\n\t\t\t\t\t@@\t\t\t\t</p>\n\t\t\t\t",
                &[&xid, &xname, &__(ctx, "The tag cloud will not be displayed since there are no taxonomies that support the tag cloud widget.")],
            )),
            1 => out.push_str(&t("\t\t\t\t<input type=\"hidden\" id=\"@@\" name=\"@@\" value=\"@@\" />\n\t\t\t\t", &[&xid, &xname, &esc_attr(ctx, &taxonomies[0].name)])),
            _ => {
                out.push_str(&t(
                    "\t\t\t\t<p>\n\t\t\t\t\t<label for=\"@@\">@@</label>\n\t\t\t\t\t<select class=\"widefat\" id=\"@@\" name=\"@@\">\n\t\t\t\t\t",
                    &[&xid, &__(ctx, "Taxonomy:"), &xid, &xname],
                ));
                for tax in &taxonomies {
                    out.push_str(&t(
                        "\t\t\t\t\t\t<option value=\"@@\" @@>\n\t\t\t\t\t\t\t@@\t\t\t\t\t\t</option>\n\t\t\t\t\t",
                        &[&esc_attr(ctx, &tax.name), &selected(&json!(tax.name), &json!(current_taxonomy)), &esc_html(ctx, tax.labels.get("name").map(String::as_str).unwrap_or(""))],
                    ));
                }
                out.push_str("\t\t\t\t\t</select>\n\t\t\t\t</p>\n\t\t\t\t");
            }
        }
        if !taxonomies.is_empty() {
            let cid = w.get_field_id("count");
            out.push_str(&t(
                "\t\t\t<p>\n\t\t\t\t<input type=\"checkbox\" class=\"checkbox\" id=\"@@\" name=\"@@\" @@ />\n\t\t\t\t<label for=\"@@\">@@</label>\n\t\t\t</p>\n\t\t\t",
                &[&cid, &w.get_field_name("count"), &checked(&json!(count), &json!(true)), &cid, &__(ctx, "Show tag counts")],
            ));
        }
        ctx.echo(&out);
        Value::Null
    }
}
