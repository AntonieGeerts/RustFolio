//! wp-admin/includes/widgets.php: the classic widgets screen's widget list and controls
//! (`wp_list_widgets()`, `wp_list_widget_controls()`, `wp_widget_control()`,
//! `next_widget_id_number()`, `wp_widgets_access_body_class()`), for rf-admin-content.

use crate::api::{self, is_active_widget, registered_widget, registered_widget_control};
use crate::state::{self, WidgetCallback};
use crate::util::{__, _x, esc_attr, esc_html, get, s, sprintf, strip_tags, t, values};
use rf_core::{Ctx, Map, Value, json};
use std::sync::Arc;

/// `wp_list_widgets()`: echoes the available-widgets templates.
pub fn wp_list_widgets(ctx: &Ctx) {
    let mut sort: Vec<_> = api::registered_widgets(ctx).into_iter().map(|(_, w)| w).collect();
    sort.sort_by(|a, b| rf_admin::util::strnatcasecmp(&a.get_s("name"), &b.get_s("name")));
    let mut done: Vec<WidgetCallback> = vec![];
    for widget in sort {
        if done.iter().any(|c| c.same(&widget.callback)) {
            continue;
        }
        let wid = widget.get_s("id");
        let sidebar = is_active_widget(ctx, Some(&widget.callback), Some(&wid), None, false);
        done.push(widget.callback.clone());
        let mut params = widget.params();
        if params.is_empty() {
            params.push(json!([]));
        }
        let mut args = Map::new();
        args.insert("widget_id".into(), json!(wid));
        args.insert("widget_name".into(), widget.data.get("name").cloned().unwrap_or(Value::Null));
        args.insert("_display".into(), json!("template"));
        let control_id_base = registered_widget_control(ctx, &wid).and_then(|c| c.data.get("id_base").cloned()).filter(|v| !v.is_null());
        match control_id_base {
            Some(id_base) if !get(&params[0], "number").is_null() => {
                let id_base = s(&id_base);
                args.insert("_temp_id".into(), json!(format!("{id_base}-__i__")));
                args.insert("_multi_num".into(), json!(next_widget_id_number(ctx, &id_base)));
                args.insert("_add".into(), json!("multi"));
            }
            _ => {
                args.insert("_add".into(), json!("single"));
                if sidebar.is_some() {
                    args.insert("_hide".into(), json!("1"));
                }
            }
        }
        let control_args = vec![Value::Object(args), params[0].clone()];
        let sidebar_args = wp_list_widget_controls_dynamic_sidebar(ctx, control_args);
        wp_widget_control(ctx, sidebar_args.first().unwrap_or(&Value::Null));
    }
}

/// `wp_list_widget_controls( $sidebar, $sidebar_name )`: echoes a sidebar's widget controls.
pub fn wp_list_widget_controls(ctx: &Ctx, sidebar: &str, sidebar_name: &str) {
    rf_core::hooks::add_filter(ctx, "dynamic_sidebar_params", "wp_list_widget_controls_dynamic_sidebar", 10, |ctx, v, _| {
        Value::Array(wp_list_widget_controls_dynamic_sidebar(ctx, values(&v)))
    });
    let description = api::wp_sidebar_description(ctx, sidebar);
    ctx.echo(&format!("<div id=\"{}\" class=\"widgets-sortables\">", esc_attr(ctx, sidebar)));
    if !sidebar_name.is_empty() && sidebar_name != "0" {
        let add_to = sprintf(&__(ctx, "Add to: %s"), &[sidebar_name]);
        ctx.echo(&t(
            "\t\t<div class=\"sidebar-name\" data-add-to=\"@@\">\n\t\t\t<button type=\"button\" class=\"handlediv hide-if-no-js\" aria-expanded=\"true\">\n\t\t\t\t<span class=\"screen-reader-text\">@@</span>\n\t\t\t\t<span class=\"toggle-indicator\" aria-hidden=\"true\"></span>\n\t\t\t</button>\n\t\t\t<h2>@@ <span class=\"spinner\"></span></h2>\n\t\t</div>\n\t\t",
            &[&esc_attr(ctx, &add_to), &esc_html(ctx, sidebar_name), &esc_html(ctx, sidebar_name)],
        ));
    }
    if let Some(d) = description.filter(|d| !d.is_empty() && d != "0") {
        ctx.echo(&t("\t\t<div class=\"sidebar-description\">\n\t\t\t<p class=\"description\">@@</p>\n\t\t</div>\n\t\t", &[&d]));
    }
    api::dynamic_sidebar(ctx, &json!(sidebar));
    ctx.echo("</div>");
}

