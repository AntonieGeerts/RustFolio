//! `WP_Widget_RSS` (class-wp-widget-rss.php) and `wp_widget_rss_output()`,
//! `wp_widget_rss_form()`, `wp_widget_rss_process()` (widgets.php).

use crate::slots::Feed;
use crate::util::{__, arg, checked1, esc_attr, esc_html, esc_url, get, isset, not_empty, s, selected, sprintf, strip_tags, strip_to_http, t, trim, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::php::{truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct Rss;

/// `new WP_Widget_RSS()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"description": __(ctx, "Entries from any RSS or Atom feed."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_RSS", "rss", &__(ctx, "RSS"), ops, json!({"width": 400, "height": 200}), Arc::new(Rss))
}

impl WidgetImpl for Rss {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        if isset(instance, "error") && truthy(get(instance, "error")) {
            return;
        }
        let url = if not_empty(instance, "url") { s(get(instance, "url")) } else { String::new() };
        let url = strip_to_http(url);
        if url.is_empty() || url == "0" {
            return;
        }
        let bare = rf_core::util::untrailingslashit(&url);
        if bare == rf_core::links::site_url(ctx, "") || bare == rf_core::links::home_url(ctx, "") {
            return;
        }
        let rss = crate::slots::fetch_feed(ctx, &url);
        let mut title = get(instance, "title").clone();
        let mut desc = String::new();
        let mut link = String::new();
        if let Ok(feed) = &rss {
            desc = esc_attr(ctx, &strip_tags(&rf_formatting::entities::html_entity_decode(&feed.description)));
            if !truthy(&title) {
                title = json!(strip_tags(&feed.title));
            }
            link = strip_to_http(strip_tags(&feed.permalink));
        }
        if !truthy(&title) {
            title = json!(if !desc.is_empty() && desc != "0" { desc.clone() } else { __(ctx, "Unknown Feed") });
        }
        let mut title = widget_title(ctx, &s(&title), instance, &w.id_base);
        if truthy(&json!(title)) {
            let feed_url = strip_tags(&url);
            let feed_icon = rf_core::links::includes_url(ctx, "images/rss.png");
            let lazy = if rf_media::img::wp_lazy_loading_enabled(ctx, "img", "rss_widget_feed_icon") { " loading=\"lazy\"" } else { "" };
            let feed_link = format!(
                "<a class=\"rsswidget rss-widget-feed\" href=\"{}\"><img class=\"rss-widget-icon\" style=\"border:0\" width=\"14\" height=\"14\" src=\"{}\" alt=\"{}\"{} /></a> ",
                esc_url(ctx, &feed_url),
                esc_url(ctx, &feed_icon),
                esc_attr(ctx, &sprintf(&__(ctx, "RSS feed: %s"), &[&rf_formatting::text::wp_strip_all_tags(&title, false)])),
                lazy
            );
            let feed_link = s(&apply_filters(ctx, "rss_widget_feed_link", json!(feed_link), std::slice::from_ref(instance)));
            title = format!("{feed_link}<a class=\"rsswidget rss-widget-title\" href=\"{}\">{}</a>", esc_url(ctx, &link), esc_html(ctx, &title));
        }
        ctx.echo(&arg(args, "before_widget"));
        if truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let html5 = super::nav_open(ctx, &title, &__(ctx, "RSS Feed"));
        wp_widget_rss_output(ctx, &rss, instance);
        if html5 {
            ctx.echo("</nav>");
        }
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let testurl = isset(new, "url") && (!isset(old, "url") || get(new, "url") != get(old, "url"));
        wp_widget_rss_process(ctx, new, testurl)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let mut i = if !truthy(instance) {
            json!({"title": "", "url": "", "items": 10, "error": false, "show_summary": 0, "show_author": 0, "show_date": 0})
        } else {
            Value::Object(crate::util::to_map(instance))
        };
        i["number"] = w.number();
        wp_widget_rss_form(ctx, &i, &Value::Null);
        Value::Null
    }
}

