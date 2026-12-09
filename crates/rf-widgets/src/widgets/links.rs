//! `WP_Widget_Links` (class-wp-widget-links.php) and bookmark-template.php
//! (`_walk_bookmarks()`, `wp_list_bookmarks()`).

use crate::util::{__, _x, arg, checked, esc_attr, esc_html, esc_url, get, get_s, isset, not_empty, parse_args, s, selected, t};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::php::{truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct Links;

/// `new WP_Widget_Links()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"description": __(ctx, "Your blogroll"), "customize_selective_refresh": true});
    WpWidget::new("WP_Widget_Links", "links", &__(ctx, "Links"), ops, json!({}), Arc::new(Links))
}

fn or(instance: &Value, key: &str, default: Value) -> Value {
    let v = get(instance, key);
    if v.is_null() { default } else { v.clone() }
}

impl WidgetImpl for Links {
    fn widget(&self, ctx: &Ctx, _w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let orderby = or(instance, "orderby", json!("name"));
        let order = if orderby == json!("rating") { "DESC" } else { "ASC" };
        static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r#" id="[^"]*""#).unwrap());
        let before_widget = RE.replace_all(&arg(args, "before_widget"), " id=\"%id\"").into_owned();
        let a = json!({
            "title_before": arg(args, "before_title"),
            "title_after": arg(args, "after_title"),
            "category_before": before_widget,
            "category_after": arg(args, "after_widget"),
            "show_images": or(instance, "images", json!(true)),
            "show_description": or(instance, "description", json!(false)),
            "show_name": or(instance, "name", json!(false)),
            "show_rating": or(instance, "rating", json!(false)),
            "category": or(instance, "category", json!(false)),
            "class": "linkcat widget",
            "orderby": orderby,
            "order": order,
            "limit": or(instance, "limit", json!(-1)),
        });
        let a = apply_filters(ctx, "widget_links_args", a, std::slice::from_ref(instance));
        wp_list_bookmarks(ctx, &a);
    }

    fn update(&self, _ctx: &Ctx, _w: &WpWidget, new: &Value, _old: &Value) -> Value {
        let mut instance = Map::new();
        for f in ["images", "name", "description", "rating"] {
            instance.insert(f.into(), json!(if isset(new, f) { 1 } else { 0 }));
        }
        let ob = get(new, "orderby");
        let ok = ["name", "rating", "id", "rand"].iter().any(|x| ob == &json!(x));
        instance.insert("orderby".into(), if ok { ob.clone() } else { json!("name") });
        instance.insert("category".into(), json!(value_intval(get(new, "category"))));
        instance.insert("limit".into(), json!(if not_empty(new, "limit") { value_intval(get(new, "limit")) } else { -1 }));
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"images": true, "name": true, "description": false, "rating": false, "category": false, "orderby": "name", "limit": -1})));
        let link_cats = match rf_models::terms::query::get_terms(ctx, &json!({"taxonomy": "link_category"})) {
            Ok(Ok(rf_models::terms::query::TermsResult::Terms(v))) => v,
            _ => vec![],
        };
        let mut limit = value_intval(get(&i, "limit"));
        if limit == 0 {
            limit = -1;
        }
        let id = |f: &str| w.get_field_id(f);
        let name = |f: &str| w.get_field_name(f);
        let mut out = t(
            "\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<select class=\"widefat\" id=\"@@\" name=\"@@\">\n\t\t\t\t<option value=\"\">@@</option>\n\t\t\t\t",
            &[&id("category"), &__(ctx, "Select Link Category:"), &id("category"), &name("category"), &_x(ctx, "All Links", "links widget")],
        );
        for c in &link_cats {
            out.push_str(&t(
                "\t\t\t\t\t<option value=\"@@\" @@>\n\t\t\t\t\t\t@@\t\t\t\t\t</option>\n\t\t\t\t",
                &[&c.term_id.to_string(), &selected(get(&i, "category"), &json!(c.term_id)), &esc_html(ctx, &c.name)],
            ));
        }
        let ob = get(&i, "orderby");
        out.push_str(&t(
            "\t\t\t</select>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<select name=\"@@\" id=\"@@\" class=\"widefat\">\n\t\t\t\t<option value=\"name\"@@>@@</option>\n\t\t\t\t<option value=\"rating\"@@>@@</option>\n\t\t\t\t<option value=\"id\"@@>@@</option>\n\t\t\t\t<option value=\"rand\"@@>@@</option>\n\t\t\t</select>\n\t\t</p>\n\n\t\t<p>\n",
            &[
                &id("orderby"),
                &__(ctx, "Sort by:"),
                &name("orderby"),
                &id("orderby"),
                &selected(ob, &json!("name")),
                &__(ctx, "Link title"),
                &selected(ob, &json!("rating")),
                &__(ctx, "Link rating"),
                &selected(ob, &json!("id")),
                &__(ctx, "Link ID"),
                &selected(ob, &json!("rand")),
                &_x(ctx, "Random", "Links widget"),
            ],
        ));
        let boxes = [("images", "Show Link Image"), ("name", "Show Link Name"), ("description", "Show Link Description"), ("rating", "Show Link Rating")];
        for (n, (f, label)) in boxes.iter().enumerate() {
            out.push_str(&t(
                "\t\t\t<input class=\"checkbox\" type=\"checkbox\"@@ id=\"@@\" name=\"@@\" />\n\t\t\t<label for=\"@@\">@@</label>\n",
                &[&checked(get(&i, f), &json!(true)), &id(f), &name(f), &id(f), &__(ctx, label)],
            ));
            if n < 3 {
                out.push_str("\t\t\t<br />\n\n");
            }
        }
        out.push_str(&t(
            "\t\t</p>\n\n\t\t<p>\n\t\t\t<label for=\"@@\">@@</label>\n\t\t\t<input id=\"@@\" name=\"@@\" type=\"text\" value=\"@@\" size=\"3\" />\n\t\t</p>\n\t\t",
            &[&id("limit"), &__(ctx, "Number of links to show:"), &id("limit"), &name("limit"), &if limit != -1 { limit.to_string() } else { String::new() }],
        ));
        ctx.echo(&out);
        Value::Null
    }
}