/// `wp_list_widget_controls_dynamic_sidebar( $params )` (`dynamic_sidebar_params` filter of
/// the widgets screen): wraps the widget and routes its callback to [`wp_widget_control`].
pub fn wp_list_widget_controls_dynamic_sidebar(ctx: &Ctx, mut params: Vec<Value>) -> Vec<Value> {
    let i = state::with_mut(ctx, |st| {
        st.widget_controls_i += 1;
        st.widget_controls_i
    });
    if params.is_empty() {
        params.push(json!({}));
    }
    let first = params[0].clone();
    let widget_id = s(get(&first, "widget_id"));
    let temp = get(&first, "_temp_id");
    let id = if temp.is_null() { widget_id.clone() } else { s(temp) };
    let hidden = if get(&first, "_hide").is_null() { "" } else { " style=\"display:none;\"" };
    let mut m = crate::util::to_map(&first);
    m.insert("before_widget".into(), json!(format!("<div id='widget-{i}_{id}' class='widget'{hidden}>")));
    m.insert("after_widget".into(), json!("</div>"));
    m.insert("before_title".into(), json!("%BEG_OF_TITLE%"));
    m.insert("after_title".into(), json!("%END_OF_TITLE%"));
    params[0] = Value::Object(m);
    state::with_mut(ctx, |st| {
        if let Some(w) = st.registered_widgets.get_mut(&widget_id) {
            let original = std::mem::replace(&mut w.callback, control_callback());
            w.data.insert("callback".into(), json!("wp_widget_control"));
            st.saved_callbacks.insert(widget_id.clone(), original);
        }
    });
    params
}

fn control_callback() -> WidgetCallback {
    WidgetCallback::Func {
        name: "wp_widget_control".into(),
        f: Arc::new(|ctx, params| {
            wp_widget_control(ctx, params.first().unwrap_or(&Value::Null));
            Value::Null
        }),
    }
}

/// `next_widget_id_number( $id_base )`.
pub fn next_widget_id_number(ctx: &Ctx, id_base: &str) -> i64 {
    let re = regex::Regex::new(&format!("{}-([0-9]+)$", regex::escape(id_base))).expect("valid regex");
    let mut number = 1i64;
    for (widget_id, _) in api::registered_widgets(ctx) {
        if let Some(c) = re.captures(&widget_id) {
            number = number.max(c[1].parse().unwrap_or(0));
        }
    }
    number + 1
}

