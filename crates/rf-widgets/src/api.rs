//! `wp-includes/widgets.php`: sidebars, widget registration, `dynamic_sidebar()`, the
//! `sidebars_widgets` option, `retrieve_widgets()` / `wp_map_sidebars_widgets()`,
//! `the_widget()`, `wp_widgets_init()` and the widget helpers of the block/REST era.

use crate::state::{self, RegisteredWidget, WidgetCallback};
use crate::util::{self, __, from_pairs, get, pairs, s, to_map, values};
use rf_core::hooks::{apply_filters, apply_filters_bool, did_action, do_action};
use rf_core::options::{get_option, get_option_or, update_option};
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Value, json};
use std::rc::Rc;

/// `_doing_it_wrong( $function, $message, $version )`: fires `doing_it_wrong_run` (PHP
/// notices are not emitted).
pub fn _doing_it_wrong(ctx: &Ctx, function: &str, message: &str, version: &str) {
    do_action(ctx, "doing_it_wrong_run", &[json!(function), json!(message), json!(version)]);
    if apply_filters_bool(ctx, "doing_it_wrong_trigger_error", true, &[json!(function), json!(message), json!(version)]) {
        tracing::debug!("_doing_it_wrong({function}): {message} ({version})");
    }
}

/// `register_widget( $widget )` for a class registered with
/// [`crate::widget::register_widget_class`].
pub fn register_widget(ctx: &Ctx, class: &str) {
    crate::widget::factory_register(ctx, class);
}

/// `unregister_widget( $widget )`.
pub fn unregister_widget(ctx: &Ctx, class: &str) {
    crate::widget::factory_unregister(ctx, class);
}

