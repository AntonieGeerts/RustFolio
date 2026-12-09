//! `WP_Widget_Recent_Comments` (class-wp-widget-recent-comments.php).

use crate::util::{__, _x, arg, esc_attr, esc_url, get, isset, not_empty, s, sanitize_text_field, sprintf, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::{apply_filters, apply_filters_bool};
use rf_core::php::{absint, truthy};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct RecentComments;

/// `new WP_Widget_Recent_Comments()` (hooks `recent_comments_style` on `wp_head` when the
/// widget is active or in the Customizer preview).
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_recent_comments", "description": __(ctx, "Your site&#8217;s most recent comments."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    let w = WpWidget::new("WP_Widget_Recent_Comments", "recent-comments", &__(ctx, "Recent Comments"), ops, json!({}), Arc::new(RecentComments)).with_alt_option_name("widget_recent_comments");
    if crate::api::is_active_widget(ctx, None, None, Some(&w.id_base), true).is_some() || crate::slots::is_customize_preview(ctx) {
        let id_base = w.id_base.clone();
        rf_core::hooks::add_action(ctx, "wp_head", "WP_Widget_Recent_Comments::recent_comments_style", 10, move |ctx, _| recent_comments_style(ctx, &id_base));
    }
    w
}

/// `WP_Widget_Recent_Comments::recent_comments_style()`.
pub fn recent_comments_style(ctx: &Ctx, id_base: &str) {
    if !rf_theme::current_theme_supports(ctx, "widgets", &[]) || !apply_filters_bool(ctx, "show_recent_comments_widget_style", true, &[json!(id_base)]) {
        return;
    }
    ctx.echo("<style>.recentcomments a{display:inline !important;padding:0 !important;margin:0 !important;}</style>");
}

impl WidgetImpl for RecentComments {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let mut output = String::new();
        let default_title = __(ctx, "Recent Comments");
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { default_title.clone() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        let mut number = if not_empty(instance, "number") { absint(get(instance, "number")) } else { 5 };
        if number == 0 {
            number = 5;
        }
        let cargs = apply_filters(ctx, "widget_comments_args", json!({"number": number, "status": "approve", "post_status": "publish"}), std::slice::from_ref(instance));
        let comments = match rf_models::comments::query::get_comments(ctx, &cargs) {
            Ok(rf_models::comments::query::CommentsResult::Comments(c)) => c,
            _ => vec![],
        };
        output.push_str(&arg(args, "before_widget"));
        if truthy(&json!(title)) {
            output.push_str(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let first = crate::state::with_mut(ctx, |st| !std::mem::replace(&mut st.recent_comments_first_used, true));
        let recent_comments_id = if first { "recentcomments".to_string() } else { format!("recentcomments-{}", w.number_s()) };
        let html5 = crate::util::navigation_widgets_format(ctx) == "html5";
        if html5 {
            let t2 = crate::util::trim(&crate::util::strip_tags(&title)).to_string();
            let aria_label = if !t2.is_empty() && t2 != "0" { t2 } else { default_title.clone() };
            output.push_str(&format!("<nav aria-label=\"{}\">", esc_attr(ctx, &aria_label)));
        }
        output.push_str(&format!("<ul id=\"{}\">", esc_attr(ctx, &recent_comments_id)));
        if !comments.is_empty() {
            let mut post_ids: Vec<u64> = vec![];
            for c in &comments {
                if !post_ids.contains(&c.comment_post_id) {
                    post_ids.push(c.comment_post_id);
                }
            }
            let _ = rf_models::posts::_prime_post_caches(ctx, &post_ids, false);
            for c in &comments {
                output.push_str("<li class=\"recentcomments\">");
                let post = rf_models::posts::get_post(ctx, c.comment_post_id).ok().flatten();
                let post_title = match &post {
                    Some(p) => rf_query::post_template::get_the_title(ctx, Some(p)),
                    None => String::new(),
                };
                let link = rf_models::comments::template::get_comment_link(ctx, c, &json!({})).unwrap_or_default();
                output.push_str(&sprintf(
                    &_x(ctx, "%1$s on %2$s", "widgets"),
                    &[
                        &format!("<span class=\"comment-author-link\">{}</span>", rf_models::comments::template::get_comment_author_link(ctx, c)),
                        &format!("<a href=\"{}\">{}</a>", esc_url(ctx, &link), post_title),
                    ],
                ));
                output.push_str("</li>");
            }
        }
        output.push_str("</ul>");
        if html5 {
            output.push_str("</nav>");
        }
        output.push_str(&arg(args, "after_widget"));
        ctx.echo(&output);
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = crate::util::to_map(old);
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        instance.insert("number".into(), json!(absint(get(new, "number"))));
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let title = s(get(instance, "title"));
        let number = if isset(instance, "number") { absint(get(instance, "number")) } else { 5 };
        let (tid, nid) = (w.get_field_id("title"), w.get_field_id("number"));
        ctx.echo(&t(
            "\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input class=\"widefat\" id=\"@@\" name=\"@@\" type=\"text\" value=\"@@\" />\n\t\t</p>\n\n\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input class=\"tiny-text\" id=\"@@\" name=\"@@\" type=\"number\" step=\"1\" min=\"1\" value=\"@@\" size=\"3\" />\n\t\t</p>\n\t\t",
            &[&tid, &__(ctx, "Title:"), &tid, &w.get_field_name("title"), &esc_attr(ctx, &title), &nid, &__(ctx, "Number of comments to show:"), &nid, &w.get_field_name("number"), &number.to_string()],
        ));
        Value::Null
    }
}