/// `wp_widget_rss_output( $rss, $args )` with the feed already fetched (`Err` = `WP_Error`).
pub fn wp_widget_rss_output(ctx: &Ctx, rss: &Result<Feed, String>, args: &Value) {
    let feed = match rss {
        Err(msg) => {
            if ctx.is_admin() || crate::util::current_user_can(ctx, "manage_options") {
                ctx.echo(&format!("<p><strong>{}</strong> {}</p>", __(ctx, "RSS Error:"), esc_html(ctx, msg)));
            }
            return;
        }
        Ok(f) => f,
    };
    let a = Value::Object(crate::util::parse_args(args, &json!({"show_author": 0, "show_date": 0, "show_summary": 0, "items": 0})));
    let mut items = value_intval(get(&a, "items"));
    if !(1..=20).contains(&items) {
        items = 10;
    }
    let show_summary = value_intval(get(&a, "show_summary")) != 0;
    let show_author = value_intval(get(&a, "show_author")) != 0;
    let show_date = value_intval(get(&a, "show_date")) != 0;
    if feed.items.is_empty() {
        ctx.echo(&format!("<ul><li>{}</li></ul>", __(ctx, "An error has occurred, which probably means the feed is down. Try again later.")));
        return;
    }
    let mut out = String::from("<ul>");
    for item in feed.items.iter().take(items as usize) {
        let link = esc_url(ctx, &strip_tags(&strip_to_http(item.link.clone())));
        let mut title = esc_html(ctx, trim(&strip_tags(&item.title)));
        if title.is_empty() || title == "0" {
            title = __(ctx, "Untitled");
        }
        let desc = rf_formatting::entities::html_entity_decode(&item.description);
        let desc = esc_attr(ctx, &rf_formatting::text::wp_trim_words(ctx, &desc, 55, Some(" [&hellip;]")));
        let mut summary = String::new();
        if show_summary {
            summary = desc.clone();
            if let Some(stripped) = summary.strip_suffix("[...]") {
                summary = format!("{stripped}[&hellip;]");
            }
            summary = format!("<div class=\"rssSummary\">{}</div>", esc_html(ctx, &summary));
        }
        let mut date = String::new();
        if show_date && let Some(ts) = item.date.filter(|d| *d != 0) {
            let fmt = s(&rf_core::options::get_option(ctx, "date_format"));
            date = format!(" <span class=\"rss-date\">{}</span>", rf_l10n::date::date_i18n(ctx, &fmt, Some(ts), false));
        }
        let mut author = String::new();
        if show_author && let Some(name) = &item.author {
            author = format!(" <cite>{}</cite>", esc_html(ctx, &strip_tags(name)));
        }
        if link.is_empty() {
            out.push_str(&format!("<li>{title}{date}{summary}{author}</li>"));
        } else if show_summary {
            out.push_str(&format!("<li><a class='rsswidget' href='{link}'>{title}</a>{date}{summary}{author}</li>"));
        } else {
            out.push_str(&format!("<li><a class='rsswidget' href='{link}'>{title}</a>{date}{author}</li>"));
        }
    }
    out.push_str("</ul>");
    ctx.echo(&out);
}

/// `wp_widget_rss_output( $url_or_args, $args )` with a URL or an args array carrying `url`.
pub fn wp_widget_rss_output_value(ctx: &Ctx, rss: &Value, args: &Value) {
    match rss {
        Value::String(url) => wp_widget_rss_output(ctx, &crate::slots::fetch_feed(ctx, url), args),
        Value::Object(m) if m.get("url").is_some_and(|u| !u.is_null()) => {
            let feed = crate::slots::fetch_feed(ctx, &s(&m["url"]));
            wp_widget_rss_output(ctx, &feed, rss);
        }
        _ => {}
    }
}

