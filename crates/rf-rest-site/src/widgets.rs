//! `WP_REST_Sidebars_Controller`, `WP_REST_Widget_Types_Controller` and
//! `WP_REST_Widgets_Controller`, plus the widgets slot ([`WidgetsBackend`]).
//!
//! The classic widgets runtime (`$wp_registered_sidebars`, `$wp_registered_widgets`,
//! `$wp_widget_factory`, `$wp_registered_widget_updates`) belongs to the wave-3 crate
//! rf-widgets, so the controllers talk to it through [`WidgetsSlot`]. The fallback
//! ([`PlainWidgets`]) is plain WordPress without a classic theme: no registered sidebars,
//! the 18 core widget types of `wp_widgets_init()` (metadata from their constructors),
//! instances from the `widget_{id_base}` options, `WP_Widget::update_callback()` /
//! `form_callback()`, and the `block` widget's `update()` / `form()` / `widget()`.
//! The other core widgets' own `update()` / `form()` / `widget()` are only available
//! through rf-widgets (the fallback uses `WP_Widget`'s base behaviour for them).

use crate::base::*;
use base64::Engine;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{serialize, to_php_string, truthy, unserialize};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{CREATABLE, DELETABLE, EDITABLE, READABLE, RestArg, RouteArgs};
use std::rc::Rc;
use std::sync::Arc;

/// A `WP_Widget` instance of `$wp_widget_factory`.
#[derive(Clone, Debug, Default)]
pub struct WidgetObject {
    /// `$id_base`.
    pub id_base: String,
    /// `$name`.
    pub name: String,
    /// PHP class name (`$wp_widget_factory->get_widget_key( $id_base )`).
    pub class: String,
    /// `$option_name`.
    pub option_name: String,
    /// `$widget_options` (`classname`, `description`, `show_instance_in_rest`, ...).
    pub widget_options: Map<String, Value>,
}

/// The classic widgets runtime used by the widget controllers. Every method maps to a
/// WordPress function or global; rf-widgets implements it 1:1 (see the crate docs).
pub trait WidgetsBackend: Send + Sync {
    /// `retrieve_widgets()`.
    fn retrieve_widgets(&self, ctx: &Ctx);
    /// `wp_get_sidebars_widgets()` (sidebar id => list of widget ids, no `array_version`).
    fn get_sidebars_widgets(&self, ctx: &Ctx) -> IndexMap<String, Vec<String>>;
    /// `wp_set_sidebars_widgets( $sidebars_widgets )`.
    fn set_sidebars_widgets(&self, ctx: &Ctx, sidebars: IndexMap<String, Vec<String>>);
    /// `$wp_registered_sidebars`.
    fn registered_sidebars(&self, ctx: &Ctx) -> IndexMap<String, Map<String, Value>>;
    /// `wp_sidebar_description( $id )`.
    fn sidebar_description(&self, ctx: &Ctx, id: &str) -> String {
        self.registered_sidebars(ctx)
            .get(id)
            .and_then(|s| s.get("description"))
            .map(|d| rf_formatting::escape::esc_html(ctx, &to_php_string(d)))
            .unwrap_or_default()
    }
    /// `$wp_registered_widgets` (without `callback`; `classname` as a string).
    fn registered_widgets(&self, ctx: &Ctx) -> IndexMap<String, Map<String, Value>>;
    /// `$wp_widget_factory->get_widget_object( $id_base )`.
    fn widget_object(&self, ctx: &Ctx, id_base: &str) -> Option<WidgetObject>;
    /// `isset( $wp_registered_widget_updates[ $id_base ] )`.
    fn has_update_callback(&self, ctx: &Ctx, id_base: &str) -> bool;
    /// `$widget_object->get_settings()`.
    fn get_settings(&self, ctx: &Ctx, id_base: &str) -> Map<String, Value>;
    /// `call_user_func_array( $wp_registered_widget_updates[ $id_base ]['callback'], ... )`
    /// with `$_POST` / `$_REQUEST` set to `post` (output discarded).
    fn call_update_callback(&self, ctx: &Ctx, id_base: &str, post: &Map<String, Value>);
    /// `$widget_object->_set( $number ); $widget_object->_register_one( $number );
    /// $widget_object->updated = false;`.
    fn register_one(&self, ctx: &Ctx, id_base: &str, number: i64);
    /// `$widget_object->updated = false`.
    fn reset_updated(&self, ctx: &Ctx, id_base: &str);
    /// `$widget_object->update( $new, $old )` + the `widget_update_callback` filter.
    fn update_instance(&self, ctx: &Ctx, id_base: &str, number: i64, new: &Value, old: &Value) -> Value;
    /// `get_widget_form()` of the widget types controller (the `widget_form_callback`
    /// filter, `form()`, `in_widget_form`) for `$widget_object->_set( $number )`.
    fn widget_form(&self, ctx: &Ctx, id_base: &str, number: i64, instance: &Value) -> String;
    /// `the_widget( $widget_key, $instance )` output.
    fn widget_preview(&self, ctx: &Ctx, id_base: &str, instance: &Value) -> String;
    /// `wp_render_widget( $widget_id, $sidebar_id )`.
    fn render_widget(&self, ctx: &Ctx, widget_id: &str, sidebar_id: &str) -> String;
    /// `wp_render_widget_control( $id )`.
    fn render_widget_control(&self, ctx: &Ctx, widget_id: &str) -> Option<String>;
    /// `render_legacy_widget_preview_iframe( $id_base, $instance )` of the widget types
    /// controller (a full HTML document with `wp_head()` / `wp_footer()`).
    fn legacy_widget_preview_iframe(&self, ctx: &Ctx, id_base: &str, instance: &Value) -> String;
}

/// Boot slot for the classic widgets runtime (`None` = [`PlainWidgets`]).
#[derive(Default, Clone)]
pub struct WidgetsSlot {
    pub backend: Option<Arc<dyn WidgetsBackend>>,
}

/// The configured widgets backend.
pub fn backend(ctx: &Ctx) -> Arc<dyn WidgetsBackend> {
    ctx.reg::<WidgetsSlot>()
        .and_then(|s| s.backend.clone())
        .unwrap_or_else(|| Arc::new(PlainWidgets))
}

// ---------------------------------------------------------------------------------------
// widgets.php helpers on top of the backend
// ---------------------------------------------------------------------------------------

/// `wp_parse_widget_id( $id )`.
pub fn wp_parse_widget_id(id: &str) -> (String, Option<i64>) {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(.+)-(\d+)$").expect("regex"));
    match RE.captures(id) {
        Some(c) => (c[1].to_string(), c[2].parse().ok()),
        None => (id.to_string(), None),
    }
}

/// `wp_get_sidebar( $id )`.
pub fn wp_get_sidebar(ctx: &Ctx, b: &dyn WidgetsBackend, id: &str) -> Option<Map<String, Value>> {
    if let Some(s) = b.registered_sidebars(ctx).into_values().find(|s| s.get("id").map(to_php_string).as_deref() == Some(id)) {
        return Some(s);
    }
    (id == "wp_inactive_widgets").then(|| obj(json!({"id": "wp_inactive_widgets", "name": t(ctx, "Inactive widgets")})))
}

/// `wp_find_widgets_sidebar( $widget_id )`.
pub fn wp_find_widgets_sidebar(ctx: &Ctx, b: &dyn WidgetsBackend, widget_id: &str) -> Option<String> {
    b.get_sidebars_widgets(ctx).into_iter().find(|(_, ws)| ws.iter().any(|w| w == widget_id)).map(|(k, _)| k)
}

