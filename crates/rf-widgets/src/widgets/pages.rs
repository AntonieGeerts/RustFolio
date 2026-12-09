//! `WP_Widget_Pages` (class-wp-widget-pages.php).

use crate::util::{__, arg, esc_attr, get, not_empty, parse_args, s, sanitize_text_field, selected, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct Pages;

/// `new WP_Widget_Pages()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_pages", "description": __(ctx, "A list of your site&#8217;s Pages."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Pages", "pages", &__(ctx, "Pages"), ops, json!({}), Arc::new(Pages))
}

impl WidgetImpl for Pages {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let default_title = __(ctx, "Pages");
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { default_title.clone() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        let mut sortby = if not_empty(instance, "sortby") { get(instance, "sortby").clone() } else { json!("menu_order") };
        let exclude = if not_empty(instance, "exclude") { get(instance, "exclude").clone() } else { json!("") };
        if sortby == json!("menu_order") {
            sortby = json!("menu_order, post_title");
        }
        let list_args = apply_filters(ctx, "widget_pages_args", json!({"title_li": "", "echo": 0, "sort_column": sortby, "exclude": exclude}), std::slice::from_ref(instance));
        let output = rf_query::post_template::wp_list_pages(ctx, &list_args);
        if !output.is_empty() {
            ctx.echo(&arg(args, "before_widget"));
            if rf_core::php::truthy(&json!(title)) {
                ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
            }
            let html5 = super::nav_open(ctx, &title, &default_title);
            ctx.echo(&t("\n\t\t\t<ul>\n\t\t\t\t@@\t\t\t</ul>\n\n\t\t\t", &[&output]));
            if html5 {
                ctx.echo("</nav>");
            }
            ctx.echo(&arg(args, "after_widget"));
        }
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = crate::util::to_map(old);
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        let sortby = get(new, "sortby");
        let ok = ["post_title", "menu_order", "ID"].iter().any(|x| sortby == &json!(x));
        instance.insert("sortby".into(), if ok { sortby.clone() } else { json!("menu_order") });
        instance.insert("exclude".into(), json!(sanitize_text_field(ctx, &s(get(new, "exclude")))));
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"sortby": "post_title", "title": "", "exclude": ""})));
        let (tid, sid, eid) = (esc_attr(ctx, &w.get_field_id("title")), esc_attr(ctx, &w.get_field_id("sortby")), esc_attr(ctx, &w.get_field_id("exclude")));
        let sortby = get(&i, "sortby");
        ctx.echo(&t(
            "\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input class=\"widefat\" id=\"@@\" name=\"@@\" type=\"text\" value=\"@@\" />\n\t\t</p>\n\n\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<select name=\"@@\" id=\"@@\" class=\"widefat\">\n\t\t\t\t<option value=\"post_title\"@@>@@</option>\n\t\t\t\t<option value=\"menu_order\"@@>@@</option>\n\t\t\t\t<option value=\"ID\"@@>@@</option>\n\t\t\t</select>\n\t\t</p>\n\n\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input type=\"text\" value=\"@@\" name=\"@@\" id=\"@@\" class=\"widefat\" />\n\t\t\t<br />\n\t\t\t<small>@@</small>\n\t\t</p>\n\t\t",
            &[
                &tid,
                &__(ctx, "Title:"),
                &tid,
                &esc_attr(ctx, &w.get_field_name("title")),
                &esc_attr(ctx, &s(get(&i, "title"))),
                &sid,
                &__(ctx, "Sort by:"),
                &esc_attr(ctx, &w.get_field_name("sortby")),
                &sid,
                &selected(sortby, &json!("post_title")),
                &__(ctx, "Page title"),
                &selected(sortby, &json!("menu_order")),
                &__(ctx, "Page order"),
                &selected(sortby, &json!("ID")),
                &__(ctx, "Page ID"),
                &eid,
                &__(ctx, "Exclude:"),
                &esc_attr(ctx, &s(get(&i, "exclude"))),
                &esc_attr(ctx, &w.get_field_name("exclude")),
                &eid,
                &__(ctx, "Page IDs, separated by commas."),
            ],
        ));
        Value::Null
    }
}