/// `wp_widget_control( $sidebar_args )`: echoes one widget control; returns `$sidebar_args`.
pub fn wp_widget_control(ctx: &Ctx, sidebar_args: &Value) -> Value {
    let sa = |k: &str| get(sidebar_args, k).clone();
    let widget_id = s(&sa("widget_id"));
    let sidebar_id = sa("id");
    let sidebar_id = if sidebar_id.is_null() { Value::Bool(false) } else { sidebar_id };
    let key: Value = if rf_core::php::truthy(&sidebar_id) {
        let sw = api::sidebars_widgets_global(ctx);
        let list = crate::util::pairs(get(&sw, &s(&sidebar_id)));
        list.into_iter().find(|(_, v)| v == &json!(widget_id)).map(|(k, _)| k.parse::<i64>().map(|n| json!(n)).unwrap_or(json!(k))).unwrap_or(Value::Bool(false))
    } else {
        json!("-1")
    };
    let control = registered_widget_control(ctx, &widget_id);
    let cdata = |k: &str| control.as_ref().and_then(|c| c.data.get(k).cloned()).unwrap_or(Value::Null);
    let Some(widget) = registered_widget(ctx, &widget_id) else {
        return sidebar_args.clone();
    };
    let mut id_format = widget.get_s("id");
    let mut control_params = control.as_ref().map(|c| c.params()).unwrap_or_default();
    let widget_number = control_params.first().map(|p| get(p, "number").clone()).filter(|v| !v.is_null()).map(|v| s(&v)).unwrap_or_default();
    let id_base = if cdata("id_base").is_null() { widget_id.clone() } else { s(&cdata("id_base")) };
    let or_empty = |v: Value| if v.is_null() { String::new() } else { s(&v) };
    let width = or_empty(cdata("width"));
    let height = or_empty(cdata("height"));
    let multi_number = or_empty(sa("_multi_num"));
    let add_new = or_empty(sa("_add"));
    let or_default = |k: &str, d: &str| {
        let v = sa(k);
        if v.is_null() { d.to_string() } else { s(&v) }
    };
    let before_form = or_default("before_form", "<form method=\"post\">");
    let after_form = or_default("after_form", "</form>");
    let before_widget_content = or_default("before_widget_content", "<div class=\"widget-content\">");
    let after_widget_content = or_default("after_widget_content", "</div>");
    let truthy_s = |v: &str| !v.is_empty() && v != "0";
    let mut query_arg: Vec<(&str, Option<Value>)> = vec![("editwidget", Some(json!(widget.get_s("id"))))];
    if truthy_s(&add_new) {
        query_arg.push(("addnew", Some(json!(1))));
        if truthy_s(&multi_number) {
            query_arg.push(("num", Some(json!(multi_number))));
            query_arg.push(("base", Some(json!(id_base))));
        }
    } else {
        query_arg.push(("sidebar", if sidebar_id == Value::Bool(false) { None } else { Some(sidebar_id.clone()) }));
        query_arg.push(("key", if key == Value::Bool(false) { None } else { Some(key.clone()) }));
    }
    if s(&sa("_display")) == "template" && truthy_s(&widget_number) {
        if control_params.is_empty() {
            control_params.push(json!({}));
        }
        let mut p0 = crate::util::to_map(&control_params[0]);
        p0.insert("number".into(), json!(-1));
        control_params[0] = Value::Object(p0);
        if !cdata("id_base").is_null() {
            id_format = format!("{}-__i__", s(&cdata("id_base")));
        }
    }
    state::with_mut(ctx, |st| {
        let saved = st.saved_callbacks.shift_remove(&widget_id);
        if let Some(w) = st.registered_widgets.get_mut(&widget_id) {
            match saved {
                Some(cb) => {
                    w.data.insert("callback".into(), cb.to_value());
                    w.callback = cb;
                }
                None => {
                    w.data.insert("callback".into(), Value::Null);
                }
            }
        }
    });
    let widget_title = esc_html(ctx, &strip_tags(&s(&sa("widget_name"))));
    ctx.echo(&s(&sa("before_widget")));
    let href = crate::util::esc_url(ctx, &rf_core::util::add_query_arg_values(&query_arg, &ctx.request_uri()));
    ctx.ob_start();
    let has_form = match &control {
        Some(c) => c.callback.call(ctx, &control_params, &ctx.req.post),
        None => {
            ctx.echo(&format!("\t\t<p>{}</p>\n", __(ctx, "There are no options for this widget.")));
            Value::Null
        }
    };
    let control_html = ctx.ob_get_clean().unwrap_or_default();
    let noform_class = if has_form == json!("noform") || (control.is_none()) { " widget-control-noform" } else { "" };
    let save = rf_admin::template::get_submit_button_attrs(ctx, &__(ctx, "Save"), "primary widget-control-save right", "savewidget", false, &[("id", &format!("widget-{}-savewidget", esc_attr(ctx, &id_format)))]);
    let description = api::wp_widget_description(ctx, &widget_id).filter(|d| !d.is_empty() && d != "0");
    let description = format!("{}\n", description.unwrap_or_else(|| widget_title.clone()));
    let tpl = "\t<div class=\"widget-top\">\n\t<div class=\"widget-title-action\">\n\t\t<button type=\"button\" class=\"widget-action hide-if-no-js\" aria-expanded=\"false\">\n\t\t\t<span class=\"screen-reader-text edit\">\n\t\t\t\t@@\t\t\t</span>\n\t\t\t<span class=\"screen-reader-text add\">\n\t\t\t\t@@\t\t\t</span>\n\t\t\t<span class=\"toggle-indicator\" aria-hidden=\"true\"></span>\n\t\t</button>\n\t\t<a class=\"widget-control-edit hide-if-js\" href=\"@@\">\n\t\t\t<span class=\"edit\">@@</span>\n\t\t\t<span class=\"add\">@@</span>\n\t\t\t<span class=\"screen-reader-text\">@@</span>\n\t\t</a>\n\t</div>\n\t<div class=\"widget-title\"><h3>@@<span class=\"in-widget-title\"></span></h3></div>\n\t</div>\n\n\t<div class=\"widget-inside\">\n\t@@\t@@\t@@\t@@\t<input type=\"hidden\" name=\"widget-id\" class=\"widget-id\" value=\"@@\" />\n\t<input type=\"hidden\" name=\"id_base\" class=\"id_base\" value=\"@@\" />\n\t<input type=\"hidden\" name=\"widget-width\" class=\"widget-width\" value=\"@@\" />\n\t<input type=\"hidden\" name=\"widget-height\" class=\"widget-height\" value=\"@@\" />\n\t<input type=\"hidden\" name=\"widget_number\" class=\"widget_number\" value=\"@@\" />\n\t<input type=\"hidden\" name=\"multi_number\" class=\"multi_number\" value=\"@@\" />\n\t<input type=\"hidden\" name=\"add_new\" class=\"add_new\" value=\"@@\" />\n\n\t<div class=\"widget-control-actions\">\n\t\t<div class=\"alignleft\">\n\t\t\t<button type=\"button\" class=\"button-link button-link-delete widget-control-remove\">@@</button>\n\t\t\t<span class=\"widget-control-close-wrapper\">\n\t\t\t\t| <button type=\"button\" class=\"button-link widget-control-close\">@@</button>\n\t\t\t</span>\n\t\t</div>\n\t\t<div class=\"alignright@@\">\n\t\t\t@@\t\t\t<span class=\"spinner\"></span>\n\t\t</div>\n\t</div>\n\t@@\t</div>\n\n\t<div class=\"widget-description\">\n\t@@\t</div>\n\t@@";
    ctx.echo(&t(
        tpl,
        &[
            &sprintf(&__(ctx, "Edit widget: %s"), &[&widget_title]),
            &sprintf(&__(ctx, "Add widget: %s"), &[&widget_title]),
            &href,
            &_x(ctx, "Edit", "widget"),
            &_x(ctx, "Add", "widget"),
            &widget_title,
            &widget_title,
            &before_form,
            &before_widget_content,
            &control_html,
            &after_widget_content,
            &esc_attr(ctx, &id_format),
            &esc_attr(ctx, &id_base),
            &esc_attr(ctx, &width),
            &esc_attr(ctx, &height),
            &esc_attr(ctx, &widget_number),
            &esc_attr(ctx, &multi_number),
            &esc_attr(ctx, &add_new),
            &__(ctx, "Delete"),
            &__(ctx, "Done"),
            noform_class,
            &save,
            &after_form,
            &description,
            &s(&sa("after_widget")),
        ],
    ));
    sidebar_args.clone()
}