/// `wp_assign_widget_to_sidebar( $widget_id, $sidebar_id )`.
pub fn wp_assign_widget_to_sidebar(ctx: &Ctx, b: &dyn WidgetsBackend, widget_id: &str, sidebar_id: &str) {
    let mut sidebars = b.get_sidebars_widgets(ctx);
    for (sid, ws) in sidebars.iter_mut() {
        if sid != sidebar_id
            && let Some(i) = ws.iter().position(|w| w == widget_id)
        {
            ws.remove(i);
        }
    }
    if !sidebar_id.is_empty() {
        sidebars.entry(sidebar_id.to_string()).or_default().push(widget_id.to_string());
    }
    b.set_sidebars_widgets(ctx, sidebars);
}

/// `next_widget_id_number( $id_base )` (wp-admin/includes/widgets.php).
pub fn next_widget_id_number(ctx: &Ctx, b: &dyn WidgetsBackend, id_base: &str) -> i64 {
    let re = regex::Regex::new(&format!("{}-([0-9]+)$", regex::escape(id_base))).expect("regex");
    let mut number = 1;
    for id in b.registered_widgets(ctx).keys() {
        if let Some(c) = re.captures(id) {
            number = number.max(c[1].parse::<i64>().unwrap_or(0));
        }
    }
    number + 1
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

fn unb64(s: &str) -> String {
    let bytes = base64::engine::general_purpose::STANDARD.decode(s.trim().as_bytes()).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn wp_hash(ctx: &Ctx, data: &str) -> String {
    rf_auth::salt::wp_hash(ctx, data, "auth")
}

/// `$instance` as stored, `(object) array()` when empty.
fn raw_instance(instance: &Value) -> Value {
    if truthy(instance) { instance.clone() } else { json!({}) }
}

fn manage_widgets_error(ctx: &Ctx) -> RfResult<bool> {
    err("rest_cannot_manage_widgets", t(ctx, "Sorry, you are not allowed to manage widgets on this site."), auth_code(ctx))
}

// ---------------------------------------------------------------------------------------
// Fallback backend
// ---------------------------------------------------------------------------------------

/// The core widgets registered by `wp_widgets_init()`: (id_base, class, name, description,
/// classname). Strings are the PHP source strings (run through `__()`).
const CORE_WIDGETS: &[(&str, &str, &str, &str, &str)] = &[
    ("pages", "WP_Widget_Pages", "Pages", "A list of your site&#8217;s Pages.", "widget_pages"),
    ("calendar", "WP_Widget_Calendar", "Calendar", "A calendar of your site\u{2019}s posts.", "widget_calendar"),
    ("archives", "WP_Widget_Archives", "Archives", "A monthly archive of your site&#8217;s Posts.", "widget_archive"),
    ("media_audio", "WP_Widget_Media_Audio", "Audio", "Displays an audio player.", "widget_media_audio"),
    ("media_image", "WP_Widget_Media_Image", "Image", "Displays an image.", "widget_media_image"),
    ("media_gallery", "WP_Widget_Media_Gallery", "Gallery", "Displays an image gallery.", "widget_media_gallery"),
    ("media_video", "WP_Widget_Media_Video", "Video", "Displays a video from the media library or from YouTube, Vimeo, or another provider.", "widget_media_video"),
    ("meta", "WP_Widget_Meta", "Meta", "Login, RSS, &amp; WordPress.org links.", "widget_meta"),
    ("search", "WP_Widget_Search", "Search", "A search form for your site.", "widget_search"),
    ("text", "WP_Widget_Text", "Text", "Arbitrary text.", "widget_text"),
    ("categories", "WP_Widget_Categories", "Categories", "A list or dropdown of categories.", "widget_categories"),
    ("recent-posts", "WP_Widget_Recent_Posts", "Recent Posts", "Your site&#8217;s most recent Posts.", "widget_recent_entries"),
    ("recent-comments", "WP_Widget_Recent_Comments", "Recent Comments", "Your site&#8217;s most recent comments.", "widget_recent_comments"),
    ("rss", "WP_Widget_RSS", "RSS", "Entries from any RSS or Atom feed.", "widget_rss"),
    ("tag_cloud", "WP_Widget_Tag_Cloud", "Tag Cloud", "A cloud of your most used tags.", "widget_tag_cloud"),
    ("nav_menu", "WP_Nav_Menu_Widget", "Navigation Menu", "Add a navigation menu to your sidebar.", "widget_nav_menu"),
    ("custom_html", "WP_Widget_Custom_HTML", "Custom HTML", "Arbitrary HTML code.", "widget_custom_html"),
    ("block", "WP_Widget_Block", "Block", "A widget containing a block.", "widget_block"),
];

/// Request state of the fallback: `$_wp_sidebars_widgets` and `WP_Widget::$updated`.
#[derive(Default)]
struct PlainState {
    /// `global $sidebars_widgets` (set by `wp_get_sidebars_widgets()` and
    /// `retrieve_widgets()`, not by `wp_set_sidebars_widgets()`).
    sidebars_widgets: Option<IndexMap<String, Vec<String>>>,
    /// `global $_wp_sidebars_widgets` (front-end cache of the option, cleared by
    /// `wp_set_sidebars_widgets()`).
    wp_sidebars_widgets: Option<IndexMap<String, Vec<String>>>,
    updated: Vec<String>,
    extra_registered: Vec<(String, i64)>,
}

/// The WordPress-plain widgets runtime (see the module docs).
pub struct PlainWidgets;

fn list_of(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(o) => o.values().map(to_php_string).collect(),
        _ => vec![],
    }
}

impl PlainWidgets {
    fn object(ctx: &Ctx, id_base: &str) -> Option<WidgetObject> {
        let (id_base, class, name, description, classname) = CORE_WIDGETS.iter().find(|w| w.0 == id_base)?;
        let name = if *id_base == "search" { tx(ctx, name, "Search widget") } else { t(ctx, name) };
        let mut options = Map::new();
        options.insert("classname".into(), json!(classname));
        options.insert("description".into(), json!(t(ctx, description)));
        options.insert("customize_selective_refresh".into(), json!(true));
        options.insert("show_instance_in_rest".into(), json!(true));
        Some(WidgetObject { id_base: id_base.to_string(), name, class: class.to_string(), option_name: format!("widget_{id_base}"), widget_options: options })
    }

    fn save_settings(ctx: &Ctx, w: &WidgetObject, settings: Map<String, Value>) {
        let _ = rf_core::options::update_option(ctx, &w.option_name, Value::Object(settings), None);
    }

    fn block_update(ctx: &Ctx, new: &Value, old: &Value) -> Value {
        let mut merged = Map::new();
        merged.insert("content".into(), json!(""));
        if let Value::Object(o) = old {
            for (k, v) in o {
                merged.insert(k.clone(), v.clone());
            }
        }
        let content = new.get("content").cloned().unwrap_or(Value::Null);
        let content = if can(ctx, "unfiltered_html") { content } else { json!(rf_formatting::kses::wp_kses_post(ctx, &to_php_string(&content))) };
        merged.insert("content".into(), content);
        Value::Object(merged)
    }

    fn form_html(ctx: &Ctx, w: &WidgetObject, number: &str, instance: &Value) -> String {
        if w.id_base != "block" {
            return format!("<p class=\"no-options-widget\">{}</p>", t(ctx, "There are no options for this widget."));
        }
        let content = instance.get("content").map(to_php_string).unwrap_or_default();
        let id = format!("widget-block-{number}-content");
        format!(
            "\t\t<p>\n\t\t\t<label for=\"{id}\">\n\t\t\t\t{}\t\t\t</label>\n\t\t\t<textarea id=\"{id}\" name=\"widget-block[{number}][content]\" rows=\"6\" cols=\"50\" class=\"widefat code\">{}</textarea>\n\t\t</p>\n\t\t",
            t(ctx, "Block HTML:"),
            rf_formatting::escape::esc_textarea(ctx, &content)
        )
    }

    fn form_callback(ctx: &Ctx, w: &WidgetObject, number: &str, instance: Value) -> String {
        let instance = if has_filter(ctx, "widget_form_callback") { apply_filters(ctx, "widget_form_callback", instance, &[json!(w.id_base)]) } else { instance };
        if instance == Value::Bool(false) {
            return String::new();
        }
        let out = Self::form_html(ctx, w, number, &instance);
        do_action(ctx, "in_widget_form", &[json!(w.id_base), Value::Null, instance]);
        out
    }

    fn widget_output(ctx: &Ctx, w: &WidgetObject, args: &Map<String, Value>, instance: &Value) -> String {
        let a = |k: &str| args.get(k).map(to_php_string).unwrap_or_default();
        if w.id_base != "block" {
            return String::new();
        }
        let content = instance.get("content").map(to_php_string).unwrap_or_default();
        let blocks = rf_blocks::parser::parse_blocks(&content);
        let first = blocks.first().and_then(|b| b.block_name.clone());
        let classname = match first.as_deref() {
            Some("core/paragraph") => "widget_block widget_text",
            Some("core/calendar") => "widget_block widget_calendar",
            Some("core/search") => "widget_block widget_search",
            Some("core/html") => "widget_block widget_custom_html",
            Some("core/archives") => "widget_block widget_archive",
            Some("core/latest-posts") => "widget_block widget_recent_entries",
            Some("core/latest-comments") => "widget_block widget_recent_comments",
            Some("core/tag-cloud") => "widget_block widget_tag_cloud",
            Some("core/categories") => "widget_block widget_categories",
            Some("core/audio") => "widget_block widget_media_audio",
            Some("core/video") => "widget_block widget_media_video",
            Some("core/image") => "widget_block widget_media_image",
            Some("core/gallery") => "widget_block widget_media_gallery",
            Some("core/rss") => "widget_block widget_rss",
            _ => "widget_block",
        };
        let classname = to_php_string(&apply_filters(ctx, "widget_block_dynamic_classname", json!(classname), &[first.map(Value::String).unwrap_or(Value::Null)]));
        let body = if has_filter(ctx, "widget_block_content") {
            to_php_string(&apply_filters(ctx, "widget_block_content", json!(content), &[instance.clone(), json!(w.id_base)]))
        } else {
            rf_blocks::render::do_blocks(ctx, &content)
        };
        format!("{}{}{}", a("before_widget").replace("widget_block", &classname), body, a("after_widget"))
    }
}

impl WidgetsBackend for PlainWidgets {
    fn retrieve_widgets(&self, ctx: &Ctx) {
        let registered_sidebars: Vec<String> = self.registered_sidebars(ctx).keys().cloned().collect();
        let registered_widgets: Vec<String> = self.registered_widgets(ctx).keys().cloned().collect();
        // `global $sidebars_widgets` (loaded during bootstrap in PHP).
        let current = ctx.st::<PlainState>().borrow().sidebars_widgets.clone();
        let mut sw = match current {
            Some(sw) => sw,
            None => self.get_sidebars_widgets(ctx),
        };
        let remove_unregistered = |sw: &mut IndexMap<String, Vec<String>>| {
            for ws in sw.values_mut() {
                ws.retain(|w| registered_widgets.contains(w));
            }
        };
        let theme_mod = rf_theme::mods::get_theme_mod(ctx, "sidebars_widgets", Value::Bool(false));
        if !matches!(theme_mod, Value::Array(_) | Value::Object(_)) {
            if sw.is_empty() {
                return;
            }
            let mut keys: Vec<String> = sw.keys().cloned().collect();
            keys.sort();
            let mut reg = registered_sidebars.clone();
            reg.sort();
            if keys == reg {
                remove_unregistered(&mut sw);
                ctx.st::<PlainState>().borrow_mut().sidebars_widgets = Some(sw);
                return;
            }
        }
        remove_unregistered(&mut sw);
        // wp_map_sidebars_widgets() (slug-group heuristics and the previous theme's
        // `sidebars_widgets` theme mod are rf-widgets only).
        let mut new: IndexMap<String, Vec<String>> = IndexMap::new();
        new.insert("wp_inactive_widgets".into(), vec![]);
        let mut existing = sw;
        for (k, ws) in existing.clone() {
            if k == "wp_inactive_widgets" || k.starts_with("orphaned_widgets") {
                new["wp_inactive_widgets"].extend(ws);
                existing.shift_remove(&k);
            }
        }
        if existing.len() == 1 && registered_sidebars.len() == 1 {
            let last = existing.values().last().cloned().unwrap_or_default();
            new.insert(registered_sidebars[0].clone(), last);
        } else {
            for s in &registered_sidebars {
                match existing.shift_remove(s) {
                    Some(ws) => {
                        new.insert(s.clone(), ws);
                    }
                    None => {
                        new.entry(s.clone()).or_default();
                    }
                }
            }
            for ws in existing.values() {
                new["wp_inactive_widgets"].extend(ws.iter().cloned());
            }
        }
        let shown: Vec<String> = new.values().flatten().cloned().collect();
        static NUM: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^.+?-([0-9]+)$").expect("regex"));
        let mut lost: Vec<String> = registered_widgets
            .iter()
            .filter(|id| !shown.contains(id))
            .filter(|id| {
                let n = NUM.captures(id).map(|c| c[1].to_string()).unwrap_or_else(|| (*id).clone());
                !(rf_core::php::is_numeric(&n) && rf_core::php::intval(&n) < 2)
            })
            .cloned()
            .collect();
        lost.extend(new["wp_inactive_widgets"].iter().cloned());
        new.insert("wp_inactive_widgets".into(), lost);
        ctx.st::<PlainState>().borrow_mut().sidebars_widgets = Some(new.clone());
        self.set_sidebars_widgets(ctx, new);
    }

    fn get_sidebars_widgets(&self, ctx: &Ctx) -> IndexMap<String, Vec<String>> {
        let load = || {
            let opt = rf_core::options::get_option_or(ctx, "sidebars_widgets", json!([]));
            let mut out = IndexMap::new();
            if let Value::Object(m) = opt {
                for (k, v) in m {
                    out.insert(k, list_of(&v));
                }
            }
            out
        };
        let st = ctx.st::<PlainState>();
        let mut sw = if ctx.is_admin() {
            load()
        } else {
            let cached = st.borrow().wp_sidebars_widgets.clone();
            match cached {
                Some(c) if !c.is_empty() => c,
                _ => {
                    let c = load();
                    st.borrow_mut().wp_sidebars_widgets = Some(c.clone());
                    c
                }
            }
        };
        sw.shift_remove("array_version");
        st.borrow_mut().sidebars_widgets = Some(sw.clone());
        if !has_filter(ctx, "sidebars_widgets") {
            return sw;
        }
        let v = Value::Object(sw.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        match apply_filters(ctx, "sidebars_widgets", v, &[]) {
            Value::Object(m) => m.into_iter().map(|(k, v)| (k, list_of(&v))).collect(),
            _ => IndexMap::new(),
        }
    }

    fn set_sidebars_widgets(&self, ctx: &Ctx, sidebars: IndexMap<String, Vec<String>>) {
        let mut m = Map::new();
        for (k, v) in &sidebars {
            m.insert(k.clone(), json!(v));
        }
        m.insert("array_version".into(), json!(3));
        ctx.st::<PlainState>().borrow_mut().wp_sidebars_widgets = None;
        let _ = rf_core::options::update_option(ctx, "sidebars_widgets", Value::Object(m), None);
    }

    fn registered_sidebars(&self, _ctx: &Ctx) -> IndexMap<String, Map<String, Value>> {
        IndexMap::new()
    }

    fn registered_widgets(&self, ctx: &Ctx) -> IndexMap<String, Map<String, Value>> {
        let extra = ctx.st::<PlainState>().borrow().extra_registered.clone();
        let mut out = IndexMap::new();
        for (id_base, ..) in CORE_WIDGETS {
            let Some(w) = Self::object(ctx, id_base) else { continue };
            let settings = self.get_settings(ctx, id_base);
            let mut numbers: Vec<(i64, i64)> = settings.keys().filter(|k| rf_core::php::is_numeric(k)).map(|k| (rf_core::php::intval(k), rf_core::php::intval(k))).collect();
            if numbers.is_empty() {
                numbers.push((1, -1));
            }
            for (_, n) in extra.iter().filter(|(b, _)| b == id_base) {
                if !numbers.iter().any(|(id, _)| id == n) {
                    numbers.push((*n, *n));
                }
            }
            for (id_n, param_n) in numbers {
                let id = format!("{id_base}-{id_n}");
                let mut e = Map::new();
                e.insert("name".into(), json!(w.name));
                e.insert("id".into(), json!(id));
                e.insert("params".into(), json!([{"number": param_n}]));
                for (k, v) in &w.widget_options {
                    e.insert(k.clone(), v.clone());
                }
                out.insert(id, e);
            }
        }
        out
    }

    fn widget_object(&self, ctx: &Ctx, id_base: &str) -> Option<WidgetObject> {
        Self::object(ctx, id_base)
    }

    fn has_update_callback(&self, _ctx: &Ctx, id_base: &str) -> bool {
        CORE_WIDGETS.iter().any(|w| w.0 == id_base)
    }

    fn get_settings(&self, ctx: &Ctx, id_base: &str) -> Map<String, Value> {
        let mut s = obj(rf_core::options::get_option_or(ctx, &format!("widget_{id_base}"), json!({})));
        s.shift_remove("_multiwidget");
        s.shift_remove("__i__");
        s
    }

    fn call_update_callback(&self, ctx: &Ctx, id_base: &str, post: &Map<String, Value>) {
        let Some(w) = Self::object(ctx, id_base) else { return };
        if ctx.st::<PlainState>().borrow().updated.iter().any(|u| u == id_base) {
            return;
        }
        let mut all = self.get_settings(ctx, id_base);
        if post.get("delete_widget").is_some_and(truthy) {
            let del_id = post.get("the-widget-id").map(to_php_string).unwrap_or_default();
            if let Some(reg) = self.registered_widgets(ctx).get(&del_id) {
                let number = reg.get("params").and_then(|p| p.get(0)).and_then(|p| p.get("number")).map(to_php_string).unwrap_or_default();
                if format!("{id_base}-{number}") == del_id {
                    all.shift_remove(&number);
                }
            }
        } else {
            let Some(Value::Object(settings)) = post.get(&format!("widget-{id_base}")) else { return };
            if let Some((number, new_instance)) = settings.iter().next() {
                let old = all.get(number).cloned().unwrap_or(json!([]));
                let instance = self.update_instance(ctx, id_base, rf_core::php::intval(number), new_instance, &old);
                if instance != Value::Bool(false) {
                    all.insert(number.clone(), instance);
                }
            }
        }
        all.insert("_multiwidget".into(), json!(1));
        Self::save_settings(ctx, &w, all);
        ctx.st::<PlainState>().borrow_mut().updated.push(id_base.to_string());
    }

    fn register_one(&self, ctx: &Ctx, id_base: &str, number: i64) {
        let st = ctx.st::<PlainState>();
        let mut st = st.borrow_mut();
        st.extra_registered.push((id_base.to_string(), number));
        st.updated.retain(|u| u != id_base);
    }

    fn reset_updated(&self, ctx: &Ctx, id_base: &str) {
        ctx.st::<PlainState>().borrow_mut().updated.retain(|u| u != id_base);
    }

    fn update_instance(&self, ctx: &Ctx, id_base: &str, _number: i64, new: &Value, old: &Value) -> Value {
        let Some(w) = Self::object(ctx, id_base) else { return Value::Bool(false) };
        let instance = if id_base == "block" { Self::block_update(ctx, new, old) } else { new.clone() };
        if has_filter(ctx, "widget_update_callback") {
            return apply_filters(ctx, "widget_update_callback", instance, &[new.clone(), old.clone(), json!(w.id_base)]);
        }
        instance
    }

    fn widget_form(&self, ctx: &Ctx, id_base: &str, number: i64, instance: &Value) -> String {
        let Some(w) = Self::object(ctx, id_base) else { return String::new() };
        Self::form_callback(ctx, &w, &number.to_string(), instance.clone())
    }

    fn widget_preview(&self, ctx: &Ctx, id_base: &str, instance: &Value) -> String {
        let Some(w) = Self::object(ctx, id_base) else { return String::new() };
        let classname = w.widget_options.get("classname").map(to_php_string).unwrap_or_default();
        let args = obj(json!({
            "before_widget": format!("<div class=\"widget {classname}\">"),
            "after_widget": "</div>",
            "before_title": "<h2 class=\"widgettitle\">",
            "after_title": "</h2>",
        }));
        let instance = if instance.is_object() { instance.clone() } else { json!({}) };
        let instance = if has_filter(ctx, "widget_display_callback") {
            apply_filters(ctx, "widget_display_callback", instance, &[json!(w.id_base), Value::Object(args.clone())])
        } else {
            instance
        };
        if instance == Value::Bool(false) {
            return String::new();
        }
        do_action(ctx, "the_widget", &[json!(w.class), instance.clone(), Value::Object(args.clone())]);
        Self::widget_output(ctx, &w, &args, &instance)
    }

    fn render_widget(&self, ctx: &Ctx, widget_id: &str, sidebar_id: &str) -> String {
        let Some(sidebar) = self.registered_sidebars(ctx).get(sidebar_id).cloned() else { return String::new() };
        let (id_base, number) = wp_parse_widget_id(widget_id);
        let Some(w) = Self::object(ctx, &id_base) else { return String::new() };
        let classname = w.widget_options.get("classname").map(to_php_string).unwrap_or_default();
        let mut args = sidebar;
        let bw = args.get("before_widget").map(to_php_string).unwrap_or_default().replacen("%1$s", widget_id, 1).replacen("%2$s", &classname, 1);
        args.insert("before_widget".into(), json!(bw));
        let instance = number.and_then(|n| self.get_settings(ctx, &id_base).get(&n.to_string()).cloned()).unwrap_or(json!({}));
        Self::widget_output(ctx, &w, &args, &instance)
    }

    fn render_widget_control(&self, ctx: &Ctx, widget_id: &str) -> Option<String> {
        let reg = self.registered_widgets(ctx);
        let entry = reg.get(widget_id)?;
        let (id_base, _) = wp_parse_widget_id(widget_id);
        let w = Self::object(ctx, &id_base)?;
        let number = entry.get("params").and_then(|p| p.get(0)).and_then(|p| p.get("number")).map(rf_rest::util::int).unwrap_or(-1);
        if number == -1 {
            return Some(Self::form_callback(ctx, &w, "__i__", json!([])));
        }
        let instance = self.get_settings(ctx, &id_base).get(&number.to_string()).cloned().unwrap_or(Value::Null);
        Some(Self::form_callback(ctx, &w, &number.to_string(), instance))
    }

    fn legacy_widget_preview_iframe(&self, ctx: &Ctx, id_base: &str, instance: &Value) -> String {
        ctx.define("IFRAME_REQUEST", json!(true));
        let head = ctx.capture(|| do_action(ctx, "wp_head", &[]));
        let footer = ctx.capture(|| do_action(ctx, "wp_footer", &[]));
        let instance_v = instance.get("raw").cloned().unwrap_or_else(|| instance.clone());
        let body = self.widget_preview(ctx, id_base, &instance_v);
        format!(
            "\t\t<!doctype html>\n\t\t<html {}>\n\t\t<head>\n\t\t\t<meta charset=\"{}\" />\n\t\t\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />\n\t\t\t<link rel=\"profile\" href=\"https://gmpg.org/xfn/11\" />\n\t\t\t{head}\t\t\t<style>\n\t\t\t\t/* Reset theme styles */\n\t\t\t\thtml, body, #page, #content {{\n\t\t\t\t\tpadding: 0 !important;\n\t\t\t\t\tmargin: 0 !important;\n\t\t\t\t}}\n\t\t\t</style>\n\t\t</head>\n\t\t<body class=\"{}\">\n\t\t<div id=\"page\" class=\"site\">\n\t\t\t<div id=\"content\" class=\"site-content\">\n\t\t\t\t{body}\t\t\t</div><!-- #content -->\n\t\t</div><!-- #page -->\n\t\t{footer}\t\t</body>\n\t\t</html>\n\t\t",
            rf_core::bloginfo::get_language_attributes(ctx, "html"),
            rf_core::bloginfo::get_bloginfo(ctx, "charset", "display"),
            rf_query::post_template::get_body_class(ctx, &Value::Null).join(" "),
        )
    }
}

// ---------------------------------------------------------------------------------------
// Sidebars
// ---------------------------------------------------------------------------------------

/// `WP_REST_Sidebars_Controller`.
#[derive(Default)]
pub struct SidebarsController {
    schema: SchemaCache,
    widgets_retrieved: std::cell::Cell<bool>,
}

impl RestController for SidebarsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "sidebars".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        jschema(ctx, include_str!("schemas/sidebar.json"))
    }
}

