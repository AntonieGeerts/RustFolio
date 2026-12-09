//! `WP_Widget_Recent_Posts` (class-wp-widget-recent-posts.php).

use crate::util::{__, arg, checked1, esc_attr, get, isset, not_empty, s, sanitize_text_field, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::php::{absint, truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct RecentPosts;

/// `new WP_Widget_Recent_Posts()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_recent_entries", "description": __(ctx, "Your site&#8217;s most recent Posts."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Recent_Posts", "recent-posts", &__(ctx, "Recent Posts"), ops, json!({}), Arc::new(RecentPosts)).with_alt_option_name("widget_recent_entries")
}

impl WidgetImpl for RecentPosts {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let default_title = __(ctx, "Recent Posts");
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { default_title.clone() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        let mut number = if not_empty(instance, "number") { absint(get(instance, "number")) } else { 5 };
        if number == 0 {
            number = 5;
        }
        let show_date = truthy(get(instance, "show_date"));
        let qargs = apply_filters(ctx, "widget_posts_args", json!({"posts_per_page": number, "no_found_rows": true, "post_status": "publish", "ignore_sticky_posts": true}), std::slice::from_ref(instance));
        let r = rf_query::query::WpQuery::new(ctx, &qargs);
        if !r.have_posts(ctx) {
            return;
        }
        ctx.echo("\n\t\t");
        ctx.echo(&arg(args, "before_widget"));
        ctx.echo("\n\t\t");
        if truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let html5 = super::nav_open(ctx, &title, &default_title);
        ctx.echo("\n\t\t<ul>\n\t\t\t");
        let queried = rf_query::conditionals::get_queried_object_id(ctx);
        for p in r.posts() {
            ctx.echo("\t\t\t\t");
            let post_title = rf_query::post_template::get_the_title(ctx, Some(&p));
            let title = if !post_title.is_empty() && post_title != "0" { post_title } else { __(ctx, "(no title)") };
            let aria_current = if queried == p.id as i64 { " aria-current=\"page\"" } else { "" };
            ctx.echo(&t(
                "\t\t\t\t<li>\n\t\t\t\t\t<a href=\"@@\"@@>@@</a>\n\t\t\t\t\t",
                &[&rf_rewrite::links::the_permalink(ctx, rf_rewrite::links::PostArg::Id(p.id)), aria_current, &title],
            ));
            if show_date {
                let date = rf_query::general_template::get_the_date(ctx, "", Some(&p)).unwrap_or_default();
                ctx.echo(&t("\t\t\t\t\t\t<span class=\"post-date\">@@</span>\n\t\t\t\t\t", &[&date]));
            }
            ctx.echo("\t\t\t\t</li>\n\t\t\t");
        }
        ctx.echo("\t\t</ul>\n\n\t\t");
        if html5 {
            ctx.echo("</nav>");
        }
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = crate::util::to_map(old);
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        instance.insert("number".into(), json!(value_intval(get(new, "number"))));
        instance.insert("show_date".into(), json!(isset(new, "show_date") && truthy(get(new, "show_date"))));
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let title = if isset(instance, "title") { esc_attr(ctx, &s(get(instance, "title"))) } else { String::new() };
        let number = if isset(instance, "number") { absint(get(instance, "number")) } else { 5 };
        let show_date = isset(instance, "show_date") && truthy(get(instance, "show_date"));
        let (tid, nid, did) = (w.get_field_id("title"), w.get_field_id("number"), w.get_field_id("show_date"));
        ctx.echo(&t(
            "\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input class=\"widefat\" id=\"@@\" name=\"@@\" type=\"text\" value=\"@@\" />\n\t\t</p>\n\n\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input class=\"tiny-text\" id=\"@@\" name=\"@@\" type=\"number\" step=\"1\" min=\"1\" value=\"@@\" size=\"3\" />\n\t\t</p>\n\n\t\t<p>\n\t\t\t<input class=\"checkbox\" type=\"checkbox\"@@ id=\"@@\" name=\"@@\" />\n\t\t\t<label for=\"@@\">@@</label>\n\t\t</p>\n\t\t",
            &[
                &tid,
                &__(ctx, "Title:"),
                &tid,
                &w.get_field_name("title"),
                &title,
                &nid,
                &__(ctx, "Number of posts to show:"),
                &nid,
                &w.get_field_name("number"),
                &number.to_string(),
                &checked1(&json!(show_date)),
                &did,
                &w.get_field_name("show_date"),
                &did,
                &__(ctx, "Display post date?"),
            ],
        ));
        Value::Null
    }
}
