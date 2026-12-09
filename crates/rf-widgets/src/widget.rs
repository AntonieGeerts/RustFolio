//! `WP_Widget` (class-wp-widget.php), `WP_Widget_Factory` (class-wp-widget-factory.php)
//! and the per-request widget globals (`$wp_registered_sidebars`, `$wp_registered_widgets`,
//! `$wp_registered_widget_controls`, `$wp_registered_widget_updates`,
//! `$_wp_sidebars_widgets`, `$sidebars_widgets`, `$wp_widget_factory`).
//!
//! A widget class is a [`WidgetImpl`] (the overridable `widget()` / `update()` / `form()`
//! methods) plus the [`WpWidget`] base object holding the `WP_Widget` properties. Classes
//! are registered at boot by name in [`WidgetClassRegistry`] ([`register_widget_class`]);
//! `register_widget( 'Class_Name' )` instantiates them per request.

use crate::util::{get, s, to_map};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::options::{delete_option, get_option, get_option_or, update_option};
use rf_core::php::{is_numeric, truthy};
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The overridable methods of a `WP_Widget` subclass.
pub trait WidgetImpl: Send + Sync {
    /// `widget( $args, $instance )` — echoes the widget (`ctx.echo`).
    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value);

    /// `update( $new_instance, $old_instance )` — the instance to save (`false` = do not save).
    fn update(&self, _ctx: &Ctx, _w: &WpWidget, new_instance: &Value, _old_instance: &Value) -> Value {
        new_instance.clone()
    }

    /// `form( $instance )` — echoes the settings form; returns `'noform'` when there is none
    /// (the base class), otherwise `null`.
    fn form(&self, ctx: &Ctx, _w: &WpWidget, _instance: &Value) -> Value {
        ctx.echo(&format!("<p class=\"no-options-widget\">{}</p>", crate::util::__(ctx, "There are no options for this widget.")));
        Value::String("noform".into())
    }

    /// Extra work of an overridden `_register_one()` that runs once per object (the
    /// `if ( $this->registered ) return; $this->registered = true; ...` part of the text,
    /// custom HTML and media widgets).
    fn register_once(&self, _ctx: &Ctx, _w: &Rc<WpWidget>) {}

    /// Widget-specific data exposed to Rust callers (e.g. the media widgets' instance schema).
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }
}

/// A `WP_Widget` object.
pub struct WpWidget {
    /// The PHP class name (`WP_Widget_Pages` ...), the factory key.
    pub class: String,
    pub id_base: String,
    pub name: String,
    pub option_name: String,
    pub alt_option_name: Option<String>,
    pub widget_options: Map<String, Value>,
    pub control_options: Map<String, Value>,
    number: RefCell<Value>,
    id: RefCell<Value>,
    updated: Cell<bool>,
    registered: Cell<bool>,
    pub imp: Arc<dyn WidgetImpl>,
}

impl WpWidget {
    /// `WP_Widget::__construct( $id_base, $name, $widget_options, $control_options )`.
    pub fn new(class: &str, id_base: &str, name: &str, widget_options: Value, control_options: Value, imp: Arc<dyn WidgetImpl>) -> WpWidget {
        let id_base = if !id_base.is_empty() {
            id_base.to_lowercase()
        } else {
            static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(wp_)?widget_").unwrap());
            RE.replace_all(&class.to_lowercase(), "").into_owned()
        };
        let option_name = format!("widget_{id_base}");
        let widget_options = crate::util::parse_args(&widget_options, &json!({"classname": option_name.replace('\\', "_"), "customize_selective_refresh": false}));
        let control_options = crate::util::parse_args(&control_options, &json!({"id_base": id_base}));
        WpWidget {
            class: class.to_string(),
            id_base,
            name: name.to_string(),
            option_name,
            alt_option_name: None,
            widget_options,
            control_options,
            number: RefCell::new(Value::Bool(false)),
            id: RefCell::new(Value::Bool(false)),
            updated: Cell::new(false),
            registered: Cell::new(false),
            imp,
        }
    }

    /// Set `$this->alt_option_name`.
    pub fn with_alt_option_name(mut self, name: &str) -> Self {
        self.alt_option_name = Some(name.to_string());
        self
    }

    /// `$this->number`.
    pub fn number(&self) -> Value {
        self.number.borrow().clone()
    }

    /// `$this->number` as a PHP string.
    pub fn number_s(&self) -> String {
        s(&self.number.borrow())
    }

    /// `$this->id`.
    pub fn id(&self) -> Value {
        self.id.borrow().clone()
    }

    /// `$this->id` as a PHP string.
    pub fn id_s(&self) -> String {
        s(&self.id.borrow())
    }