impl SidebarsController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let ctxp = json!({"context": self.get_context_param(ctx, json!({"default": "view"}))});
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(ctxp.clone()));
        route(ctx, "wp/v2", "/sidebars", RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self)));
        let mut get_args = json!({"id": {"description": t(ctx, "The id of a registered sidebar"), "type": "string"}});
        get_args["context"] = ctxp["context"].clone();
        let eps = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(get_args)),
            ep(self, EDITABLE, Self::update_item, Self::update_item_permissions_check).args(args(Value::Object(self.get_endpoint_args_for_item_schema(ctx, EDITABLE)))),
        ];
        route(ctx, "wp/v2", "/sidebars/(?P<id>[\\w-]+)", RouteArgs::new(eps).schema_rc(public_schema_cb(self)));
    }

    fn retrieve_widgets(&self, ctx: &Ctx) {
        if !self.widgets_retrieved.get() {
            backend(ctx).retrieve_widgets(ctx);
            self.widgets_retrieved.set(true);
        }
    }

    fn do_permissions_check(&self, ctx: &Ctx) -> RfResult<bool> {
        if !can(ctx, "edit_theme_options") {
            return manage_widgets_error(ctx);
        }
        Ok(true)
    }

    fn check_read_permission(sidebar: &Map<String, Value>) -> bool {
        sidebar.get("show_in_rest").is_some_and(truthy)
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.retrieve_widgets(ctx);
        let b = backend(ctx);
        for id in b.get_sidebars_widgets(ctx).keys() {
            if wp_get_sidebar(ctx, &*b, id).is_some_and(|s| Self::check_read_permission(&s)) {
                return Ok(true);
            }
        }
        self.do_permissions_check(ctx)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        self.retrieve_widgets(ctx);
        let b = backend(ctx);
        let allowed = can(ctx, "edit_theme_options");
        let mut data = Vec::new();
        for id in b.get_sidebars_widgets(ctx).keys() {
            let Some(sidebar) = wp_get_sidebar(ctx, &*b, id) else { continue };
            if !allowed && !Self::check_read_permission(&sidebar) {
                continue;
            }
            let r = self.prepare_item_for_response(ctx, &sidebar, request)?;
            data.push(self.prepare_response_for_collection(ctx, &r)?);
        }
        Ok(RestResponse::new(Value::Array(data)))
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.retrieve_widgets(ctx);
        let b = backend(ctx);
        if wp_get_sidebar(ctx, &*b, &param(request, "id")).is_some_and(|s| Self::check_read_permission(&s)) {
            return Ok(true);
        }
        self.do_permissions_check(ctx)
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        self.retrieve_widgets(ctx);
        let b = backend(ctx);
        let Some(sidebar) = wp_get_sidebar(ctx, &*b, &param(request, "id")) else {
            return err("rest_sidebar_not_found", t(ctx, "No sidebar exists with that id."), 404);
        };
        self.prepare_item_for_response(ctx, &sidebar, request)
    }

    /// `update_item_permissions_check()`.
    pub fn update_item_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.do_permissions_check(ctx)
    }

    /// `update_item()`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let b = backend(ctx);
        let id = param(request, "id");
        if request.isset("widgets") {
            let wanted: Vec<Value> = rf_rest::util::array_values(&request.get_param("widgets"));
            let wanted_s: Vec<String> = wanted.iter().filter(|v| v.is_string()).map(to_php_string).collect();
            let mut sidebars = b.get_sidebars_widgets(ctx);
            let mut to_inactive = Vec::new();
            for (sid, ws) in sidebars.iter_mut() {
                let before = ws.clone();
                for w in before {
                    if *sid != id && wanted_s.contains(&w) {
                        ws.retain(|x| *x != w);
                    }
                    if *sid == id && !wanted_s.contains(&w) {
                        to_inactive.push(w);
                    }
                }
            }
            sidebars.entry("wp_inactive_widgets".into()).or_default().extend(to_inactive);
            sidebars.insert(id.clone(), wanted.iter().map(to_php_string).collect());
            b.set_sidebars_widgets(ctx, sidebars);
        }
        request.set_param("context", json!("edit"));
        let sidebar = wp_get_sidebar(ctx, &*b, &id).unwrap_or_default();
        do_action(ctx, "rest_save_sidebar", &[Value::Object(sidebar.clone()), request.summary_value()]);
        self.prepare_item_for_response(ctx, &sidebar, request)
    }

    /// `prepare_item_for_response( $sidebar, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, raw: &Map<String, Value>, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(filter_response(ctx, "rest_prepare_sidebar", RestResponse::new(json!([])), Value::Object(raw.clone()), request));
        }
        let b = backend(ctx);
        let id = raw.get("id").map(to_php_string).unwrap_or_default();
        let mut sidebar = Map::new();
        sidebar.insert("id".into(), json!(id));
        let s = |m: &Map<String, Value>, k: &str| json!(m.get(k).map(to_php_string).unwrap_or_default());
        if let Some(reg) = b.registered_sidebars(ctx).get(&id) {
            sidebar.insert("status".into(), json!("active"));
            sidebar.insert("name".into(), s(reg, "name"));
            sidebar.insert("description".into(), json!(if reg.contains_key("description") { b.sidebar_description(ctx, &id) } else { String::new() }));
            for k in ["class", "before_widget", "after_widget", "before_title", "after_title"] {
                sidebar.insert(k.into(), s(reg, k));
            }
        } else {
            sidebar.insert("status".into(), json!("inactive"));
            sidebar.insert("name".into(), raw.get("name").cloned().unwrap_or(Value::Null));
            sidebar.insert("description".into(), json!(""));
            sidebar.insert("class".into(), json!(""));
        }
        if rf_theme::wp_is_block_theme(ctx) {
            sidebar.insert("status".into(), json!("inactive"));
        }
        let fields = self.get_fields_for_response(ctx, request);
        if inc(&fields, "widgets") {
            let registered = b.registered_widgets(ctx);
            let ws: Vec<String> = b.get_sidebars_widgets(ctx).get(&id).cloned().unwrap_or_default().into_iter().filter(|w| registered.contains_key(w)).collect();
            sidebar.insert("widgets".into(), json!(ws));
        }
        let schema = self.get_item_schema(ctx);
        let mut data = Map::new();
        if let Some(Value::Object(props)) = schema.get("properties") {
            for (pid, prop) in props {
                match sidebar.get(pid) {
                    Some(v) if !v.is_null() && rf_rest::schema::rest_validate_value_from_schema(ctx, v, prop, "").is_ok() => {
                        data.insert(pid.clone(), v.clone());
                    }
                    _ => {
                        if let Some(d) = prop.get("default").filter(|d| !d.is_null()) {
                            data.insert(pid.clone(), d.clone());
                        }
                    }
                }
            }
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let mut links = Map::new();
            links.insert("collection".into(), link(rest_url(ctx, "wp/v2/sidebars")));
            links.insert("self".into(), link(rest_url(ctx, &format!("wp/v2/sidebars/{id}"))));
            let href = rf_core::util::add_query_arg_values(&[("sidebar", Some(json!(id)))], &rest_url(ctx, "/wp/v2/widgets"));
            links.insert("https://api.w.org/widget".into(), json!({"href": href, "embeddable": true}));
            response.add_links(&links);
        }
        Ok(filter_response(ctx, "rest_prepare_sidebar", response, Value::Object(raw.clone()), request))
    }
}

