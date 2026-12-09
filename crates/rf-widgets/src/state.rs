//! Per-request widget globals.

use crate::widget::WpWidget;
use indexmap::IndexMap;
use rf_core::{Ctx, Map, Value, json};
use std::rc::Rc;
use std::sync::Arc;

/// A plain (non-`WP_Widget`) widget callback: receives the callback parameters
/// (`call_user_func_array( $callback, $params )`) and may return a value.
pub type WidgetFn = Arc<dyn Fn(&Ctx, &[Value]) -> Value + Send + Sync>;

/// A registered widget / control / update callback.
#[derive(Clone)]
pub enum WidgetCallback {
    /// `array( $widget, 'display_callback' )`.
    Display(Rc<WpWidget>),
    /// `array( $widget, 'update_callback' )`.
    Update(Rc<WpWidget>),
    /// `array( $widget, 'form_callback' )`.
    Form(Rc<WpWidget>),
    /// A named function (`wp_register_sidebar_widget( $id, $name, 'my_func' )`).
    Func { name: String, f: WidgetFn },
}

impl WidgetCallback {
    /// The widget object behind an object callback (`$callback[0] instanceof WP_Widget`).
    pub fn widget(&self) -> Option<&Rc<WpWidget>> {
        match self {
            WidgetCallback::Display(w) | WidgetCallback::Update(w) | WidgetCallback::Form(w) => Some(w),
            WidgetCallback::Func { .. } => None,
        }
    }

    /// The callback as a PHP-like value (`array( $obj, 'method' )` or the function name).
    pub fn to_value(&self) -> Value {
        match self {
            WidgetCallback::Display(w) => json!([w.to_value(), "display_callback"]),
            WidgetCallback::Update(w) => json!([w.to_value(), "update_callback"]),
            WidgetCallback::Form(w) => json!([w.to_value(), "form_callback"]),
            WidgetCallback::Func { name, .. } => json!(name),
        }
    }

    /// Whether two callbacks are the same callable (`===`).
    pub fn same(&self, other: &WidgetCallback) -> bool {
        match (self, other) {
            (WidgetCallback::Display(a), WidgetCallback::Display(b))
            | (WidgetCallback::Update(a), WidgetCallback::Update(b))
            | (WidgetCallback::Form(a), WidgetCallback::Form(b)) => Rc::ptr_eq(a, b),
            (WidgetCallback::Func { name: a, .. }, WidgetCallback::Func { name: b, .. }) => a == b,
            _ => false,
        }
    }

    /// `call_user_func_array( $callback, $params )`. `post` stands in for `$_POST` (update
    /// callbacks). Returns the callback's return value (form callbacks: `'noform'`/null).
    pub fn call(&self, ctx: &Ctx, params: &[Value], post: &Value) -> Value {
        match self {
            WidgetCallback::Display(w) => {
                let args = params.first().cloned().unwrap_or(json!([]));
                let wargs = params.get(1).cloned().unwrap_or(json!(1));
                crate::widget::display_callback(ctx, w, &args, &wargs);
                Value::Null
            }
            WidgetCallback::Update(w) => {
                crate::widget::update_callback(ctx, w, post);
                Value::Null
            }
            WidgetCallback::Form(w) => {
                let wargs = params.first().cloned().unwrap_or(json!(1));
                crate::widget::form_callback(ctx, w, &wargs)
            }
            WidgetCallback::Func { f, .. } => f(ctx, params),
        }
    }
}

/// An entry of `$wp_registered_widgets` / `$wp_registered_widget_controls` /
/// `$wp_registered_widget_updates`: the PHP array without its `callback` (kept typed in
/// [`RegisteredWidget::callback`]; `data['callback']` holds its value form).
#[derive(Clone)]
pub struct RegisteredWidget {
    pub data: Map<String, Value>,
    pub callback: WidgetCallback,
}

impl RegisteredWidget {
    /// `$entry['params']` as a list.
    pub fn params(&self) -> Vec<Value> {
        crate::util::values(self.data.get("params").unwrap_or(&Value::Null))
    }

    /// The PHP array (with the callback in value form).
    pub fn to_value(&self) -> Value {
        Value::Object(self.data.clone())
    }

    /// `$entry[$key]` as a string.
    pub fn get_s(&self, key: &str) -> String {
        crate::util::s(self.data.get(key).unwrap_or(&Value::Null))
    }
}

/// The widget globals of one request.
#[derive(Default)]
pub struct WidgetsState {
    /// `$wp_registered_sidebars`.
    pub registered_sidebars: IndexMap<String, Map<String, Value>>,
    /// `$wp_registered_widgets`.
    pub registered_widgets: IndexMap<String, RegisteredWidget>,
    /// `$wp_registered_widget_controls`.
    pub registered_widget_controls: IndexMap<String, RegisteredWidget>,
    /// `$wp_registered_widget_updates`.
    pub registered_widget_updates: IndexMap<String, RegisteredWidget>,
    /// `$wp_widget_factory->widgets`.
    pub factory: IndexMap<String, Rc<WpWidget>>,
    /// Counter for `spl_object_id:` factory keys.
    pub instance_seq: u64,
    /// `$_wp_sidebars_widgets` (null / empty = not loaded).
    pub wp_sidebars_widgets: Value,
    /// The `$sidebars_widgets` global.
    pub sidebars_widgets: Value,
    /// `$_sidebar_being_rendered` (core/widget-group).
    pub sidebar_being_rendered: Option<String>,
    /// `WP_Widget_Calendar::$instance`.
    pub calendar_instance: u64,
    /// `static $first_dropdown` of `WP_Widget_Categories::widget()` (true = consumed).
    pub categories_first_dropdown_used: bool,
    /// `static $first_instance` of `WP_Widget_Recent_Comments::widget()` (true = consumed).
    pub recent_comments_first_used: bool,
    /// `$_wp_registered_nav_menus` (nav-menu.php).
    pub registered_nav_menus: Option<Map<String, Value>>,
    /// `static $menu_id_slugs` of `wp_nav_menu()`.
    pub menu_id_slugs: Vec<String>,
    /// `static $_used_ids` of `_nav_menu_item_id_use_once()`.
    pub nav_menu_used_ids: Vec<String>,
    /// `$wp_registered_widgets[ $id ]['_callback']` saved by
    /// `wp_list_widget_controls_dynamic_sidebar()` (admin widget controls).
    pub saved_callbacks: IndexMap<String, WidgetCallback>,
    /// `static $i` of `wp_list_widget_controls_dynamic_sidebar()`.
    pub widget_controls_i: u64,
}

fn state(ctx: &Ctx) -> Rc<std::cell::RefCell<WidgetsState>> {
    ctx.st::<WidgetsState>()
}

/// Read the request's widget state (do not call hooks inside `f`).
pub fn with<R>(ctx: &Ctx, f: impl FnOnce(&WidgetsState) -> R) -> R {
    let st = state(ctx);
    let b = st.borrow();
    f(&b)
}

/// Mutate the request's widget state (do not call hooks inside `f`).
pub fn with_mut<R>(ctx: &Ctx, f: impl FnOnce(&mut WidgetsState) -> R) -> R {
    let st = state(ctx);
    let mut b = st.borrow_mut();
    f(&mut b)
}
