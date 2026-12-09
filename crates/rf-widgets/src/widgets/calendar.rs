//! `WP_Widget_Calendar` (class-wp-widget-calendar.php).

use crate::util::{__, arg, get, not_empty, parse_args, s, sanitize_text_field, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct Calendar;

/// `new WP_Widget_Calendar()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_calendar", "description": __(ctx, "A calendar of your site\u{2019}s posts."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Calendar", "calendar", &__(ctx, "Calendar"), ops, json!({}), Arc::new(Calendar))
}

impl WidgetImpl for Calendar {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { String::new() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        ctx.echo(&arg(args, "before_widget"));
        if rf_core::php::truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        // `private static $instance`.
        let n = crate::state::with(ctx, |st| st.calendar_instance);
        if n == 0 {
            ctx.echo("<div id=\"calendar_wrap\" class=\"calendar_wrap\">");
        } else {
            ctx.echo("<div class=\"calendar_wrap\">");
        }
        rf_query::general_template::get_calendar(ctx, &json!({}));
        ctx.echo("</div>");
        ctx.echo(&arg(args, "after_widget"));
        crate::state::with_mut(ctx, |st| st.calendar_instance += 1);
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = crate::util::to_map(old);
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"title": ""})));
        ctx.echo(&format!("{}\t\t", super::title_p(ctx, w, &s(get(&i, "title")))));
        Value::Null
    }
}