// ---------------------------------------------------------------------------------------
// Widget types
// ---------------------------------------------------------------------------------------

/// `WP_REST_Widget_Types_Controller`.
#[derive(Default)]
pub struct WidgetTypesController {
    schema: SchemaCache,
}

impl RestController for WidgetTypesController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "widget-types".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        jschema(ctx, include_str!("schemas/widget_type.json"))
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        obj(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))}))
    }
}

impl WidgetTypesController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let cp = Value::Object(self.get_collection_params(ctx));
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(cp.clone()));
        route(ctx, "wp/v2", "/widget-types", RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self)));
        let e = ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(cp));
        let ra = route_args(vec![e], json!({"id": {"description": t(ctx, "The widget type id."), "type": "string"}}), Some(public_schema_cb(self)));
        route(ctx, "wp/v2", "/widget-types/(?P<id>[a-zA-Z0-9_-]+)", ra);
        let e = ep(self, CREATABLE, Self::encode_form_data, Self::get_item_permissions_check);
        let mut ra = route_args(
            vec![e],
            json!({
                "id": {"description": t(ctx, "The widget type id."), "type": "string", "required": true},
                "instance": {"description": t(ctx, "Current instance settings of the widget."), "type": "object"},
                "form_data": {"description": t(ctx, "Serialized widget form data to encode into instance settings."), "type": "string"}
            }),
            None,
        );
        if let Some(a) = ra.args.shift_remove("form_data") {
            ra.args.insert("form_data".into(), a.sanitize_with(|ctx, v, _, _| Ok(rf_formatting::text::wp_parse_str(ctx, &to_php_string(v)))));
        }
        route(ctx, "wp/v2", "/widget-types/(?P<id>[a-zA-Z0-9_-]+)/encode", ra);
        let e = ep(self, CREATABLE, Self::render, Self::get_item_permissions_check).args(args(json!({
            "id": {"description": t(ctx, "The widget type id."), "type": "string", "required": true},
            "instance": {"description": t(ctx, "Current instance settings of the widget."), "type": "object"}
        })));
        route(ctx, "wp/v2", "/widget-types/(?P<id>[a-zA-Z0-9_-]+)/render", RouteArgs::new(vec![e]));
    }

    fn check_read_permission(&self, ctx: &Ctx) -> RfResult<bool> {
        if !can(ctx, "edit_theme_options") {
            return manage_widgets_error(ctx);
        }
        Ok(true)
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.check_read_permission(ctx)
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.check_read_permission(ctx)?;
        self.get_widget(ctx, &param(request, "id"))?;
        Ok(true)
    }

    /// `get_widgets()`.
    pub fn get_widgets(&self, ctx: &Ctx) -> IndexMap<String, Map<String, Value>> {
        let b = backend(ctx);
        let mut widgets: IndexMap<String, Map<String, Value>> = IndexMap::new();
        for (_, mut w) in b.registered_widgets(ctx) {
            let (id_base, _) = wp_parse_widget_id(&w.get("id").map(to_php_string).unwrap_or_default());
            let object = b.widget_object(ctx, &id_base);
            w.insert("id".into(), json!(id_base));
            w.insert("is_multi".into(), json!(object.is_some()));
            for k in ["name", "description"] {
                if let Some(v) = w.get(k).filter(|v| !v.is_null()) {
                    let d = rf_formatting::entities::html_entity_decode(&to_php_string(v));
                    w.insert(k.into(), json!(d));
                }
            }
            w.shift_remove("callback");
            let classname = w.get("classname").map(to_php_string).unwrap_or_default();
            w.insert("classname".into(), json!(classname.trim_start_matches('_')));
            widgets.insert(id_base, w);
        }
        widgets.sort_keys();
        widgets
    }

    /// `get_widget( $id )`.
    pub fn get_widget(&self, ctx: &Ctx, id: &str) -> RfResult<Map<String, Value>> {
        match self.get_widgets(ctx).shift_remove(id) {
            Some(w) => Ok(w),
            None => err("rest_widget_type_invalid", t(ctx, "Invalid widget type."), 404),
        }
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        let mut data = Vec::new();
        for w in self.get_widgets(ctx).into_values() {
            let r = self.prepare_item_for_response(ctx, &w, request)?;
            data.push(self.prepare_response_for_collection(ctx, &r)?);
        }
        Ok(RestResponse::new(Value::Array(data)))
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let w = self.get_widget(ctx, &param(request, "id"))?;
        self.prepare_item_for_response(ctx, &w, request)
    }

    /// `prepare_item_for_response( $widget_type, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, w: &Map<String, Value>, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(filter_response(ctx, "rest_prepare_widget_type", RestResponse::new(json!([])), Value::Object(w.clone()), request));
        }
        let fields = self.get_fields_for_response(ctx, request);
        let id = w.get("id").cloned().unwrap_or(Value::Null);
        let mut data = Map::new();
        data.insert("id".into(), id.clone());
        let schema = self.get_item_schema(ctx);
        for f in ["name", "description", "is_multi", "classname", "widget_class", "option_name", "customize_selective_refresh"] {
            if !inc(&fields, f) {
                continue;
            }
            let prop = schema.pointer(&format!("/properties/{f}")).cloned().unwrap_or(Value::Null);
            let field = match w.get(f).filter(|v| !v.is_null()) {
                Some(v) => v.clone(),
                None => prop.get("default").cloned().unwrap_or(json!("")),
            };
            let v = rf_rest::schema::rest_sanitize_value_from_schema(ctx, &field, &prop, "").unwrap_or(field);
            data.insert(f.into(), v);
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let mut links = Map::new();
            links.insert("collection".into(), link(rest_url(ctx, "wp/v2/widget-types")));
            links.insert("self".into(), link(rest_url(ctx, &format!("wp/v2/widget-types/{}", to_php_string(&id)))));
            response.add_links(&links);
        }
        Ok(filter_response(ctx, "rest_prepare_widget_type", response, Value::Object(w.clone()), request))
    }

    /// `encode_form_data( $request )`.
    pub fn encode_form_data(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let b = backend(ctx);
        let id = param(request, "id");
        let Some(object) = b.widget_object(ctx, &id) else {
            return err("rest_invalid_widget", t(ctx, "Cannot preview a widget that does not extend WP_Widget."), 400);
        };
        let number_p = request.get_param("number");
        let number = if !number_p.is_null() && rf_rest::util::is_numeric(&number_p) { rf_rest::util::int(&number_p) } else { -1 };
        let inst = request.get_param("instance");
        let mut instance = match (inst.get("encoded"), inst.get("hash")) {
            (Some(enc), Some(hash)) if !enc.is_null() && !hash.is_null() => {
                let serialized = unb64(&to_php_string(enc));
                if !rf_auth::crypto::hash_equals(&wp_hash(ctx, &serialized), &to_php_string(hash)) {
                    return err("rest_invalid_widget", t(ctx, "The provided instance is malformed."), 400);
                }
                unserialize(&serialized).unwrap_or(json!([]))
            }
            _ => json!([]),
        };
        if let Some(Value::Object(fd)) = request.get_param("form_data").get(format!("widget-{id}"))
            && let Some(new_instance) = fd.values().next()
        {
            let old = instance.clone();
            instance = b.update_instance(ctx, &id, number, new_instance, &old);
        }
        let serialized = serialize(&instance);
        let mut response = json!({
            "form": b.widget_form(ctx, &id, number, &instance).trim(),
            "preview": b.widget_preview(ctx, &id, &instance).trim(),
            "instance": {"encoded": b64(&serialized), "hash": wp_hash(ctx, &serialized)}
        });
        if object.widget_options.get("show_instance_in_rest").is_some_and(truthy) {
            response["instance"]["raw"] = raw_instance(&instance);
        }
        Ok(RestResponse::new(response))
    }

    /// `render( $request )`.
    pub fn render(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let preview = backend(ctx).legacy_widget_preview_iframe(ctx, &param(request, "id"), &request.get_param("instance"));
        Ok(RestResponse::new(json!({"preview": preview})))
    }
}