    /// `$this->updated`.
    pub fn updated(&self) -> bool {
        self.updated.get()
    }

    /// `$this->updated = $updated` (the REST widgets controller resets it).
    pub fn set_updated(&self, updated: bool) {
        self.updated.set(updated);
    }

    /// `_set( $number )`.
    pub fn _set(&self, number: Value) {
        *self.id.borrow_mut() = Value::String(format!("{}-{}", self.id_base, s(&number)));
        *self.number.borrow_mut() = number;
    }

    /// `get_field_name( $field_name )`.
    pub fn get_field_name(&self, field_name: &str) -> String {
        let field = match field_name.find('[') {
            Some(pos) => format!("[{}][{}", &field_name[..pos], &field_name[pos + 1..]),
            None => format!("[{field_name}]"),
        };
        format!("widget-{}[{}]{}", self.id_base, self.number_s(), field)
    }

    /// `get_field_id( $field_name )`.
    pub fn get_field_id(&self, field_name: &str) -> String {
        let f = field_name.replace("[]", "").replace('[', "-").replace(']', "");
        let f = f.trim_matches('-');
        format!("widget-{}-{}-{}", self.id_base, self.number_s(), f)
    }

    /// `is_preview()` — `$wp_customize->is_preview()`.
    pub fn is_preview(&self, ctx: &Ctx) -> bool {
        crate::slots::is_customize_preview(ctx)
    }

    /// The object as a PHP-like value (for hooks receiving `$this`).
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("__widget_class".into(), json!(self.class));
        m.insert("id_base".into(), json!(self.id_base));
        m.insert("name".into(), json!(self.name));
        m.insert("option_name".into(), json!(self.option_name));
        m.insert("alt_option_name".into(), self.alt_option_name.as_ref().map(|v| json!(v)).unwrap_or(Value::Null));
        m.insert("widget_options".into(), Value::Object(self.widget_options.clone()));
        m.insert("control_options".into(), Value::Object(self.control_options.clone()));
        m.insert("number".into(), self.number());
        m.insert("id".into(), self.id());
        m.insert("updated".into(), json!(self.updated.get()));
        Value::Object(m)
    }

    /// `get_settings()`: the stored instances keyed by number (`_multiwidget` / `__i__`
    /// removed). Creates the option (autoloaded) when it does not exist yet, converts the
    /// old single-widget format.
    pub fn get_settings(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut settings = get_option(ctx, &self.option_name);
        if settings == Value::Bool(false) {
            settings = json!([]);
            if let Some(alt) = &self.alt_option_name {
                settings = get_option_or(ctx, alt, json!([]));
                let _ = delete_option(ctx, alt);
            }
            self.save_settings(ctx, to_map(&settings));
        }
        let mut map = match &settings {
            Value::Array(_) | Value::Object(_) => to_map(&settings),
            _ => Map::new(),
        };
        if !map.is_empty() && !map.contains_key("_multiwidget") {
            map = crate::api::wp_convert_widget_settings(ctx, &self.id_base, &self.option_name, map);
        }
        map.shift_remove("_multiwidget");
        map.shift_remove("__i__");
        map
    }

    /// `save_settings( $settings )`.
    pub fn save_settings(&self, ctx: &Ctx, mut settings: Map<String, Value>) {
        settings.insert("_multiwidget".into(), json!(1));
        let _ = update_option(ctx, &self.option_name, crate::util::map_to_php(settings), None);
    }
}

/// Run `$widget->widget( $args, $instance )`.
pub fn call_widget(ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
    w.imp.widget(ctx, w, args, instance);
}

/// `display_callback( $args, $widget_args )`.
pub fn display_callback(ctx: &Ctx, w: &Rc<WpWidget>, args: &Value, widget_args: &Value) {
    let widget_args = if is_numeric_value(widget_args) { json!({"number": widget_args}) } else { widget_args.clone() };
    let widget_args = crate::util::parse_args(&widget_args, &json!({"number": -1}));
    w._set(widget_args.get("number").cloned().unwrap_or(json!(-1)));
    let instances = w.get_settings(ctx);
    let Some(instance) = instances.get(&w.number_s()).filter(|v| !v.is_null()).cloned() else { return };
    let instance = apply_filters(ctx, "widget_display_callback", instance, &[w.to_value(), args.clone()]);
    if instance == Value::Bool(false) {
        return;
    }
    let args = to_map(args);
    w.imp.widget(ctx, w, &args, &instance);
}

/// A PHP array key as the value `foreach`/`array_keys()` yields: canonical decimal integer
/// strings are int keys, anything else (`"1.5"`, `"01"`) stays a string.
fn php_key_value(k: &str) -> Value {
    match k.parse::<i64>() {
        Ok(n) if n.to_string() == k => json!(n),
        _ => json!(k),
    }
}