fn bfield(ctx: &Ctx, field: &str, b: &Value) -> String {
    s(&rf_models::bookmarks::sanitize_bookmark_field(ctx, field, get(b, field).clone(), value_intval(get(b, "link_id")).max(0) as u64, "display"))
}

/// `_walk_bookmarks( $bookmarks, $args )`.
pub fn _walk_bookmarks(ctx: &Ctx, bookmarks: &[Value], args: &Value) -> String {
    let defaults = json!({"show_updated": 0, "show_description": 0, "show_images": 1, "show_name": 0, "before": "<li>", "after": "</li>", "between": "\n", "show_rating": 0, "link_before": "", "link_after": ""});
    let a = Value::Object(parse_args(args, &defaults));
    let flag = |k: &str| truthy(get(&a, k));
    let mut output = String::new();
    for b in bookmarks {
        let recently_updated = truthy(get(b, "recently_updated"));
        output.push_str(&get_s(&a, "before"));
        if flag("show_updated") && recently_updated {
            output.push_str("<em>");
        }
        let the_link = if not_empty(b, "link_url") { esc_url(ctx, &get_s(b, "link_url")) } else { "#".to_string() };
        let desc = esc_attr(ctx, &bfield(ctx, "link_description", b));
        let name = esc_attr(ctx, &bfield(ctx, "link_name", b));
        let mut title = desc.clone();
        if flag("show_updated") {
            let updated_f = get_s(b, "link_updated_f");
            if !updated_f.starts_with("00") {
                let offset = (rf_core::php::floatval(&s(&rf_core::options::get_option(ctx, "gmt_offset"))) * 3600.0) as i64;
                let ts = value_intval(get(b, "link_updated_f")) + offset;
                let fmt = s(&rf_core::options::get_option(ctx, "links_updated_date_format"));
                title.push_str(" (");
                title.push_str(&crate::util::sprintf(&__(ctx, "Last updated: %s"), &[&rf_l10n::date::date_i18n(ctx, &fmt, Some(ts), true)]));
                title.push(')');
            }
        }
        let alt = format!(" alt=\"{}{}\"", name, if flag("show_description") { format!(" {title}") } else { String::new() });
        if !title.is_empty() {
            title = format!(" title=\"{title}\"");
        }
        let mut rel = get_s(b, "link_rel");
        let mut target = get_s(b, "link_target");
        if !target.is_empty() {
            target = format!(" target=\"{target}\"");
        }
        if !rel.is_empty() {
            rel = format!(" rel=\"{}\"", esc_attr(ctx, &rel));
        }
        output.push_str(&format!("<a href=\"{the_link}\"{rel}{title}{target}>"));
        output.push_str(&get_s(&a, "link_before"));
        let image = get_s(b, "link_image");
        if !image.is_empty() && flag("show_images") {
            if image.starts_with("http") {
                output.push_str(&format!("<img src=\"{image}\"{alt}{title} />"));
            } else {
                output.push_str(&format!("<img src=\"{}{image}\"{alt}{title} />", s(&rf_core::options::get_option(ctx, "siteurl"))));
            }
            if flag("show_name") {
                output.push_str(&format!(" {name}"));
            }
        } else {
            output.push_str(&name);
        }
        output.push_str(&get_s(&a, "link_after"));
        output.push_str("</a>");
        if flag("show_updated") && recently_updated {
            output.push_str("</em>");
        }
        if flag("show_description") && !desc.is_empty() {
            output.push_str(&get_s(&a, "between"));
            output.push_str(&desc);
        }
        if flag("show_rating") {
            output.push_str(&get_s(&a, "between"));
            output.push_str(&bfield(ctx, "link_rating", b));
        }
        output.push_str(&get_s(&a, "after"));
        output.push('\n');
    }
    output
}

