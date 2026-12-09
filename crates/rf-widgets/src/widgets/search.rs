//! `WP_Widget_Search` (class-wp-widget-search.php).

use crate::util::{__, _x, arg, get, not_empty, parse_args, s, sanitize_text_field, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct Search;

/// `new WP_Widget_Search()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_search", "description": __(ctx, "A search form for your site."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Search", "search", &_x(ctx, "Search", "Search widget"), ops, json!({}), Arc::new(Search))
}

impl WidgetImpl for Search {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { String::new() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        ctx.echo(&arg(args, "before_widget"));
        if rf_core::php::truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        rf_query::general_template::get_search_form(ctx, &json!({}));
        ctx.echo(&arg(args, "after_widget"));
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"title": ""})));
        ctx.echo(&format!("{}\t\t", super::title_p(ctx, w, &s(get(&i, "title")))));
        Value::Null
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = crate::util::to_map(old);
        let new = Value::Object(parse_args(new, &json!({"title": ""})));
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(&new, "title")))));
        Value::Object(instance)
    }
}