fn is_numeric_value(v: &Value) -> bool {
    match v {
        Value::Number(_) => true,
        Value::String(x) => is_numeric(x),
        _ => false,
    }
}

/// `update_callback()` with the request data `post` standing in for `$_POST`.
pub fn update_callback(ctx: &Ctx, w: &Rc<WpWidget>, post: &Value) {
    let mut all_instances = w.get_settings(ctx);
    if w.updated.get() {
        return;
    }
    if truthy(get(post, "delete_widget")) {
        let del_id = get(post, "the-widget-id");
        if del_id.is_null() {
            return;
        }
        let del_id = s(del_id);
        let number = crate::state::with(ctx, |st| st.registered_widgets.get(&del_id).and_then(|rw| rw.data.get("params").cloned()));
        if let Some(params) = number {
            let n = get(get(&params, "0"), "number");
            if !n.is_null() && format!("{}-{}", w.id_base, s(n)) == del_id {
                all_instances.shift_remove(&s(n));
            }
        }
    } else {
        let key = format!("widget-{}", w.id_base);
        let settings: Map<String, Value> = match get(post, &key) {
            v @ (Value::Object(_) | Value::Array(_)) => to_map(v),
            _ => {
                if !get(post, "id_base").is_null() && s(get(post, "id_base")) == w.id_base {
                    let num = if truthy(get(post, "multi_number")) {
                        crate::util::get_i(post, "multi_number")
                    } else {
                        crate::util::get_i(post, "widget_number")
                    };
                    let mut m = Map::new();
                    m.insert(num.to_string(), json!([]));
                    m
                } else {
                    return;
                }
            }
        };
        // `foreach ( $settings as ... ) { ...; break; }` — only the first instance runs.
        if let Some((number, new_instance)) = settings.into_iter().next() {
            let new_instance = rf_formatting::text::stripslashes_deep(&new_instance);
            w._set(php_key_value(&number));
            let old_instance = all_instances.get(&number).filter(|v| !v.is_null()).cloned().unwrap_or(json!([]));
            let instance = w.imp.update(ctx, w, &new_instance, &old_instance);
            let instance = apply_filters(ctx, "widget_update_callback", instance, &[new_instance, old_instance, w.to_value()]);
            if instance != Value::Bool(false) {
                all_instances.insert(number, instance);
            }
        }
    }
    w.save_settings(ctx, all_instances);
    w.updated.set(true);
}

/// `form_callback( $widget_args )` — echoes the form, returns `form()`'s return value
/// (`'noform'` or `null`).
pub fn form_callback(ctx: &Ctx, w: &Rc<WpWidget>, widget_args: &Value) -> Value {
    let widget_args = if is_numeric_value(widget_args) { json!({"number": widget_args}) } else { widget_args.clone() };
    let widget_args = crate::util::parse_args(&widget_args, &json!({"number": -1}));
    let all_instances = w.get_settings(ctx);
    let number = widget_args.get("number").cloned().unwrap_or(json!(-1));
    let instance = if number == json!(-1) {
        w._set(json!("__i__"));
        json!([])
    } else {
        w._set(number.clone());
        all_instances.get(&s(&number)).cloned().unwrap_or(Value::Null)
    };
    let instance = apply_filters(ctx, "widget_form_callback", instance, &[w.to_value()]);
    let mut ret = Value::Null;
    if instance != Value::Bool(false) {
        ret = w.imp.form(ctx, w, &instance);
        // do_action_ref_array( 'in_widget_form', array( &$this, &$return, $instance ) ):
        // Rust callbacks cannot replace `$return` by reference.
        do_action(ctx, "in_widget_form", &[w.to_value(), ret.clone(), instance]);
    }
    ret
}

/// `_register()`: registers one sidebar widget per stored instance (or a generic one).
pub fn _register(ctx: &Ctx, w: &Rc<WpWidget>) {
    let settings = w.get_settings(ctx);
    let mut empty = true;
    for number in settings.keys() {
        if is_numeric(number) {
            let n = php_key_value(number);
            w._set(n.clone());
            _register_one(ctx, w, n);
            empty = false;
        }
    }
    if empty {
        w._set(json!(1));
        _register_one(ctx, w, json!(-1));
    }
}

