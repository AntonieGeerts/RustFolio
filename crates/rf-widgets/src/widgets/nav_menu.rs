//! `WP_Nav_Menu_Widget` (class-wp-nav-menu-widget.php).

use crate::util::{__, arg, esc_attr, esc_html, get, not_empty, s, sanitize_text_field, selected, sprintf, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::php::{truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

pub struct NavMenu;

/// `new WP_Nav_Menu_Widget()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"description": __(ctx, "Add a navigation menu to your sidebar."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Nav_Menu_Widget", "nav_menu", &__(ctx, "Navigation Menu"), ops, json!({}), Arc::new(NavMenu))
}

impl WidgetImpl for NavMenu {
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let nav_menu = if not_empty(instance, "nav_menu") { crate::nav_menu::wp_get_nav_menu_object(ctx, get(instance, "nav_menu")) } else { None };
        let Some(nav_menu) = nav_menu else {
            return;
        };
        let default_title = __(ctx, "Menu");
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { String::new() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        ctx.echo(&arg(args, "before_widget"));
        if truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let menu_v = rf_models::terms::term_to_value(&nav_menu);
        let nav_menu_args = if crate::util::navigation_widgets_format(ctx) == "html5" {
            let t2 = crate::util::trim(&crate::util::strip_tags(&title)).to_string();
            let aria_label = if !t2.is_empty() && t2 != "0" { t2 } else { default_title };
            json!({"fallback_cb": "", "menu": menu_v, "container": "nav", "container_aria_label": aria_label, "items_wrap": "<ul id=\"%1$s\" class=\"%2$s\">%3$s</ul>"})
        } else {
            json!({"fallback_cb": "", "menu": menu_v})
        };
        let a = apply_filters(ctx, "widget_nav_menu_args", nav_menu_args, &[menu_v.clone(), Value::Object(args.clone()), instance.clone()]);
        crate::nav_menu_template::wp_nav_menu(ctx, &a);
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, _old: &Value) -> Value {
        let mut instance = Map::new();
        if not_empty(new, "title") {
            instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        }
        if not_empty(new, "nav_menu") {
            instance.insert("nav_menu".into(), json!(value_intval(get(new, "nav_menu"))));
        }
        crate::util::map_to_php(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let title = s(get(instance, "title"));
        let nav_menu = match get(instance, "nav_menu") {
            Value::Null => json!(""),
            v => v.clone(),
        };
        let menus = crate::nav_menu::wp_get_nav_menus(ctx, &json!({}));
        let (empty_style, not_empty_style) = if menus.is_empty() { (" style=\"display:none\" ", "") } else { ("", " style=\"display:none\" ") };
        let nav_menu_style = if !truthy(&nav_menu) { "display: none;" } else { "" };
        let customizer = crate::slots::customize_manager_loaded(ctx);
        let url = if customizer { "javascript: wp.customize.panel( \"nav_menus\" ).focus();".to_string() } else { rf_core::links::admin_url(ctx, "nav-menus.php") };
        let mut out = t("\t\t<p class=\"nav-menu-widget-no-menus-message\" @@>\n\t\t\t", &[not_empty_style]);
        out.push_str(&sprintf(&__(ctx, "No menus have been created yet. <a href=\"%s\">Create some</a>."), &[&esc_attr(ctx, &url)]));
        let (tid, mid) = (w.get_field_id("title"), w.get_field_id("nav_menu"));
        out.push_str(&t(
            "\t\t</p>\n\t\t<div class=\"nav-menu-widget-form-controls\" @@>\n\t\t\t<p>\n\t\t\t\t<label for=\"@@\">@@</label>\n\t\t\t\t<input type=\"text\" class=\"widefat\" id=\"@@\" name=\"@@\" value=\"@@\" />\n\t\t\t</p>\n\t\t\t<p>\n\t\t\t\t<label for=\"@@\">@@</label>\n\t\t\t\t<select id=\"@@\" name=\"@@\">\n\t\t\t\t\t<option value=\"0\">@@</option>\n\t\t\t\t\t",
            &[empty_style, &tid, &__(ctx, "Title:"), &tid, &w.get_field_name("title"), &esc_attr(ctx, &title), &mid, &__(ctx, "Select Menu:"), &mid, &w.get_field_name("nav_menu"), &__(ctx, "&mdash; Select &mdash;")],
        ));
        for m in &menus {
            out.push_str(&t(
                "\t\t\t\t\t\t<option value=\"@@\" @@>\n\t\t\t\t\t\t\t@@\t\t\t\t\t\t</option>\n\t\t\t\t\t",
                &[&m.term_id.to_string(), &selected(&nav_menu, &json!(m.term_id)), &esc_html(ctx, &m.name)],
            ));
        }
        out.push_str("\t\t\t\t</select>\n\t\t\t</p>\n\t\t\t");
        if customizer {
            out.push_str(&t("\t\t\t\t<p class=\"edit-selected-nav-menu\" style=\"@@\">\n\t\t\t\t\t<button type=\"button\" class=\"button\">@@</button>\n\t\t\t\t</p>\n\t\t\t", &[nav_menu_style, &__(ctx, "Edit Menu")]));
        }
        out.push_str("\t\t</div>\n\t\t");
        ctx.echo(&out);
        Value::Null
    }
}