/// `wp_widgets_access_body_class( $classes )`.
pub fn wp_widgets_access_body_class(classes: &str) -> String {
    format!("{classes} widgets_access ")
}

/// `wp_maybe_load_widgets()` (plugins_loaded @0): when the `load_default_widgets` filter
/// passes, hooks [`wp_widgets_add_menu`] onto `_admin_menu`. (The default widget classes
/// themselves are registered at boot by `widgets::register_classes`.)
pub fn wp_maybe_load_widgets(ctx: &Ctx) {
    if !rf_core::hooks::apply_filters_bool(ctx, "load_default_widgets", true, &[]) {
        return;
    }
    rf_core::hooks::add_action(ctx, "_admin_menu", "wp_widgets_add_menu", 10, |ctx, _| wp_widgets_add_menu(ctx));
}

/// `wp_widgets_add_menu()`: adds Appearance > Widgets to `$submenu['themes.php']`
/// (index 8 on classic themes, appended on block themes), then `ksort( SORT_NUMERIC )`.
pub fn wp_widgets_add_menu(ctx: &Ctx) {
    if !rf_theme::current_theme_supports(ctx, "widgets", &[]) {
        return;
    }
    let item = rf_admin::state::MenuItem::new(&[__(ctx, "Widgets").as_str(), "edit_theme_options", "widgets.php"]);
    let block_theme = rf_theme::wp_is_block_theme(ctx);
    rf_admin::state::with_state(ctx, |st| {
        let list = st.submenu.entry("themes.php".to_string()).or_default();
        if block_theme {
            list.push(item);
        } else {
            list.set(8, item);
        }
        list.ksort();
    });
}