// ---------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------

/// `WP_REST_Widgets_Controller`.
#[derive(Default)]
pub struct WidgetsController {
    schema: SchemaCache,
    widgets_retrieved: std::cell::Cell<bool>,
}

impl RestController for WidgetsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "widgets".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        jschema(ctx, include_str!("schemas/widget.json"))
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        obj(json!({
            "context": self.get_context_param(ctx, json!({"default": "view"})),
            "sidebar": {"description": t(ctx, "The sidebar to return widgets for."), "type": "string"}
        }))
    }
}

/// The `form_data` `sanitize_callback` (`wp_parse_str()`).
pub fn sanitize_form_data(ctx: &Ctx, value: &Value, _r: &RestRequest, _p: &str) -> RfResult<Value> {
    Ok(rf_formatting::text::wp_parse_str(ctx, &to_php_string(value)))
}

impl WidgetsController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let batch = json!({"v1": true});
        let eps = vec![
            ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx)))),
            ep(self, CREATABLE, Self::create_item, Self::create_item_permissions_check).args(args(Value::Object(self.get_endpoint_args_for_item_schema(ctx, CREATABLE)))),
        ];
        route(ctx, "wp/v2", "widgets", RouteArgs::new(eps).allow_batch(batch.clone()).schema_rc(public_schema_cb(self)));
        let force: indexmap::IndexMap<String, RestArg> = args(json!({"force": {"description": t(ctx, "Whether to force removal of the widget, or move it to the inactive sidebar."), "type": "boolean"}}));
        let eps = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))}))),
            ep(self, EDITABLE, Self::update_item, Self::update_item_permissions_check).args(args(Value::Object(self.get_endpoint_args_for_item_schema(ctx, EDITABLE)))),
            ep(self, DELETABLE, Self::delete_item, Self::delete_item_permissions_check).args(force),
        ];
        route(ctx, "wp/v2", "widgets/(?P<id>[\\w\\-]+)", RouteArgs::new(eps).allow_batch(batch).schema_rc(public_schema_cb(self)));
    }

    fn retrieve_widgets(&self, ctx: &Ctx) {
        if !self.widgets_retrieved.get() {
            backend(ctx).retrieve_widgets(ctx);
            self.widgets_retrieved.set(true);
        }
    }

    fn permissions_check(&self, ctx: &Ctx) -> RfResult<bool> {
        if !can(ctx, "edit_theme_options") {
            return manage_widgets_error(ctx);
        }
        Ok(true)
    }

    fn check_read_sidebar_permission(&self, ctx: &Ctx, b: &dyn WidgetsBackend, sidebar_id: &str) -> bool {
        wp_get_sidebar(ctx, b, sidebar_id).is_some_and(|s| s.get("show_in_rest").is_some_and(truthy))
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.retrieve_widgets(ctx);
        let b = backend(ctx);
        if request.isset("sidebar") && self.check_read_sidebar_permission(ctx, &*b, &param(request, "sidebar")) {
            return Ok(true);
        }
        for sid in b.get_sidebars_widgets(ctx).keys() {
            if self.check_read_sidebar_permission(ctx, &*b, sid) {
                return Ok(true);
            }
        }
        self.permissions_check(ctx)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        self.retrieve_widgets(ctx);
        let b = backend(ctx);
        let allowed = can(ctx, "edit_theme_options");
        let only = request.isset("sidebar").then(|| param(request, "sidebar"));
        let mut prepared = Vec::new();
        for (sid, ws) in b.get_sidebars_widgets(ctx) {
            if only.as_ref().is_some_and(|o| *o != sid) {
                continue;
            }
            if !allowed && !self.check_read_sidebar_permission(ctx, &*b, &sid) {
                continue;
            }
            for wid in ws {
                if let Ok(r) = self.prepare_item_for_response(ctx, &wid, &sid, request) {
                    prepared.push(self.prepare_response_for_collection(ctx, &r)?);
                }
            }
        }
        Ok(RestResponse::new(Value::Array(prepared)))
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.retrieve_widgets(ctx);
        let b = backend(ctx);
        if let Some(sid) = wp_find_widgets_sidebar(ctx, &*b, &param(request, "id"))
            && self.check_read_sidebar_permission(ctx, &*b, &sid)
        {
            return Ok(true);
        }
        self.permissions_check(ctx)
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        self.retrieve_widgets(ctx);
        let b = backend(ctx);
        let id = param(request, "id");
        let Some(sid) = wp_find_widgets_sidebar(ctx, &*b, &id) else {
            return err("rest_widget_not_found", t(ctx, "No widget was found with that id."), 404);
        };
        self.prepare_item_for_response(ctx, &id, &sid, request)
    }

    /// `create_item_permissions_check()`.
    pub fn create_item_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.permissions_check(ctx)
    }

    /// `update_item_permissions_check()`.
    pub fn update_item_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.permissions_check(ctx)
    }

    /// `delete_item_permissions_check()`.
    pub fn delete_item_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.permissions_check(ctx)
    }

    /// `create_item()`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let b = backend(ctx);
        let sidebar_id = param(request, "sidebar");
        let widget_id = self.save_widget(ctx, request, &sidebar_id)?;
        wp_assign_widget_to_sidebar(ctx, &*b, &widget_id, &sidebar_id);
        request.set_param("context", json!("edit"));
        let mut response = self.prepare_item_for_response(ctx, &widget_id, &sidebar_id, request)?;
        response.set_status(201);
        Ok(response)
    }

    /// `update_item()`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let b = backend(ctx);
        self.retrieve_widgets(ctx);
        let widget_id = param(request, "id");
        let mut sidebar_id = wp_find_widgets_sidebar(ctx, &*b, &widget_id);
        let (id_base, _) = wp_parse_widget_id(&widget_id);
        if sidebar_id.is_none() && b.widget_object(ctx, &id_base).is_some() {
            return err("rest_widget_not_found", t(ctx, "No widget was found with that id."), 404);
        }
        if request.has_param("instance") || request.has_param("form_data") {
            self.save_widget(ctx, request, sidebar_id.as_deref().unwrap_or(""))?;
        }
        if request.has_param("sidebar") {
            let wanted = param(request, "sidebar");
            if sidebar_id.as_deref() != Some(wanted.as_str()) {
                wp_assign_widget_to_sidebar(ctx, &*b, &widget_id, &wanted);
                sidebar_id = Some(wanted);
            }
        }
        request.set_param("context", json!("edit"));
        self.prepare_item_for_response(ctx, &widget_id, sidebar_id.as_deref().unwrap_or(""), request)
    }

    /// `delete_item()`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let b = backend(ctx);
        self.retrieve_widgets(ctx);
        let widget_id = param(request, "id");
        let Some(sidebar_id) = wp_find_widgets_sidebar(ctx, &*b, &widget_id) else {
            return err("rest_widget_not_found", t(ctx, "No widget was found with that id."), 404);
        };
        request.set_param("context", json!("edit"));
        let response = if truthy(&request.get_param("force")) {
            let mut response = self.prepare_item_for_response(ctx, &widget_id, &sidebar_id, request)?;
            let (id_base, _) = wp_parse_widget_id(&widget_id);
            let mut post = Map::new();
            post.insert("sidebar".into(), json!(sidebar_id));
            post.insert(format!("widget-{id_base}"), json!([]));
            post.insert("the-widget-id".into(), json!(widget_id));
            post.insert("delete_widget".into(), json!("1"));
            do_action(ctx, "delete_widget", &[json!(widget_id), json!(sidebar_id), json!(id_base)]);
            b.call_update_callback(ctx, &id_base, &post);
            b.reset_updated(ctx, &id_base);
            wp_assign_widget_to_sidebar(ctx, &*b, &widget_id, "");
            let previous = response.get_data().clone();
            response.set_data(json!({"deleted": true, "previous": previous}));
            response
        } else {
            wp_assign_widget_to_sidebar(ctx, &*b, &widget_id, "wp_inactive_widgets");
            self.prepare_item_for_response(ctx, &widget_id, "wp_inactive_widgets", request)?
        };
        do_action(ctx, "rest_delete_widget", &[json!(widget_id), json!(sidebar_id), response.to_value(), request.summary_value()]);
        Ok(response)
    }

    /// `save_widget( $request, $sidebar_id )`.
    pub fn save_widget(&self, ctx: &Ctx, request: &RestRequest, sidebar_id: &str) -> RfResult<String> {
        let b = backend(ctx);
        let (id, id_base, number, object, creating) = if request.isset("id") {
            let id = param(request, "id");
            let (id_base, number) = wp_parse_widget_id(&id);
            let object = b.widget_object(ctx, &id_base);
            (id, id_base, number, object, false)
        } else if request.not_empty("id_base") {
            let id_base = param(request, "id_base");
            let object = b.widget_object(ctx, &id_base);
            let number = object.as_ref().map(|_| next_widget_id_number(ctx, &*b, &id_base));
            let id = match number {
                Some(n) => format!("{id_base}-{n}"),
                None => id_base.clone(),
            };
            (id, id_base, number, object, true)
        } else {
            return err("rest_invalid_widget", t(ctx, "Widget type (id_base) is required."), 400);
        };
        if !b.has_update_callback(ctx, &id_base) {
            return err("rest_invalid_widget", t(ctx, "The provided widget type (id_base) cannot be updated."), 400);
        }
        let form_data: Map<String, Value> = if request.isset("instance") {
            let Some(object) = &object else {
                return err("rest_invalid_widget", t(ctx, "Cannot set instance on a widget that does not extend WP_Widget."), 400);
            };
            let inst = request.get_param("instance");
            let instance = if inst.get("raw").is_some_and(|v| !v.is_null()) {
                if !object.widget_options.get("show_instance_in_rest").is_some_and(truthy) {
                    return err("rest_invalid_widget", t(ctx, "Widget type does not support raw instances."), 400);
                }
                inst["raw"].clone()
            } else if inst.get("encoded").is_some_and(|v| !v.is_null()) && inst.get("hash").is_some_and(|v| !v.is_null()) {
                let serialized = unb64(&to_php_string(&inst["encoded"]));
                if !rf_auth::crypto::hash_equals(&wp_hash(ctx, &serialized), &to_php_string(&inst["hash"])) {
                    return err("rest_invalid_widget", t(ctx, "The provided instance is malformed."), 400);
                }
                unserialize(&serialized).unwrap_or(Value::Bool(false))
            } else {
                return err("rest_invalid_widget", t(ctx, "The provided instance is invalid. Must contain raw OR encoded and hash."), 400);
            };
            let mut inner = Map::new();
            inner.insert(number.map(|n| n.to_string()).unwrap_or_default(), instance);
            let mut fd = Map::new();
            fd.insert(format!("widget-{id_base}"), Value::Object(inner));
            fd.insert("sidebar".into(), json!(sidebar_id));
            fd
        } else if request.isset("form_data") {
            obj(request.get_param("form_data"))
        } else {
            Map::new()
        };
        b.call_update_callback(ctx, &id_base, &form_data);
        if object.is_some() {
            b.register_one(ctx, &id_base, number.unwrap_or(-1));
        }
        do_action(ctx, "rest_after_save_widget", &[json!(id), json!(sidebar_id), request.summary_value(), json!(creating)]);
        Ok(id)
    }

    /// `prepare_item_for_response( compact( 'widget_id', 'sidebar_id' ), $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, widget_id: &str, sidebar_id: &str, request: &RestRequest) -> RfResult<RestResponse> {
        let b = backend(ctx);
        let registered = b.registered_widgets(ctx);
        let Some(widget) = registered.get(widget_id) else {
            return err("rest_invalid_widget", t(ctx, "The requested widget is invalid."), 500);
        };
        if request.is_method("HEAD") {
            return Ok(filter_response(ctx, "rest_prepare_widget", RestResponse::new(json!([])), Value::Object(widget.clone()), request));
        }
        let (id_base, number) = wp_parse_widget_id(widget_id);
        let fields = self.get_fields_for_response(ctx, request);
        let mut p = Map::new();
        p.insert("id".into(), json!(widget_id));
        p.insert("id_base".into(), json!(id_base));
        p.insert("sidebar".into(), json!(sidebar_id));
        p.insert("rendered".into(), json!(""));
        p.insert("rendered_form".into(), Value::Null);
        p.insert("instance".into(), Value::Null);
        if inc(&fields, "rendered") && sidebar_id != "wp_inactive_widgets" {
            p.insert("rendered".into(), json!(b.render_widget(ctx, widget_id, sidebar_id).trim()));
        }
        if inc(&fields, "rendered_form")
            && let Some(f) = b.render_widget_control(ctx, widget_id)
        {
            p.insert("rendered_form".into(), json!(f.trim()));
        }
        if inc(&fields, "instance")
            && let (Some(object), Some(n)) = (b.widget_object(ctx, &id_base), number)
        {
            let instance = b.get_settings(ctx, &id_base).get(&n.to_string()).cloned().unwrap_or(Value::Null);
            let serialized = serialize(&instance);
            let mut i = Map::new();
            i.insert("encoded".into(), json!(b64(&serialized)));
            i.insert("hash".into(), json!(wp_hash(ctx, &serialized)));
            if object.widget_options.get("show_instance_in_rest").is_some_and(truthy) {
                i.insert("raw".into(), raw_instance(&instance));
            }
            p.insert("instance".into(), Value::Object(i));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(p), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data.clone());
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let mut links = Map::new();
            links.insert("self".into(), link(rest_url(ctx, &format!("wp/v2/widgets/{widget_id}"))));
            links.insert("collection".into(), link(rest_url(ctx, "wp/v2/widgets")));
            links.insert("about".into(), json!({"href": rest_url(ctx, &format!("wp/v2/widget-types/{id_base}")), "embeddable": true}));
            links.insert("https://api.w.org/sidebar".into(), link(rest_url(ctx, &format!("wp/v2/sidebars/{sidebar_id}/"))));
            response.add_links(&links);
        }
        Ok(filter_response(ctx, "rest_prepare_widget", response, Value::Object(widget.clone()), request))
    }
}