/// `register_sidebars( $number, $args )`.
pub fn register_sidebars(ctx: &Ctx, number: i64, args: &Value) {
    let args = match args {
        Value::String(qs) => rf_core::http::parse_str(qs),
        other => other.clone(),
    };
    for i in 1..=number {
        let mut a = to_map(&args);
        if number > 1 {
            let name = if !get(&args, "name").is_null() { util::sprintf(&s(get(&args, "name")), &[&i.to_string()]) } else { util::sprintf(&__(ctx, "Sidebar %d"), &[&i.to_string()]) };
            a.insert("name".into(), json!(name));
        } else {
            let name = if !get(&args, "name").is_null() { get(&args, "name").clone() } else { json!(__(ctx, "Sidebar")) };
            a.insert("name".into(), name);
        }
        // Custom specified ID's are suffixed if they exist already.
        if !get(&args, "id").is_null() {
            let base = s(get(&args, "id"));
            let mut id = base.clone();
            let mut n = 2;
            while is_registered_sidebar(ctx, &id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            a.insert("id".into(), json!(id));
        } else {
            let mut n = state::with(ctx, |st| st.registered_sidebars.len());
            loop {
                n += 1;
                let id = format!("sidebar-{n}");
                if !is_registered_sidebar(ctx, &id) {
                    a.insert("id".into(), json!(id));
                    break;
                }
            }
        }
        register_sidebar(ctx, &Value::Object(a));
    }
}

/// `register_sidebar( $args )`: returns the sidebar ID.
pub fn register_sidebar(ctx: &Ctx, args: &Value) -> String {
    let i = state::with(ctx, |st| st.registered_sidebars.len()) + 1;
    let id_is_empty = !truthy(get(args, "id"));
    let defaults = json!({
        "name": util::sprintf(&__(ctx, "Sidebar %d"), &[&i.to_string()]),
        "id": format!("sidebar-{i}"),
        "description": "",
        "class": "",
        "before_widget": "<li id=\"%1$s\" class=\"widget %2$s\">",
        "after_widget": "</li>\n",
        "before_title": "<h2 class=\"widgettitle\">",
        "after_title": "</h2>\n",
        "before_sidebar": "",
        "after_sidebar": "",
        "show_in_rest": false,
    });
    let defaults = apply_filters(ctx, "register_sidebar_defaults", defaults, &[]);
    let sidebar = rf_core::util::wp_parse_args(args, &defaults);
    let sidebar = to_map(&sidebar);
    let id = s(sidebar.get("id").unwrap_or(&Value::Null));
    if id_is_empty {
        let msg = util::sprintf(
            &__(ctx, "No %1$s was set in the arguments array for the \"%2$s\" sidebar. Defaulting to \"%3$s\". Manually set the %1$s to \"%3$s\" to silence this notice and keep existing sidebar content."),
            &["<code>id</code>", &s(sidebar.get("name").unwrap_or(&Value::Null)), &id],
        );
        _doing_it_wrong(ctx, "register_sidebar", &msg, "4.2.0");
    }
    state::with_mut(ctx, |st| {
        st.registered_sidebars.insert(id.clone(), sidebar.clone());
    });
    rf_theme::add_theme_support(ctx, "widgets", vec![]);
    do_action(ctx, "register_sidebar", &[Value::Object(sidebar)]);
    id
}

/// `unregister_sidebar( $sidebar_id )`.
pub fn unregister_sidebar(ctx: &Ctx, sidebar_id: &str) {
    state::with_mut(ctx, |st| {
        st.registered_sidebars.shift_remove(sidebar_id);
    });
}

/// `is_registered_sidebar( $sidebar_id )`.
pub fn is_registered_sidebar(ctx: &Ctx, sidebar_id: &str) -> bool {
    state::with(ctx, |st| st.registered_sidebars.contains_key(sidebar_id))
}

/// `$wp_registered_sidebars` (a copy).
pub fn registered_sidebars(ctx: &Ctx) -> Vec<(String, Map<String, Value>)> {
    state::with(ctx, |st| st.registered_sidebars.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// `$wp_registered_sidebars` as a PHP array value.
pub fn registered_sidebars_value(ctx: &Ctx) -> Value {
    Value::Object(registered_sidebars(ctx).into_iter().map(|(k, v)| (k, Value::Object(v))).collect())
}

/// Set a `$wp_registered_sidebars` entry directly (what `_wp_block_theme_register_classic_sidebars()`
/// does; does not add `widgets` theme support).
pub fn set_registered_sidebar(ctx: &Ctx, id: &str, sidebar: Map<String, Value>) {
    state::with_mut(ctx, |st| {
        st.registered_sidebars.insert(id.to_string(), sidebar);
    });
}

/// `$wp_registered_widgets[ $id ]`.
pub fn registered_widget(ctx: &Ctx, id: &str) -> Option<RegisteredWidget> {
    state::with(ctx, |st| st.registered_widgets.get(id).cloned())
}

/// `$wp_registered_widgets` (a copy).
pub fn registered_widgets(ctx: &Ctx) -> Vec<(String, RegisteredWidget)> {
    state::with(ctx, |st| st.registered_widgets.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// `$wp_registered_widget_controls[ $id ]`.
pub fn registered_widget_control(ctx: &Ctx, id: &str) -> Option<RegisteredWidget> {
    state::with(ctx, |st| st.registered_widget_controls.get(id).cloned())
}

/// `$wp_registered_widget_controls` (a copy).
pub fn registered_widget_controls(ctx: &Ctx) -> Vec<(String, RegisteredWidget)> {
    state::with(ctx, |st| st.registered_widget_controls.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// `$wp_registered_widget_updates[ $id_base ]`.
pub fn registered_widget_update(ctx: &Ctx, id_base: &str) -> Option<RegisteredWidget> {
    state::with(ctx, |st| st.registered_widget_updates.get(id_base).cloned())
}

fn merge_entry(name: Option<&str>, id: Option<&str>, callback: &WidgetCallback, params: Vec<Value>, options: Map<String, Value>) -> Map<String, Value> {
    let mut m = Map::new();
    if let Some(name) = name {
        m.insert("name".into(), json!(name));
    }
    if let Some(id) = id {
        m.insert("id".into(), json!(id));
    }
    m.insert("callback".into(), callback.to_value());
    m.insert("params".into(), Value::Array(params));
    for (k, v) in options {
        m.insert(k, v);
    }
    m
}

/// `wp_register_sidebar_widget( $id, $name, $output_callback, $options, ...$params )`.
pub fn wp_register_sidebar_widget(ctx: &Ctx, id: &str, name: &str, output_callback: WidgetCallback, options: &Value, params: Vec<Value>) {
    let id = id.to_lowercase();
    let classname_default = match &output_callback {
        WidgetCallback::Func { name, .. } => json!(name),
        other => other.to_value(),
    };
    let options = util::parse_args(options, &json!({"classname": classname_default}));
    let widget = merge_entry(Some(name), Some(&id), &output_callback, params, options);
    let exists = state::with(ctx, |st| st.registered_widgets.contains_key(&id));
    if !exists || did_action(ctx, "widgets_init") > 0 {
        do_action(ctx, "wp_register_sidebar_widget", &[Value::Object(widget.clone())]);
        state::with_mut(ctx, |st| {
            st.registered_widgets.insert(id, RegisteredWidget { data: widget, callback: output_callback });
        });
    }
}

/// `wp_widget_description( $id )`.
pub fn wp_widget_description(ctx: &Ctx, id: &str) -> Option<String> {
    let d = state::with(ctx, |st| st.registered_widgets.get(id).and_then(|w| w.data.get("description").cloned()))?;
    if d.is_null() {
        return None;
    }
    Some(util::esc_html(ctx, &s(&d)))
}

/// `wp_sidebar_description( $id )`.
pub fn wp_sidebar_description(ctx: &Ctx, id: &str) -> Option<String> {
    let d = state::with(ctx, |st| st.registered_sidebars.get(id).and_then(|w| w.get("description").cloned()))?;
    if d.is_null() {
        return None;
    }
    Some(rf_formatting::kses::wp_kses(ctx, &s(&d), rf_formatting::kses::AllowedHtml::Context("sidebar_description"), &[]))
}

/// `wp_unregister_sidebar_widget( $id )`.
pub fn wp_unregister_sidebar_widget(ctx: &Ctx, id: &str) {
    do_action(ctx, "wp_unregister_sidebar_widget", &[json!(id)]);
    let id = id.to_lowercase();
    state::with_mut(ctx, |st| {
        st.registered_widgets.shift_remove(&id);
    });
    wp_unregister_widget_control(ctx, &id);
}

/// `wp_register_widget_control( $id, $name, $control_callback, $options, ...$params )`.
pub fn wp_register_widget_control(ctx: &Ctx, id: &str, name: &str, control_callback: WidgetCallback, options: &Value, params: Vec<Value>) {
    let id = id.to_lowercase();
    let id_base = _get_widget_id_base(&id);
    let exists = state::with(ctx, |st| st.registered_widget_controls.contains_key(&id));
    if exists && did_action(ctx, "widgets_init") == 0 {
        return;
    }
    let mut options = util::parse_args(options, &json!({"width": 250, "height": 200}));
    let width = rf_core::php::value_intval(options.get("width").unwrap_or(&Value::Null));
    let height = rf_core::php::value_intval(options.get("height").unwrap_or(&Value::Null));
    options.insert("width".into(), json!(width));
    options.insert("height".into(), json!(height));
    let widget = merge_entry(Some(name), Some(&id), &control_callback, params, options);
    let has_update = state::with_mut(ctx, |st| {
        st.registered_widget_controls.insert(id.clone(), RegisteredWidget { data: widget.clone(), callback: control_callback.clone() });
        st.registered_widget_updates.contains_key(&id_base)
    });
    if has_update {
        return;
    }
    let mut upd = widget;
    if let Some(Value::Array(p)) = upd.get_mut("params")
        && let Some(Value::Object(first)) = p.first_mut()
        && first.get("number").is_some_and(|n| !n.is_null())
    {
        first.insert("number".into(), json!(-1));
    }
    for k in ["width", "height", "name", "id"] {
        upd.shift_remove(k);
    }
    state::with_mut(ctx, |st| {
        st.registered_widget_updates.insert(id_base, RegisteredWidget { data: upd, callback: control_callback });
    });
}

/// `_register_widget_update_callback( $id_base, $update_callback, $options, ...$params )`.
pub fn _register_widget_update_callback(ctx: &Ctx, id_base: &str, update_callback: WidgetCallback, options: &Value, params: Vec<Value>) {
    if state::with(ctx, |st| st.registered_widget_updates.contains_key(id_base)) {
        return;
    }
    let widget = merge_entry(None, None, &update_callback, params, to_map(options));
    state::with_mut(ctx, |st| {
        st.registered_widget_updates.insert(id_base.to_string(), RegisteredWidget { data: widget, callback: update_callback });
    });
}

/// `_register_widget_form_callback( $id, $name, $form_callback, $options, ...$params )`.
pub fn _register_widget_form_callback(ctx: &Ctx, id: &str, name: &str, form_callback: WidgetCallback, options: &Value, params: Vec<Value>) {
    let id = id.to_lowercase();
    if state::with(ctx, |st| st.registered_widget_controls.contains_key(&id)) && did_action(ctx, "widgets_init") == 0 {
        return;
    }
    let mut options = util::parse_args(options, &json!({"width": 250, "height": 200}));
    let width = rf_core::php::value_intval(options.get("width").unwrap_or(&Value::Null));
    let height = rf_core::php::value_intval(options.get("height").unwrap_or(&Value::Null));
    options.insert("width".into(), json!(width));
    options.insert("height".into(), json!(height));
    let widget = merge_entry(Some(name), Some(&id), &form_callback, params, options);
    state::with_mut(ctx, |st| {
        st.registered_widget_controls.insert(id, RegisteredWidget { data: widget, callback: form_callback });
    });
}

/// `wp_unregister_widget_control( $id )` (= `wp_register_widget_control( $id, '', '' )`).
pub fn wp_unregister_widget_control(ctx: &Ctx, id: &str) {
    let id = id.to_lowercase();
    let id_base = _get_widget_id_base(&id);
    state::with_mut(ctx, |st| {
        st.registered_widget_controls.shift_remove(&id);
        st.registered_widget_updates.shift_remove(&id_base);
    });
}

/// The `$index` argument of `dynamic_sidebar()` / `is_active_sidebar()`.
fn sidebar_index(ctx: &Ctx, index: &Value, by_name: bool) -> String {
    if let Value::Number(n) = index
        && n.is_i64()
    {
        return format!("sidebar-{}", n.as_i64().unwrap_or(0));
    }
    let idx = rf_formatting::sanitize::sanitize_title(ctx, &s(index), "", "save");
    if by_name {
        for (key, value) in registered_sidebars(ctx) {
            if rf_formatting::sanitize::sanitize_title(ctx, &s(value.get("name").unwrap_or(&Value::Null)), "", "save") == idx {
                return key;
            }
        }
    }
    idx
}

fn classname_of(w: &RegisteredWidget) -> String {
    let mut classname = String::new();
    for cn in values(w.data.get("classname").unwrap_or(&Value::Null)) {
        match &cn {
            Value::String(x) => {
                classname.push('_');
                classname.push_str(x);
            }
            Value::Object(m) if m.contains_key("__widget_class") => {
                classname.push('_');
                classname.push_str(&s(&m["__widget_class"]));
            }
            _ => {}
        }
    }
    classname.trim_start_matches('_').to_string()
}

/// Builds the `$params` of a sidebar widget call (`dynamic_sidebar()` / `wp_render_widget()`).
fn widget_params(sidebar: &Map<String, Value>, id: &str, w: &RegisteredWidget, html_id: &str) -> Vec<Value> {
    let mut first = sidebar.clone();
    first.insert("widget_id".into(), json!(id));
    first.insert("widget_name".into(), w.data.get("name").cloned().unwrap_or(Value::Null));
    let before = s(first.get("before_widget").unwrap_or(&Value::Null));
    let classname = classname_of(w);
    first.insert("before_widget".into(), json!(util::sprintf(&before, &[html_id, &classname])));
    let mut params = vec![Value::Object(first)];
    params.extend(w.params());
    params
}

/// `dynamic_sidebar( $index )` — echoes the widgets of a sidebar; `$index` is an int
/// (`sidebar-N`), a sidebar ID or a sidebar name.
pub fn dynamic_sidebar(ctx: &Ctx, index: &Value) -> bool {
    let index = sidebar_index(ctx, index, true);
    let sidebars_widgets = wp_get_sidebars_widgets(ctx);
    let sidebar = state::with(ctx, |st| st.registered_sidebars.get(&index).cloned());
    let list = get(&sidebars_widgets, &index).clone();
    let sidebar = match sidebar {
        Some(sb) if !sb.is_empty() && truthy(&list) && matches!(list, Value::Array(_) | Value::Object(_)) => sb,
        _ => {
            do_action(ctx, "dynamic_sidebar_before", &[json!(index), json!(false)]);
            do_action(ctx, "dynamic_sidebar_after", &[json!(index), json!(false)]);
            return apply_filters_bool(ctx, "dynamic_sidebar_has_widgets", false, &[json!(index)]);
        }
    };
    let mut sidebar = sidebar;
    let before_sidebar = util::sprintf(&s(sidebar.get("before_sidebar").unwrap_or(&Value::Null)), &[&s(sidebar.get("id").unwrap_or(&Value::Null)), &s(sidebar.get("class").unwrap_or(&Value::Null))]);
    sidebar.insert("before_sidebar".into(), json!(before_sidebar));
    do_action(ctx, "dynamic_sidebar_before", &[json!(index), json!(true)]);
    if !ctx.is_admin() && truthy(&json!(before_sidebar)) {
        ctx.echo(&before_sidebar);
    }
    let mut did_one = false;
    for id in values(&list) {
        let id = s(&id);
        let Some(w) = registered_widget(ctx, &id) else { continue };
        let params = widget_params(&sidebar, &id, &w, &id.replace('\\', "_"));
        let params = values(&apply_filters(ctx, "dynamic_sidebar_params", Value::Array(params), &[]));
        // The callback is read after the filter (wp_list_widget_controls_dynamic_sidebar swaps it).
        let w = registered_widget(ctx, &id).unwrap_or(w);
        do_action(ctx, "dynamic_sidebar", &[w.to_value()]);
        w.callback.call(ctx, &params, &json!({}));
        did_one = true;
    }
    let after = s(sidebar.get("after_sidebar").unwrap_or(&Value::Null));
    if !ctx.is_admin() && truthy(&json!(after)) {
        ctx.echo(&after);
    }
    do_action(ctx, "dynamic_sidebar_after", &[json!(index), json!(true)]);
    apply_filters_bool(ctx, "dynamic_sidebar_has_widgets", did_one, &[json!(index)])
}

/// [`dynamic_sidebar`] with output buffering: the echoed markup and the return value.
pub fn dynamic_sidebar_html(ctx: &Ctx, index: &Value) -> (String, bool) {
    ctx.ob_start();
    let r = dynamic_sidebar(ctx, index);
    (ctx.ob_get_clean().unwrap_or_default(), r)
}

/// `is_active_widget( $callback, $widget_id, $id_base, $skip_inactive )`: the sidebar ID
/// containing a matching widget, or `None` (`false`).
pub fn is_active_widget(ctx: &Ctx, callback: Option<&WidgetCallback>, widget_id: Option<&str>, id_base: Option<&str>, skip_inactive: bool) -> Option<String> {
    let sidebars_widgets = wp_get_sidebars_widgets(ctx);
    if !matches!(sidebars_widgets, Value::Array(_) | Value::Object(_)) {
        return None;
    }
    for (sidebar, widgets) in pairs(&sidebars_widgets) {
        if skip_inactive && (sidebar == "wp_inactive_widgets" || sidebar.starts_with("orphaned_widgets")) {
            continue;
        }
        if !matches!(widgets, Value::Array(_) | Value::Object(_)) {
            continue;
        }
        for widget in values(&widgets) {
            let widget = s(&widget);
            let reg = registered_widget(ctx, &widget);
            let cb_match = match (callback, &reg) {
                (Some(cb), Some(r)) => r.callback.same(cb),
                _ => false,
            };
            let base_match = id_base.is_some_and(|b| !b.is_empty() && _get_widget_id_base(&widget) == b);
            if cb_match || base_match {
                let wid_ok = match widget_id {
                    None | Some("") => true,
                    Some(wid) => reg.as_ref().is_some_and(|r| r.get_s("id") == wid),
                };
                if wid_ok {
                    return Some(sidebar);
                }
            }
        }
    }
    None
}

/// `is_dynamic_sidebar()`.
pub fn is_dynamic_sidebar(ctx: &Ctx) -> bool {
    let sidebars_widgets = get_option(ctx, "sidebars_widgets");
    for (index, _) in registered_sidebars(ctx) {
        let list = get(&sidebars_widgets, &index);
        if truthy(list) {
            for widget in values(list) {
                if registered_widget(ctx, &s(&widget)).is_some() {
                    return true;
                }
            }
        }
    }
    false
}

/// `is_active_sidebar( $index )`.
pub fn is_active_sidebar(ctx: &Ctx, index: &Value) -> bool {
    let index = sidebar_index(ctx, index, false);
    let sidebars_widgets = wp_get_sidebars_widgets(ctx);
    let active = truthy(get(&sidebars_widgets, &index));
    apply_filters_bool(ctx, "is_active_sidebar", active, &[json!(index)])
}

/// `wp_get_sidebars_widgets()`.
pub fn wp_get_sidebars_widgets(ctx: &Ctx) -> Value {
    let mut sw = if !ctx.is_admin() {
        if !truthy(&state::with(ctx, |st| st.wp_sidebars_widgets.clone())) {
            let v = get_option_or(ctx, "sidebars_widgets", json!([]));
            state::with_mut(ctx, |st| st.wp_sidebars_widgets = v);
        }
        state::with(ctx, |st| st.wp_sidebars_widgets.clone())
    } else {
        get_option_or(ctx, "sidebars_widgets", json!([]))
    };
    if let Value::Object(m) = &mut sw {
        m.shift_remove("array_version");
    }
    state::with_mut(ctx, |st| st.sidebars_widgets = sw.clone());
    apply_filters(ctx, "sidebars_widgets", sw, &[])
}

/// The `$sidebars_widgets` global.
pub fn sidebars_widgets_global(ctx: &Ctx) -> Value {
    state::with(ctx, |st| st.sidebars_widgets.clone())
}

/// Set the `$sidebars_widgets` global.
pub fn set_sidebars_widgets_global(ctx: &Ctx, v: Value) {
    state::with_mut(ctx, |st| st.sidebars_widgets = v);
}

/// `wp_get_sidebar( $id )`.
pub fn wp_get_sidebar(ctx: &Ctx, id: &str) -> Option<Map<String, Value>> {
    for (_, sidebar) in registered_sidebars(ctx) {
        if s(sidebar.get("id").unwrap_or(&Value::Null)) == id {
            return Some(sidebar);
        }
    }
    if id == "wp_inactive_widgets" {
        let mut m = Map::new();
        m.insert("id".into(), json!("wp_inactive_widgets"));
        m.insert("name".into(), json!(__(ctx, "Inactive widgets")));
        return Some(m);
    }
    None
}

/// `wp_set_sidebars_widgets( $sidebars_widgets )`.
pub fn wp_set_sidebars_widgets(ctx: &Ctx, sidebars_widgets: Value) {
    state::with_mut(ctx, |st| st.wp_sidebars_widgets = Value::Null);
    let mut m = to_map(&sidebars_widgets);
    if !m.contains_key("array_version") || m.get("array_version").is_some_and(Value::is_null) {
        m.insert("array_version".into(), json!(3));
    }
    let _ = update_option(ctx, "sidebars_widgets", Value::Object(m), None);
}

/// `wp_get_widget_defaults()`.
pub fn wp_get_widget_defaults(ctx: &Ctx) -> Value {
    Value::Object(registered_sidebars(ctx).into_iter().map(|(k, _)| (k, json!([]))).collect())
}

/// `wp_convert_widget_settings( $base_name, $option_name, $settings )`.
pub fn wp_convert_widget_settings(ctx: &Ctx, base_name: &str, option_name: &str, settings: Map<String, Value>) -> Map<String, Value> {
    let mut single = false;
    let mut changed = false;
    if settings.is_empty() {
        single = true;
    } else {
        for number in settings.keys() {
            if number == "number" {
                continue;
            }
            if !rf_core::php::is_numeric(number) {
                single = true;
                break;
            }
        }
    }
    let mut settings = settings;
    if single {
        let mut m = Map::new();
        m.insert("2".into(), Value::Object(settings));
        settings = m;
        let mut sidebars_widgets = if ctx.is_admin() {
            get_option(ctx, "sidebars_widgets")
        } else {
            if !truthy(&state::with(ctx, |st| st.wp_sidebars_widgets.clone())) {
                let v = get_option_or(ctx, "sidebars_widgets", json!([]));
                state::with_mut(ctx, |st| st.wp_sidebars_widgets = v);
            }
            state::with(ctx, |st| st.wp_sidebars_widgets.clone())
        };
        let mut sw = to_map(&sidebars_widgets);
        'outer: for (index, sidebar) in sw.clone() {
            if matches!(sidebar, Value::Array(_) | Value::Object(_)) {
                for (i, name) in pairs(&sidebar) {
                    if s(&name) == base_name {
                        let mut sb = to_map(&sidebar);
                        sb.insert(i, json!(format!("{}-2", s(&name))));
                        sw.insert(index, util::map_to_php(sb));
                        changed = true;
                        break 'outer;
                    }
                }
            }
        }
        sidebars_widgets = Value::Object(sw);
        if ctx.is_admin() {
            if changed {
                let _ = update_option(ctx, "sidebars_widgets", sidebars_widgets, None);
            }
        } else {
            state::with_mut(ctx, |st| st.wp_sidebars_widgets = sidebars_widgets);
        }
    }
    settings.insert("_multiwidget".into(), json!(1));
    if ctx.is_admin() {
        let _ = update_option(ctx, option_name, Value::Object(settings.clone()), None);
    }
    settings
}

/// `the_widget( $widget, $instance, $args )` — echoes a widget class outside a sidebar.
pub fn the_widget(ctx: &Ctx, widget: &str, instance: &Value, args: &Value) {
    let Some(widget_obj) = state::with(ctx, |st| st.factory.get(widget).cloned()) else {
        let msg = util::sprintf(&__(ctx, "Widgets need to be registered using %s, before they can be displayed."), &["<code>register_widget()</code>"]);
        _doing_it_wrong(ctx, "the_widget", &msg, "4.9.0");
        return;
    };
    let default_args = json!({
        "before_widget": "<div class=\"widget %s\">",
        "after_widget": "</div>",
        "before_title": "<h2 class=\"widgettitle\">",
        "after_title": "</h2>",
    });
    let mut args = util::parse_args(args, &default_args);
    let before = util::sprintf(&s(args.get("before_widget").unwrap_or(&Value::Null)), &[&s(widget_obj.widget_options.get("classname").unwrap_or(&Value::Null))]);
    args.insert("before_widget".into(), json!(before));
    let instance = Value::Object(util::parse_args(instance, &json!({})));
    let instance = apply_filters(ctx, "widget_display_callback", instance, &[widget_obj.to_value(), Value::Object(args.clone())]);
    if instance == Value::Bool(false) {
        return;
    }
    do_action(ctx, "the_widget", &[json!(widget), instance.clone(), Value::Object(args.clone())]);
    widget_obj._set(json!(-1));
    crate::widget::call_widget(ctx, &widget_obj, &args, &instance);
}

/// `_get_widget_id_base( $id )`.
pub fn _get_widget_id_base(id: &str) -> String {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"-[0-9]+$").unwrap());
    RE.replace(id, "").into_owned()
}

/// `_wp_sidebars_changed()` (on `after_switch_theme`).
pub fn _wp_sidebars_changed(ctx: &Ctx) {
    let sw = sidebars_widgets_global(ctx);
    if !matches!(sw, Value::Array(_) | Value::Object(_)) {
        let filtered = wp_get_sidebars_widgets(ctx);
        set_sidebars_widgets_global(ctx, filtered);
    }
    retrieve_widgets(ctx, &json!(true));
}

/// PHP `sort()` on a list of array keys (numeric strings compare numerically).
fn php_sort_keys(v: &mut [String]) {
    v.sort_by(|a, b| {
        let (na, nb) = (rf_core::php::is_numeric(a), rf_core::php::is_numeric(b));
        if na && nb {
            rf_core::php::floatval(a).partial_cmp(&rf_core::php::floatval(b)).unwrap_or(std::cmp::Ordering::Equal)
        } else {
            a.as_bytes().cmp(b.as_bytes())
        }
    });
}

/// `retrieve_widgets( $theme_changed )`: validates and maps the `$sidebars_widgets`
/// global against the registered sidebars/widgets (saving it unless `$theme_changed` is
/// `'customize'`).
pub fn retrieve_widgets(ctx: &Ctx, theme_changed: &Value) -> Value {
    let mut registered_sidebars_keys: Vec<String> = registered_sidebars(ctx).into_iter().map(|(k, _)| k).collect();
    let registered_widgets_ids: Vec<String> = state::with(ctx, |st| st.registered_widgets.keys().cloned().collect());
    let mut sidebars_widgets = sidebars_widgets_global(ctx);
    let theme_mod = rf_theme::get_theme_mod(ctx, "sidebars_widgets", Value::Bool(false));
    if !matches!(theme_mod, Value::Array(_) | Value::Object(_)) {
        if !truthy(&sidebars_widgets) {
            return json!([]);
        }
        let mut m = to_map(&sidebars_widgets);
        m.shift_remove("array_version");
        sidebars_widgets = Value::Object(m.clone());
        let mut keys: Vec<String> = m.keys().cloned().collect();
        php_sort_keys(&mut keys);
        php_sort_keys(&mut registered_sidebars_keys);
        if keys == registered_sidebars_keys {
            let sw = _wp_remove_unregistered_widgets(ctx, &sidebars_widgets, &registered_widgets_ids);
            set_sidebars_widgets_global(ctx, sw.clone());
            return sw;
        }
    }
    // Discard invalid, theme-specific widgets from sidebars.
    let sw = _wp_remove_unregistered_widgets(ctx, &sidebars_widgets, &registered_widgets_ids);
    let sw = wp_map_sidebars_widgets(ctx, &sw);
    let mut m = to_map(&sw);
    for (_, v) in m.iter_mut() {
        if !matches!(v, Value::Array(_) | Value::Object(_)) {
            *v = json!([]);
        }
    }
    // Find hidden/lost multi-widget instances.
    let shown: Vec<String> = m.values().flat_map(values).map(|v| s(&v)).collect();
    let mut lost: Vec<(String, Value)> = registered_widgets_ids
        .iter()
        .enumerate()
        .filter(|(_, id)| !shown.contains(id))
        .map(|(i, id)| (i.to_string(), json!(id)))
        .collect();
    static NUM: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^.+?-([0-9]+)$").unwrap());
    lost.retain(|(_, id)| {
        let id = s(id);
        let number = NUM.captures(&id).map(|c| c[1].to_string()).unwrap_or(id.clone());
        !(rf_core::php::is_numeric(&number) && rf_core::php::intval(&number) < 2)
    });
    let mut inactive: Vec<Value> = lost.into_iter().map(|(_, v)| v).collect();
    inactive.extend(values(m.get("wp_inactive_widgets").unwrap_or(&Value::Null)));
    m.insert("wp_inactive_widgets".into(), Value::Array(inactive));
    let sw = Value::Object(m);
    set_sidebars_widgets_global(ctx, sw.clone());
    if s(theme_changed) != "customize" {
        wp_set_sidebars_widgets(ctx, sw.clone());
    }
    sw
}

/// `wp_map_sidebars_widgets( $existing_sidebars_widgets )`.
pub fn wp_map_sidebars_widgets(ctx: &Ctx, existing: &Value) -> Value {
    let registered: Vec<String> = registered_sidebars(ctx).into_iter().map(|(k, _)| k).collect();
    let mut new: Map<String, Value> = Map::new();
    new.insert("wp_inactive_widgets".into(), json!([]));
    if !matches!(existing, Value::Array(_) | Value::Object(_)) || !truthy(existing) {
        return Value::Object(new);
    }
    let mut existing = to_map(existing);
    for (sidebar, widgets) in existing.clone() {
        if sidebar == "wp_inactive_widgets" || sidebar.starts_with("orphaned_widgets") {
            let mut inactive = values(&new["wp_inactive_widgets"]);
            inactive.extend(values(&widgets));
            new.insert("wp_inactive_widgets".into(), Value::Array(inactive));
            existing.shift_remove(&sidebar);
        }
    }
    // If old and new theme have just one sidebar, map it and we're done.
    if existing.len() == 1 && registered.len() == 1 {
        let last = existing.values().next_back().cloned().unwrap_or(Value::Null);
        new.insert(registered[0].clone(), last);
        return Value::Object(new);
    }
    // Map locations with the same slug.
    let existing_keys: Vec<String> = existing.keys().cloned().collect();
    for sidebar in &registered {
        if existing_keys.contains(sidebar) {
            new.insert(sidebar.clone(), existing.get(sidebar).cloned().unwrap_or(Value::Null));
            existing.shift_remove(sidebar);
        } else if !new.contains_key(sidebar) {
            new.insert(sidebar.clone(), json!([]));
        }
    }
    // If there are more sidebars, try to map them.
    if !existing.is_empty() {
        let groups: [&[&str]; 4] = [&["sidebar", "primary", "main", "right"], &["second", "left"], &["sidebar-2", "footer", "bottom"], &["header", "top"]];
        for group in groups {
            for outer_slug in group {
                // PHP reuses `$slug` as the inner loop variable: once the inner loop has run,
                // the following new sidebars are compared with the slug it stopped at.
                let mut slug: &str = outer_slug;
                'new_sidebar: for new_sidebar in &registered {
                    if !stripos(new_sidebar, slug) && !stripos(slug, new_sidebar) {
                        continue;
                    }
                    for sidebar in existing.keys().cloned().collect::<Vec<_>>() {
                        for inner_slug in group {
                            slug = inner_slug;
                            if !stripos(&sidebar, slug) && !stripos(slug, &sidebar) {
                                continue;
                            }
                            if existing.get(&sidebar).is_some_and(truthy) {
                                let mut merged = values(new.get(new_sidebar).unwrap_or(&Value::Null));
                                merged.extend(values(&existing[&sidebar]));
                                new.insert(new_sidebar.clone(), Value::Array(merged));
                                existing.shift_remove(&sidebar);
                                continue 'new_sidebar;
                            }
                        }
                    }
                }
            }
        }
    }
    // Move any left over widgets to inactive sidebar.
    for widgets in existing.values() {
        if matches!(widgets, Value::Array(_) | Value::Object(_)) && truthy(widgets) {
            let mut inactive = values(&new["wp_inactive_widgets"]);
            inactive.extend(values(widgets));
            new.insert("wp_inactive_widgets".into(), Value::Array(inactive));
        }
    }
    // Sidebars_widgets settings from when this theme was previously active.
    let old = rf_theme::get_theme_mod(ctx, "sidebars_widgets", Value::Bool(false));
    let old = get(&old, "data").clone();
    if matches!(old, Value::Array(_) | Value::Object(_)) {
        let mut old: Map<String, Value> = to_map(&old).into_iter().filter(|(_, v)| truthy(v)).collect();
        for (new_sidebar, new_widgets) in &new {
            if old.contains_key(new_sidebar) && truthy(new_widgets) {
                old.shift_remove(new_sidebar);
            }
        }
        old.retain(|k, _| !k.starts_with("orphaned_widgets"));
        let old_v = _wp_remove_unregistered_widgets(ctx, &Value::Object(old), &[]);
        let mut old = to_map(&old_v);
        for (_, v) in new.iter_mut() {
            if !matches!(v, Value::Array(_) | Value::Object(_)) {
                *v = json!([]);
            }
        }
        if !old.is_empty() {
            // `foreach` iterates copies: the old widgets as they were when the outer loop
            // started, the new widgets as they were when each middle iteration started.
            for (old_sidebar, old_widgets) in old.clone() {
                let old_widgets = pairs(&old_widgets);
                for new_sidebar in new.keys().cloned().collect::<Vec<_>>() {
                    let new_widgets = pairs(new.get(&new_sidebar).unwrap_or(&Value::Null));
                    for (key, widget_id) in &old_widgets {
                        if let Some((active_key, _)) = new_widgets.iter().find(|(_, w)| w == widget_id) {
                            if new_sidebar == "wp_inactive_widgets" {
                                let mut nw = to_map(&new["wp_inactive_widgets"]);
                                nw.shift_remove(active_key);
                                new.insert("wp_inactive_widgets".into(), from_pairs(nw.into_iter().collect()));
                            } else {
                                let mut ow = to_map(old.get(&old_sidebar).unwrap_or(&Value::Null));
                                ow.shift_remove(key);
                                old.insert(old_sidebar.clone(), from_pairs(ow.into_iter().collect()));
                            }
                        }
                    }
                }
            }
        }
        // Restore widget settings from when theme was previously active (array_merge).
        for (k, v) in old {
            if rf_core::php::is_numeric(&k) && !k.contains(['.', 'e', 'E', ' ']) {
                let n = new.len();
                new.insert(n.to_string(), v);
            } else {
                new.insert(k, v);
            }
        }
    }
    Value::Object(new)
}

/// `false !== stripos( $haystack, $needle )` (an empty needle matches).
pub(crate) fn stripos(haystack: &str, needle: &str) -> bool {
    needle.is_empty() || haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// `_wp_remove_unregistered_widgets( $sidebars_widgets, $allowed_widget_ids )`.
pub fn _wp_remove_unregistered_widgets(ctx: &Ctx, sidebars_widgets: &Value, allowed: &[String]) -> Value {
    let allowed: Vec<String> = if allowed.is_empty() { state::with(ctx, |st| st.registered_widgets.keys().cloned().collect()) } else { allowed.to_vec() };
    let mut m = to_map(sidebars_widgets);
    for (_, widgets) in m.iter_mut() {
        if matches!(widgets, Value::Array(_) | Value::Object(_)) {
            let kept: Vec<(String, Value)> = pairs(widgets).into_iter().filter(|(_, w)| allowed.contains(&s(w))).collect();
            *widgets = from_pairs(kept);
        }
    }
    Value::Object(m)
}

/// `wp_widgets_init()` (on `init` @1): registers the core widget classes and fires
/// `widgets_init`.
pub fn wp_widgets_init(ctx: &Ctx) {
    if !rf_schema::upgrade::is_blog_installed(ctx).unwrap_or(false) {
        return;
    }
    for class in ["WP_Widget_Pages", "WP_Widget_Calendar", "WP_Widget_Archives"] {
        register_widget(ctx, class);
    }
    if truthy(&get_option(ctx, "link_manager_enabled")) {
        register_widget(ctx, "WP_Widget_Links");
    }
    for class in [
        "WP_Widget_Media_Audio",
        "WP_Widget_Media_Image",
        "WP_Widget_Media_Gallery",
        "WP_Widget_Media_Video",
        "WP_Widget_Meta",
        "WP_Widget_Search",
        "WP_Widget_Text",
        "WP_Widget_Categories",
        "WP_Widget_Recent_Posts",
        "WP_Widget_Recent_Comments",
        "WP_Widget_RSS",
        "WP_Widget_Tag_Cloud",
        "WP_Nav_Menu_Widget",
        "WP_Widget_Custom_HTML",
        "WP_Widget_Block",
    ] {
        register_widget(ctx, class);
    }
    do_action(ctx, "widgets_init", &[]);
}

/// `wp_use_widgets_block_editor()`.
pub fn wp_use_widgets_block_editor(ctx: &Ctx) -> bool {
    let support = rf_theme::get_theme_support(ctx, "widgets-block-editor");
    truthy(&apply_filters(ctx, "use_widgets_block_editor", support, &[]))
}

/// `wp_parse_widget_id( $id )`: `(id_base, number)`.
pub fn wp_parse_widget_id(id: &str) -> (String, Option<i64>) {
    // PCRE `/^(.+)-(\d+)$/`: `.` stops at newlines, `$` also matches before a final newline.
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"\A(.+)-(\d+)\n?\z").unwrap());
    match RE.captures(id) {
        Some(c) => (c[1].to_string(), Some(rf_core::php::intval(&c[2]))),
        None => (id.to_string(), None),
    }
}

/// `wp_find_widgets_sidebar( $widget_id )`.
pub fn wp_find_widgets_sidebar(ctx: &Ctx, widget_id: &str) -> Option<String> {
    for (sidebar_id, widget_ids) in pairs(&wp_get_sidebars_widgets(ctx)) {
        for maybe in values(&widget_ids) {
            if s(&maybe) == widget_id && matches!(maybe, Value::String(_)) {
                return Some(sidebar_id);
            }
        }
    }
    None
}

/// `wp_assign_widget_to_sidebar( $widget_id, $sidebar_id )` (`''` sidebar = remove).
pub fn wp_assign_widget_to_sidebar(ctx: &Ctx, widget_id: &str, sidebar_id: &str) {
    let sidebars = wp_get_sidebars_widgets(ctx);
    let mut m = to_map(&sidebars);
    for (maybe_sidebar_id, widgets) in m.clone() {
        if maybe_sidebar_id == sidebar_id {
            continue;
        }
        // Only the first occurrence per sidebar is removed (`continue 2`).
        let mut list = pairs(&widgets);
        if let Some(pos) = list.iter().position(|(_, maybe)| matches!(maybe, Value::String(x) if x == widget_id)) {
            list.remove(pos);
            m.insert(maybe_sidebar_id, from_pairs(list));
        }
    }
    if !sidebar_id.is_empty() {
        let mut list = to_map(m.get(sidebar_id).unwrap_or(&Value::Null));
        let next = list.keys().filter_map(|k| k.parse::<i64>().ok()).max().map(|n| n + 1).unwrap_or(0);
        list.insert(next.to_string(), json!(widget_id));
        m.insert(sidebar_id.to_string(), from_pairs(list.into_iter().collect()));
    }
    wp_set_sidebars_widgets(ctx, Value::Object(m));
}

/// `wp_render_widget( $widget_id, $sidebar_id )`.
pub fn wp_render_widget(ctx: &Ctx, widget_id: &str, sidebar_id: Option<&str>) -> String {
    let Some(w) = registered_widget(ctx, widget_id) else { return String::new() };
    let sidebar_id = sidebar_id.unwrap_or("");
    let sidebar = match state::with(ctx, |st| st.registered_sidebars.get(sidebar_id).cloned()) {
        Some(sb) => sb,
        None if sidebar_id == "wp_inactive_widgets" => Map::new(),
        None => return String::new(),
    };
    let params = widget_params(&sidebar, widget_id, &w, widget_id);
    let params = values(&apply_filters(ctx, "dynamic_sidebar_params", Value::Array(params), &[]));
    ctx.ob_start();
    do_action(ctx, "dynamic_sidebar", &[w.to_value()]);
    w.callback.call(ctx, &params, &json!({}));
    ctx.ob_get_clean().unwrap_or_default()
}

/// `wp_render_widget_control( $id )` (`None` = null).
pub fn wp_render_widget_control(ctx: &Ctx, id: &str) -> Option<String> {
    let c = registered_widget_control(ctx, id)?;
    let params = c.params();
    ctx.ob_start();
    c.callback.call(ctx, &params, &json!({}));
    Some(ctx.ob_get_clean().unwrap_or_default())
}

/// Run the update callback registered for `id_base` with `post` as `$_POST` (what
/// `wp_ajax_save_widget()`, `WP_Customize_Widgets` and the REST widgets controller do).
/// Returns `false` when no update callback is registered.
pub fn call_widget_update(ctx: &Ctx, id_base: &str, post: &Value) -> bool {
    let Some(u) = registered_widget_update(ctx, id_base) else { return false };
    let params = u.params();
    ctx.ob_start();
    u.callback.call(ctx, &params, post);
    ctx.ob_end_clean();
    true
}

/// `wp_check_widget_editor_deps()` (on `admin_head`).
pub fn wp_check_widget_editor_deps(ctx: &Ctx) {
    let enqueued = |h: &str| rf_assets::scripts::wp_script_is(ctx, h, "enqueued");
    if enqueued("wp-edit-widgets") || enqueued("wp-customize-widgets") {
        if enqueued("wp-editor") {
            let msg = util::sprintf(&__(ctx, "\"%1$s\" script should not be enqueued together with the new widgets editor (%2$s or %3$s)."), &["wp-editor", "wp-edit-widgets", "wp-customize-widgets"]);
            _doing_it_wrong(ctx, "wp_enqueue_script()", &msg, "5.8.0");
        }
        if rf_assets::styles::wp_style_is(ctx, "wp-edit-post", "enqueued") {
            let msg = util::sprintf(&__(ctx, "\"%1$s\" style should not be enqueued together with the new widgets editor (%2$s or %3$s)."), &["wp-edit-post", "wp-edit-widgets", "wp-customize-widgets"]);
            _doing_it_wrong(ctx, "wp_enqueue_style()", &msg, "5.8.0");
        }
    }
}

/// `_wp_block_theme_register_classic_sidebars()` (on `widgets_init` @1).
pub fn _wp_block_theme_register_classic_sidebars(ctx: &Ctx) {
    if !rf_theme::wp_is_block_theme(ctx) {
        return;
    }
    let classic = rf_theme::get_theme_mod(ctx, "wp_classic_sidebars", Value::Bool(false));
    if !truthy(&classic) {
        return;
    }
    for sidebar in values(&classic) {
        let id = s(get(&sidebar, "id"));
        set_registered_sidebar(ctx, &id, to_map(&sidebar));
    }
}

/// A registered sidebar widget's object callback widget (`$callback[0]`), if any.
pub fn widget_object_of(ctx: &Ctx, widget_id: &str) -> Option<Rc<crate::widget::WpWidget>> {
    registered_widget(ctx, widget_id).and_then(|w| w.callback.widget().cloned())
}