/// `wp_list_bookmarks( $args )`: returns the HTML (echoed too when `echo` is truthy).
pub fn wp_list_bookmarks(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({
        "orderby": "name", "order": "ASC", "limit": -1, "category": "", "exclude_category": "", "category_name": "",
        "hide_invisible": 1, "show_updated": 0, "echo": 1, "categorize": 1, "title_li": __(ctx, "Bookmarks"),
        "title_before": "<h2>", "title_after": "</h2>", "category_orderby": "name", "category_order": "ASC",
        "class": "linkcat", "category_before": "<li id=\"%id\" class=\"%class\">", "category_after": "</li>",
    });
    let mut pa = parse_args(args, &defaults);
    let classes: Vec<String> = match pa.get("class") {
        Some(Value::Array(a)) => a.iter().map(s).collect(),
        Some(v) => s(v).split(' ').map(String::from).collect(),
        None => vec![],
    };
    let classes: Vec<String> = classes.iter().map(|c| rf_formatting::sanitize::sanitize_html_class(ctx, c, "")).collect();
    let class = crate::util::trim(&classes.join(" ")).to_string();
    pa.insert("class".into(), json!(class));
    let mut output = String::new();
    let mut cats = vec![];
    let mut categorize = pa.get("categorize").is_some_and(truthy);
    if categorize {
        let q = json!({"taxonomy": "link_category", "name__like": pa["category_name"], "include": pa["category"], "exclude": pa["exclude_category"], "orderby": pa["category_orderby"], "order": pa["category_order"], "hierarchical": 0});
        cats = match rf_models::terms::query::get_terms(ctx, &q) {
            Ok(Ok(rf_models::terms::query::TermsResult::Terms(v))) => v,
            _ => vec![],
        };
        if cats.is_empty() {
            categorize = false;
        }
    }
    let wrap = |output: &mut String, id: &str, title: &str, bookmarks: &[Value], pa: &Map<String, Value>| {
        output.push_str(&s(&pa["category_before"]).replace("%id", id).replace("%class", &class));
        output.push_str(&s(&pa["title_before"]));
        output.push_str(title);
        output.push_str(&s(&pa["title_after"]));
        output.push_str("\n\t<ul class='xoxo blogroll'>\n");
        output.push_str(&_walk_bookmarks(ctx, bookmarks, &Value::Object(pa.clone())));
        output.push_str("\n\t</ul>\n");
        output.push_str(&s(&pa["category_after"]));
        output.push('\n');
    };
    if categorize {
        for cat in &cats {
            let mut params = pa.clone();
            params.insert("category".into(), json!(cat.term_id));
            let bookmarks = rf_login::opml::get_bookmarks(ctx, &Value::Object(params)).unwrap_or_default();
            if bookmarks.is_empty() {
                continue;
            }
            let catname = s(&apply_filters(ctx, "link_category", json!(cat.name), &[]));
            wrap(&mut output, &format!("linkcat-{}", cat.term_id), &catname, &bookmarks, &pa);
        }
    } else {
        let bookmarks = rf_login::opml::get_bookmarks(ctx, &Value::Object(pa.clone())).unwrap_or_default();
        if !bookmarks.is_empty() {
            if pa.get("title_li").is_some_and(truthy) {
                wrap(&mut output, &format!("linkcat-{}", s(&pa["category"])), &s(&pa["title_li"]), &bookmarks, &pa);
            } else {
                output.push_str(&_walk_bookmarks(ctx, &bookmarks, &Value::Object(pa.clone())));
            }
        }
    }
    let html = s(&apply_filters(ctx, "wp_list_bookmarks", json!(output), &[]));
    if pa.get("echo").is_some_and(truthy) {
        ctx.echo(&html);
    }
    html
}