/// `_register_one( $number )` (+ the subclass's once-only registrations).
pub fn _register_one(ctx: &Ctx, w: &Rc<WpWidget>, number: Value) {
    crate::api::wp_register_sidebar_widget(
        ctx,
        &w.id_s(),
        &w.name,
        crate::state::WidgetCallback::Display(w.clone()),
        &Value::Object(w.widget_options.clone()),
        vec![json!({"number": number})],
    );
    crate::api::_register_widget_update_callback(
        ctx,
        &w.id_base,
        crate::state::WidgetCallback::Update(w.clone()),
        &Value::Object(w.control_options.clone()),
        vec![json!({"number": -1})],
    );
    crate::api::_register_widget_form_callback(
        ctx,
        &w.id_s(),
        &w.name,
        crate::state::WidgetCallback::Form(w.clone()),
        &Value::Object(w.control_options.clone()),
        vec![json!({"number": number})],
    );
    if !w.registered.get() {
        w.registered.set(true);
        w.imp.register_once(ctx, w);
    }
}

// ---------------------------------------------------------------------------------------
// Widget classes and the factory
// ---------------------------------------------------------------------------------------

/// Builds a widget object (`new $class()`).
pub type WidgetConstructor = Arc<dyn Fn(&Ctx) -> WpWidget + Send + Sync>;

/// Boot registry of widget classes (`class name => constructor`), the Rust stand-in for
/// PHP classes extending `WP_Widget`. The core classes are added by [`crate::register`].
#[derive(Default, Clone)]
pub struct WidgetClassRegistry {
    pub classes: IndexMap<String, WidgetConstructor>,
}

/// Register a widget class at boot so `register_widget( $class )` can instantiate it.
pub fn register_widget_class(b: &mut AppBuilder, class: &str, ctor: WidgetConstructor) {
    b.registry::<WidgetClassRegistry>().classes.insert(class.to_string(), ctor);
}

/// `$wp_widget_factory->register( $widget )` for a class name. Unknown classes are ignored
/// (PHP would fatal on `new $widget()`).
pub fn factory_register(ctx: &Ctx, class: &str) {
    let ctor = ctx.reg::<WidgetClassRegistry>().and_then(|r| r.classes.get(class).cloned());
    let Some(ctor) = ctor else {
        tracing::warn!("register_widget(): unknown widget class {class}");
        return;
    };
    let w = Rc::new(ctor(ctx));
    crate::state::with_mut(ctx, |st| {
        st.factory.insert(class.to_string(), w);
    });
}

/// `$wp_widget_factory->register( $widget )` for a widget object (key
/// `spl_object_id:<n>`).
pub fn factory_register_instance(ctx: &Ctx, w: WpWidget) -> String {
    crate::state::with_mut(ctx, |st| {
        st.instance_seq += 1;
        let key = format!("spl_object_id:{}", st.instance_seq);
        st.factory.insert(key.clone(), Rc::new(w));
        key
    })
}

/// `$wp_widget_factory->unregister( $widget )` (class name or `spl_object_id:` key).
pub fn factory_unregister(ctx: &Ctx, key: &str) {
    crate::state::with_mut(ctx, |st| {
        st.factory.shift_remove(key);
    });
}

/// `WP_Widget_Factory::_register_widgets()` (on `widgets_init` @100).
pub fn _register_widgets(ctx: &Ctx) {
    let (keys, registered): (Vec<String>, Vec<String>) = crate::state::with(ctx, |st| {
        (st.factory.keys().cloned().collect(), st.registered_widgets.keys().map(|k| crate::api::_get_widget_id_base(k)).collect())
    });
    for key in keys {
        let Some(w) = crate::state::with(ctx, |st| st.factory.get(&key).cloned()) else { continue };
        if registered.contains(&w.id_base) {
            crate::state::with_mut(ctx, |st| {
                st.factory.shift_remove(&key);
            });
            continue;
        }
        _register(ctx, &w);
    }
}

/// `$wp_widget_factory->get_widget_object( $id_base )`.
pub fn get_widget_object(ctx: &Ctx, id_base: &str) -> Option<Rc<WpWidget>> {
    crate::state::with(ctx, |st| st.factory.values().find(|w| w.id_base == id_base).cloned())
}

/// `$wp_widget_factory->get_widget_key( $id_base )` (`''` when not found).
pub fn get_widget_key(ctx: &Ctx, id_base: &str) -> String {
    crate::state::with(ctx, |st| st.factory.iter().find(|(_, w)| w.id_base == id_base).map(|(k, _)| k.clone()).unwrap_or_default())
}

/// `$wp_widget_factory->widgets` (key → object).
pub fn factory_widgets(ctx: &Ctx) -> Vec<(String, Rc<WpWidget>)> {
    crate::state::with(ctx, |st| st.factory.iter().map(|(k, w)| (k.clone(), w.clone())).collect())
}

/// Fire an action with a widget object argument (helper for hooks receiving `$this`).
pub fn do_widget_action(ctx: &Ctx, tag: &str, w: &WpWidget) {
    do_action(ctx, tag, &[w.to_value()]);
}