/// `wp_widget_rss_form( $args, $inputs )`.
pub fn wp_widget_rss_form(ctx: &Ctx, args: &Value, inputs: &Value) {
    let default_inputs = json!({"url": true, "title": true, "items": true, "show_summary": true, "show_author": true, "show_date": true});
    let inputs = Value::Object(crate::util::parse_args(inputs, &default_inputs));
    let mut a = crate::util::to_map(args);
    let or = |a: &Map<String, Value>, k: &str, d: Value| a.get(k).filter(|v| !v.is_null()).cloned().unwrap_or(d);
    a.insert("title".into(), or(&a, "title", json!("")));
    a.insert("url".into(), or(&a, "url", json!("")));
    let mut items = value_intval(&or(&a, "items", json!(0)));
    if !(1..=20).contains(&items) {
        items = 10;
    }
    a.insert("items".into(), json!(items));
    for k in ["show_summary", "show_author", "show_date"] {
        let v = value_intval(&or(&a, k, get(&inputs, k).clone()));
        a.insert(k.into(), json!(v));
    }
    let av = Value::Object(a.clone());
    let mut out = String::new();
    if not_empty(&av, "error") {
        out.push_str(&format!("<p class=\"widget-error\"><strong>{}</strong> {}</p>", __(ctx, "RSS Error:"), esc_html(ctx, &s(get(&av, "error")))));
    }
    let n = esc_attr(ctx, &s(get(&av, "number")));
    let on = |k: &str| truthy(get(&inputs, k));
    if on("url") {
        out.push_str(&t(
            "\t<p><label for=\"rss-url-@@\">@@</label>\n\t<input class=\"widefat\" id=\"rss-url-@@\" name=\"widget-rss[@@][url]\" type=\"text\" value=\"@@\" /></p>\n",
            &[&n, &__(ctx, "Enter the RSS feed URL here:"), &n, &n, &esc_url(ctx, &s(get(&av, "url")))],
        ));
    }
    if on("title") {
        out.push_str(&t(
            "\t<p><label for=\"rss-title-@@\">@@</label>\n\t<input class=\"widefat\" id=\"rss-title-@@\" name=\"widget-rss[@@][title]\" type=\"text\" value=\"@@\" /></p>\n",
            &[&n, &__(ctx, "Give the feed a title (optional):"), &n, &n, &esc_attr(ctx, &s(get(&av, "title")))],
        ));
    }
    if on("items") {
        out.push_str(&t(
            "\t<p><label for=\"rss-items-@@\">@@</label>\n\t<select id=\"rss-items-@@\" name=\"widget-rss[@@][items]\">\n\t",
            &[&n, &__(ctx, "How many items would you like to display?"), &n, &n],
        ));
        for i in 1..=20 {
            out.push_str(&format!("<option value='{i}' {}>{i}</option>", selected(&json!(items), &json!(i))));
        }
        out.push_str("\t</select></p>\n");
    }
    if on("show_summary") || on("show_author") || on("show_date") {
        out.push_str("\t<p>\n\t");
        let boxes = [("show_summary", "show-summary", "Display item content?"), ("show_author", "show-author", "Display item author if available?"), ("show_date", "show-date", "Display item date?")];
        for (k, slug, label) in boxes {
            if on(k) {
                out.push_str(&t(
                    "\t\t<input id=\"rss-@@-@@\" name=\"widget-rss[@@][@@]\" type=\"checkbox\" value=\"1\" @@ />\n\t\t<label for=\"rss-@@-@@\">@@</label><br />\n\t",
                    &[slug, &n, &n, k, &checked1(get(&av, k)), slug, &n, &__(ctx, label)],
                ));
            }
        }
        out.push_str("\t</p>\n\t");
    }
    for input in ["url", "title", "items", "show_summary", "show_author", "show_date"] {
        if get(&inputs, input) == &json!("hidden") {
            let id = input.replace('_', "-");
            out.push_str(&t(
                "<input type=\"hidden\" id=\"rss-@@-@@\" name=\"widget-rss[@@][@@]\" value=\"@@\" />\n\t\t",
                &[&esc_attr(ctx, &id), &n, &n, &esc_attr(ctx, input), &esc_attr(ctx, &s(get(&av, input)))],
            ));
        }
    }
    ctx.echo(&out);
}

/// `wp_widget_rss_process( $widget_rss, $check_feed )`.
pub fn wp_widget_rss_process(ctx: &Ctx, widget_rss: &Value, check_feed: bool) -> Value {
    let mut items = value_intval(get(widget_rss, "items"));
    if !(1..=20).contains(&items) {
        items = 10;
    }
    let url = rf_formatting::escape::sanitize_url(ctx, &strip_tags(&s(get(widget_rss, "url"))), None);
    let title = trim(&strip_tags(&s(get(widget_rss, "title")))).to_string();
    let int_or0 = |k: &str| value_intval(get(widget_rss, k));
    let mut error = Value::Bool(false);
    let mut link = String::new();
    if check_feed {
        match crate::slots::fetch_feed(ctx, &url) {
            Err(e) => error = json!(e),
            Ok(feed) => link = strip_to_http(esc_url(ctx, &strip_tags(&feed.permalink))),
        }
    }
    json!({
        "title": title, "url": url, "link": link, "items": items, "error": error,
        "show_summary": int_or0("show_summary"), "show_author": int_or0("show_author"), "show_date": int_or0("show_date"),
    })
}
