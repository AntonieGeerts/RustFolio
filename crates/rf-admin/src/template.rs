//! Admin template helpers — `wp-admin/includes/template.php` (meta box API, Settings API
//! rendering, settings errors, `submit_button()`, `_wp_admin_html_begin()`,
//! `compression_test()`, `wp_dropdown_roles()` …), `postbox_classes()`
//! (`wp-admin/includes/post.php`), `wp_get_tooltip()` (`general-template.php`) and
//! `wp_get_admin_notice()` / `wp_admin_notice()` (`functions.php`).

use crate::screen::{ScreenRef, convert_to_screen, get_current_screen, get_hidden_meta_boxes};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Value, json};
use std::sync::Arc;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

// ---------------------------------------------------------------------------------------
// Meta boxes.
// ---------------------------------------------------------------------------------------

/// A meta box callback: `(ctx, data_object, box)`.
pub type MetaBoxCallback = Arc<dyn Fn(&Ctx, &Value, &MetaBox) + Send + Sync>;

/// One `$wp_meta_boxes[ $page ][ $context ][ $priority ][ $id ]` entry.
#[derive(Clone)]
pub struct MetaBox {
    pub id: String,
    pub title: String,
    pub callback: Option<MetaBoxCallback>,
    /// `$callback_args` (`null` when none).
    pub args: Value,
}

/// `context → priority → id → box` (`None` = `false`, a removed box).
pub type ContextBoxes = IndexMap<String, IndexMap<String, IndexMap<String, Option<MetaBox>>>>;

/// `$wp_meta_boxes` (per request).
#[derive(Default)]
pub struct MetaBoxes {
    pub pages: IndexMap<String, ContextBoxes>,
    /// `do_meta_boxes()`'s `static $already_sorted`.
    pub already_sorted: bool,
}

/// `$wp_meta_boxes[ $page ]` (clone).
pub fn meta_boxes_for(ctx: &Ctx, page: &str) -> Option<ContextBoxes> {
    ctx.st::<MetaBoxes>().borrow().pages.get(page).cloned()
}

/// `add_meta_box( $id, $title, $callback, $screen, $context, $priority, $callback_args )`.
/// `screen: None` = current screen. A `None` title/callback with priority `sorted` copies
/// the existing box (as `do_meta_boxes()` does).
#[allow(clippy::too_many_arguments)]
pub fn add_meta_box(
    ctx: &Ctx,
    id: &str,
    title: Option<&str>,
    callback: Option<MetaBoxCallback>,
    screen: Option<&str>,
    context: &str,
    priority: &str,
    callback_args: Value,
) {
    let page = match screen {
        None | Some("") => match get_current_screen(ctx) {
            Some(s) => s.borrow().id.clone(),
            None => return,
        },
        Some(s) => convert_to_screen(ctx, s).borrow().id.clone(),
    };
    let st = ctx.st::<MetaBoxes>();
    let mut st = st.borrow_mut();
    let boxes = st.pages.entry(page).or_default();
    boxes.entry(context.to_string()).or_default();
    let mut priority = priority.to_string();
    let mut title = title.map(str::to_string);
    let mut callback = callback;
    let mut callback_args = callback_args;
    let contexts: Vec<String> = boxes.keys().cloned().collect();
    for a_context in contexts {
        for a_priority in ["high", "core", "default", "low"] {
            let existing = boxes.get(&a_context).and_then(|c| c.get(a_priority)).and_then(|p| p.get(id)).cloned();
            let Some(existing) = existing else { continue };
            if (priority == "core" || priority == "sorted") && existing.is_none() {
                return;
            }
            if priority == "core" {
                if a_priority == "default" {
                    let ctxm = boxes.get_mut(&a_context).expect("exists");
                    let v = ctxm.get_mut("default").and_then(|p| p.shift_remove(id));
                    if let Some(v) = v {
                        ctxm.entry("core".into()).or_default().insert(id.to_string(), v);
                    }
                }
                return;
            }
            if priority.is_empty() {
                priority = a_priority.to_string();
            } else if priority == "sorted"
                && let Some(b) = &existing
            {
                title = Some(b.title.clone());
                callback = b.callback.clone();
                callback_args = b.args.clone();
            }
            if (priority != a_priority || context != a_context)
                && let Some(p) = boxes.get_mut(&a_context).and_then(|c| c.get_mut(a_priority)) {
                    p.shift_remove(id);
                }
        }
    }
    if priority.is_empty() {
        priority = "low".into();
    }
    boxes.entry(context.to_string()).or_default().entry(priority).or_default().insert(
        id.to_string(),
        Some(MetaBox { id: id.to_string(), title: title.unwrap_or_default(), callback, args: callback_args }),
    );
}

/// `remove_meta_box( $id, $screen, $context )`.
pub fn remove_meta_box(ctx: &Ctx, id: &str, screen: Option<&str>, context: &str) {
    let page = match screen {
        None | Some("") => match get_current_screen(ctx) {
            Some(s) => s.borrow().id.clone(),
            None => return,
        },
        Some(s) => convert_to_screen(ctx, s).borrow().id.clone(),
    };
    let st = ctx.st::<MetaBoxes>();
    let mut st = st.borrow_mut();
    let c = st.pages.entry(page).or_default().entry(context.to_string()).or_default();
    for p in ["high", "core", "default", "low"] {
        c.entry(p.to_string()).or_default().insert(id.to_string(), None);
    }
}

/// `postbox_classes( $box_id, $screen_id )`.
pub fn postbox_classes(ctx: &Ctx, box_id: &str, screen_id: &str) -> String {
    let mut classes = vec![String::new()];
    if ctx.req.query("edit") == Some(box_id) {
        classes = vec![String::new()];
    } else {
        let closed = rf_models::users::get_user_option(ctx, &format!("closedpostboxes_{screen_id}"), 0);
        if truthy(&closed) {
            let list = crate::screen::value_to_str_list(&closed);
            if matches!(closed, Value::Array(_) | Value::Object(_)) && list.iter().any(|c| c == box_id) {
                classes = vec!["closed".into()];
            }
        }
    }
    let v = apply_filters(ctx, &format!("postbox_classes_{screen_id}_{box_id}"), json!(classes), &[]);
    crate::screen::value_to_str_list(&v).join(" ")
}

/// `do_meta_boxes( $screen, $context, $data_object )`. Returns the number of boxes output.
pub fn do_meta_boxes(ctx: &Ctx, screen: Option<&ScreenRef>, context: &str, data_object: &Value) -> usize {
    let screen = match screen {
        Some(s) => s.clone(),
        None => match get_current_screen(ctx) {
            Some(s) => s,
            None => return 0,
        },
    };
    let page = screen.borrow().id.clone();
    let hidden = get_hidden_meta_boxes(ctx, &screen);
    e(ctx, &format!("<div id=\"{}-sortables\" class=\"meta-box-sortables\">", esc_attr(ctx, context)));
    let sorted = rf_models::users::get_user_option(ctx, &format!("meta-box-order_{page}"), 0);
    let already = ctx.st::<MetaBoxes>().borrow().already_sorted;
    if !already && truthy(&sorted)
        && let Value::Object(m) = &sorted {
            for (box_context, ids) in m {
                for id in to_php_string(ids).split(',') {
                    if !id.is_empty() && id != "dashboard_browser_nag" {
                        add_meta_box(ctx, id, None, None, Some(&page), box_context, "sorted", Value::Null);
                    }
                }
            }
        }
    ctx.st::<MetaBoxes>().borrow_mut().already_sorted = true;
    let mut i = 0;
    let is_block_editor = screen.borrow().is_block_editor;
    let boxes = meta_boxes_for(ctx, &page).and_then(|b| b.get(context).cloned());
    if let Some(prios) = boxes {
        for priority in ["high", "sorted", "core", "default", "low"] {
            let Some(list) = prios.get(priority) else { continue };
            for b in list.values() {
                let Some(b) = b else { continue };
                if b.title.is_empty() {
                    continue;
                }
                let mut b = b.clone();
                if let Value::Object(args) = &mut b.args {
                    if is_block_editor && args.get("__back_compat_meta_box").is_some_and(truthy) {
                        continue;
                    }
                    args.shift_remove("__block_editor_compatible_meta_box");
                    args.shift_remove("__back_compat_meta_box");
                }
                i += 1;
                let hidden_class = if !is_block_editor && hidden.contains(&b.id) { " hide-if-js" } else { "" };
                e(ctx, &format!(
                    "<div id=\"{}\" class=\"postbox {}{}\"  role=\"region\" aria-label=\"{}\">\n",
                    b.id,
                    postbox_classes(ctx, &b.id, &page),
                    hidden_class,
                    esc_attr(ctx, &wp_strip_all_tags(&b.title))
                ));
                e(ctx, "<div class=\"postbox-header\">");
                e(ctx, &format!("<h2 class=\"hndle\" id=\"{}-title\">", b.id));
                if b.id == "dashboard_php_nag" {
                    e(ctx, "<span aria-hidden=\"true\" class=\"dashicons dashicons-warning\"></span>");
                    e(ctx, &format!("<span class=\"screen-reader-text\">{} </span>", __(ctx, "Warning:")));
                }
                e(ctx, &b.title);
                e(ctx, "</h2>\n");
                if b.id != "dashboard_browser_nag" {
                    if let Value::Object(args) = &mut b.args {
                        args.shift_remove("__widget_basename");
                    }
                    e(ctx, "<div class=\"handle-actions hide-if-no-js\">");
                    let up = format!(
                        "<button type=\"button\" class=\"handle-order-higher\" aria-describedby=\"{}-title\">\n\t\t\t\t\t\t\t<span class=\"screen-reader-text\">{}</span>\n\t\t\t\t\t\t\t<span class=\"order-higher-indicator\" aria-hidden=\"true\"></span>\n\t\t\t\t\t\t</button>",
                        b.id,
                        __(ctx, "Move up")
                    );
                    e(ctx, &wp_get_tooltip(ctx, &__(ctx, "Move up"), &format!("{}-handle-order-higher-description", b.id), &up));
                    let down = format!(
                        "<button type=\"button\" class=\"handle-order-lower\" aria-describedby=\"{}-title\">\n\t\t\t\t\t\t\t<span class=\"screen-reader-text\">{}</span>\n\t\t\t\t\t\t\t<span class=\"order-lower-indicator\" aria-hidden=\"true\"></span>\n\t\t\t\t\t\t</button>",
                        b.id,
                        __(ctx, "Move down")
                    );
                    e(ctx, &wp_get_tooltip(ctx, &__(ctx, "Move down"), &format!("{}-handle-order-lower-description", b.id), &down));
                    let toggle = format!(
                        "<button type=\"button\" class=\"handlediv\" aria-expanded=\"true\" aria-describedby=\"{}-title\">\n\t\t\t\t\t\t\t<span class=\"screen-reader-text\">{}</span>\n\t\t\t\t\t\t\t<span class=\"toggle-indicator\" aria-hidden=\"true\"></span>\n\t\t\t\t\t\t</button>",
                        b.id,
                        __(ctx, "Show or hide panel")
                    );
                    e(ctx, &wp_get_tooltip(ctx, &__(ctx, "Show or hide panel"), &format!("{}-handlediv", b.id), &toggle));
                    e(ctx, "</div>");
                }
                e(ctx, "</div>");
                e(ctx, "<div class=\"inside\">\n");
                if let Some(cb) = &b.callback {
                    cb(ctx, data_object, &b);
                }
                e(ctx, "</div>\n");
                e(ctx, "</div>\n");
            }
        }
    }
    e(ctx, "</div>");
    i
}

// ---------------------------------------------------------------------------------------
// Tooltips & notices.
// ---------------------------------------------------------------------------------------

/// `wp_get_tooltip( $content, array( 'id' => $id, 'button' => $button ) )` (empty `id`
/// = generated, empty `button` = default button).
pub fn wp_get_tooltip(ctx: &Ctx, content: &str, id: &str, button: &str) -> String {
    wp_get_tooltip_helper(ctx, content, id, button, "", "", "tooltip", "")
}

/// `wp_get_toggletip( $content, $args )`.
pub fn wp_get_toggletip(ctx: &Ctx, content: &str, id: &str, label: &str, class: &str) -> String {
    wp_get_tooltip_helper(ctx, content, id, "", label, "", "toggletip", class)
}

/// `wp_get_tooltip_helper( $content, $args )`.
#[allow(clippy::too_many_arguments)]
pub fn wp_get_tooltip_helper(
    ctx: &Ctx,
    content: &str,
    id: &str,
    button: &str,
    label: &str,
    icon: &str,
    kind: &str,
    class: &str,
) -> String {
    let content = content.trim();
    if content.is_empty() {
        return String::new();
    }
    let default_id = wp_unique_id(ctx, "wp-tooltip-");
    let label_arg = if label.is_empty() { __(ctx, "Help") } else { label.to_string() };
    let close_label = __(ctx, "Close");
    let mut classes = if kind == "tooltip" { "wp-tooltip wp-is-tooltip".to_string() } else { "wp-tooltip wp-is-toggletip".to_string() };
    if !class.is_empty() {
        classes.push(' ');
        classes.push_str(class);
    }
    let icon = if icon.is_empty() { "dashicons-editor-help".to_string() } else { icon.trim().to_string() };
    let id = if id.is_empty() { default_id } else { id.to_string() };
    let label = if kind == "tooltip" { rf_formatting::text::wp_strip_all_tags(content, true) } else { label_arg };
    let default_button = "<button type=\"button\"><span></span></button>";
    let mut is_default = button.is_empty();
    let mut button = if button.is_empty() { default_button.to_string() } else { button.to_string() };
    let mut tag = "";
    let mut p = rf_html::TagProcessor::new(button.clone());
    if p.next_tag("button") {
        tag = "button";
    } else {
        p = rf_html::TagProcessor::new(button.clone());
        if kind == "tooltip" && p.next_tag("a") {
            tag = "a";
        }
    }
    if tag.is_empty() {
        is_default = true;
        button = default_button.to_string();
        p = rf_html::TagProcessor::new(button.clone());
        p.next_tag("button");
        tag = "button";
    }
    if p.get_attribute("aria-label").is_none() {
        p.set_attribute("aria-label", label.as_str());
    }
    p.add_class("wp-tooltip__toggle");
    if tag == "button" && kind != "tooltip" {
        p.set_attribute("popovertarget", id.as_str());
        p.set_attribute("aria-haspopup", "dialog");
    }
    if is_default && p.next_tag("span") {
        p.set_attribute("class", format!("dashicons {icon}"));
        p.set_attribute("aria-hidden", "true");
    }
    let button = p.get_updated_html();
    if kind == "tooltip" {
        format!(
            "<span class=\"{0}\">\n\t\t\t\t{2}\n\t\t\t\t<span popover=\"hint\" id=\"{1}\" class=\"wp-tooltip__bubble\" role=\"tooltip\"><span id=\"{1}-text\" class=\"wp-tooltip__text\">{3}</span></span></span>",
            esc_attr(ctx, &classes),
            esc_attr(ctx, &id),
            button,
            esc_html(ctx, content)
        )
    } else {
        format!(
            "<span class=\"{0}\">\n\t\t\t\t{5}\n\t\t\t\t<span popover=\"auto\" id=\"{1}\" class=\"wp-tooltip__bubble\" role=\"dialog\" aria-label=\"{2}\" tabindex=\"-1\" autofocus><span id=\"{1}-text\" class=\"wp-tooltip__text\">{3}</span><button type=\"button\" class=\"wp-tooltip__close\" popovertarget=\"{1}\" popovertargetaction=\"hide\" aria-label=\"{4}\"><span class=\"dashicons dashicons-no-alt\" aria-hidden=\"true\"></span></button></span></span>",
            esc_attr(ctx, &classes),
            esc_attr(ctx, &id),
            esc_attr(ctx, &label),
            esc_html(ctx, content),
            esc_attr(ctx, &close_label),
            button
        )
    }
}

/// `wp_get_admin_notice()` arguments.
#[derive(Clone, Debug)]
pub struct NoticeArgs {
    pub kind: String,
    pub dismissible: bool,
    pub id: String,
    pub additional_classes: Vec<String>,
    /// `(attr, value)`; value `None` = boolean attribute (true); `Some("")` skipped.
    pub attributes: Vec<(String, Option<String>)>,
    pub paragraph_wrap: bool,
}

impl Default for NoticeArgs {
    fn default() -> Self {
        NoticeArgs { kind: String::new(), dismissible: false, id: String::new(), additional_classes: Vec::new(), attributes: Vec::new(), paragraph_wrap: true }
    }
}

impl NoticeArgs {
    /// Notice of a type (`success`, `error`, `warning`, `info`).
    pub fn typed(kind: &str) -> Self {
        NoticeArgs { kind: kind.into(), ..Default::default() }
    }
    pub fn dismissible(mut self) -> Self {
        self.dismissible = true;
        self
    }
    pub fn id(mut self, id: &str) -> Self {
        self.id = id.into();
        self
    }
    pub fn classes(mut self, c: &[&str]) -> Self {
        self.additional_classes = c.iter().map(|s| s.to_string()).collect();
        self
    }
    pub fn no_wrap(mut self) -> Self {
        self.paragraph_wrap = false;
        self
    }
    pub fn attr(mut self, k: &str, v: Option<&str>) -> Self {
        self.attributes.push((k.into(), v.map(str::to_string)));
        self
    }
    fn to_value(&self) -> Value {
        let mut attrs = rf_core::Map::new();
        for (k, v) in &self.attributes {
            attrs.insert(k.clone(), v.clone().map(Value::String).unwrap_or(Value::Bool(true)));
        }
        json!({
            "type": self.kind,
            "dismissible": self.dismissible,
            "id": self.id,
            "additional_classes": self.additional_classes,
            "attributes": if attrs.is_empty() { Value::Array(vec![]) } else { Value::Object(attrs) },
            "paragraph_wrap": self.paragraph_wrap,
        })
    }
}

/// `wp_get_admin_notice( $message, $args )` (rf-formatting's shared implementation).
pub fn wp_get_admin_notice(ctx: &Ctx, message: &str, args: &NoticeArgs) -> String {
    rf_formatting::notices::wp_get_admin_notice(ctx, message, &args.to_value())
}

/// `wp_admin_notice( $message, $args )`.
pub fn wp_admin_notice(ctx: &Ctx, message: &str, args: &NoticeArgs) {
    do_action(ctx, "wp_admin_notice", &[json!(message), args.to_value()]);
    let html = wp_get_admin_notice(ctx, message, args);
    e(ctx, &rf_formatting::kses::wp_kses_post(ctx, &html));
}

// ---------------------------------------------------------------------------------------
// Settings API (rendering half; registration of settings lives in `settings`).
// ---------------------------------------------------------------------------------------

/// Section callback: receives the section args.
pub type SectionCallback = Arc<dyn Fn(&Ctx, &SettingsSection) + Send + Sync>;
/// Field callback: receives the field args.
pub type FieldCallback = Arc<dyn Fn(&Ctx, &Value) + Send + Sync>;

/// `$wp_settings_sections[ $page ][ $id ]`.
#[derive(Clone)]
pub struct SettingsSection {
    pub id: String,
    pub title: String,
    pub callback: Option<SectionCallback>,
    pub before_section: String,
    pub after_section: String,
    pub section_class: String,
}

/// `$wp_settings_fields[ $page ][ $section ][ $id ]`.
#[derive(Clone)]
pub struct SettingsField {
    pub id: String,
    pub title: String,
    pub callback: Option<FieldCallback>,
    pub args: Value,
}

/// `$wp_settings_sections` / `$wp_settings_fields` (per request).
#[derive(Default)]
pub struct SettingsLayout {
    pub sections: IndexMap<String, IndexMap<String, SettingsSection>>,
    pub fields: IndexMap<String, IndexMap<String, IndexMap<String, SettingsField>>>,
}

fn legacy_page(page: &str) -> &str {
    match page {
        "misc" => "general",
        "privacy" => "reading",
        p => p,
    }
}

/// `add_settings_section( $id, $title, $callback, $page, $args )`.
pub fn add_settings_section(ctx: &Ctx, id: &str, title: &str, callback: Option<SectionCallback>, page: &str, before: &str, after: &str, section_class: &str) {
    let page = legacy_page(page).to_string();
    ctx.st::<SettingsLayout>().borrow_mut().sections.entry(page).or_default().insert(
        id.to_string(),
        SettingsSection {
            id: id.into(),
            title: title.into(),
            callback,
            before_section: before.into(),
            after_section: after.into(),
            section_class: section_class.into(),
        },
    );
}

/// `add_settings_field( $id, $title, $callback, $page, $section, $args )`.
pub fn add_settings_field(ctx: &Ctx, id: &str, title: &str, callback: Option<FieldCallback>, page: &str, section: &str, args: Value) {
    let page = legacy_page(page).to_string();
    ctx.st::<SettingsLayout>()
        .borrow_mut()
        .fields
        .entry(page)
        .or_default()
        .entry(section.to_string())
        .or_default()
        .insert(id.to_string(), SettingsField { id: id.into(), title: title.into(), callback, args });
}

/// `do_settings_sections( $page )`.
pub fn do_settings_sections(ctx: &Ctx, page: &str) {
    let sections = ctx.st::<SettingsLayout>().borrow().sections.get(page).cloned();
    let Some(sections) = sections else { return };
    for section in sections.values() {
        if !section.before_section.is_empty() {
            if !section.section_class.is_empty() {
                let s = sprintf(&section.before_section, &[&esc_attr(ctx, &section.section_class)]);
                e(ctx, &rf_formatting::kses::wp_kses_post(ctx, &s));
            } else {
                e(ctx, &rf_formatting::kses::wp_kses_post(ctx, &section.before_section));
            }
        }
        if !section.title.is_empty() {
            let unique_id = wp_unique_id(ctx, &format!("wp-settings-section-{}-", section.id));
            e(ctx, &format!("<h2 id=\"{}\">{}</h2>\n", esc_attr(ctx, &unique_id), section.title));
        }
        if let Some(cb) = &section.callback {
            cb(ctx, section);
        }
        let has_fields = ctx.st::<SettingsLayout>().borrow().fields.get(page).is_some_and(|f| f.contains_key(&section.id));
        if has_fields {
            e(ctx, "<table class=\"form-table\" role=\"presentation\">");
            do_settings_fields(ctx, page, &section.id);
            e(ctx, "</table>");
        }
        if !section.after_section.is_empty() {
            e(ctx, &rf_formatting::kses::wp_kses_post(ctx, &section.after_section));
        }
    }
}

/// `do_settings_fields( $page, $section )`.
pub fn do_settings_fields(ctx: &Ctx, page: &str, section: &str) {
    let fields = ctx.st::<SettingsLayout>().borrow().fields.get(page).and_then(|f| f.get(section)).cloned();
    let Some(fields) = fields else { return };
    for field in fields.values() {
        let mut class = String::new();
        if let Some(c) = field.args.get("class").filter(|v| truthy(v)) {
            class = format!(" class=\"{}\"", esc_attr(ctx, &to_php_string(c)));
        }
        e(ctx, &format!("<tr{class}>"));
        if let Some(lf) = field.args.get("label_for").filter(|v| truthy(v)) {
            e(ctx, &format!("<th scope=\"row\"><label for=\"{}\">{}</label></th>", esc_attr(ctx, &to_php_string(lf)), field.title));
        } else {
            e(ctx, &format!("<th scope=\"row\">{}</th>", field.title));
        }
        e(ctx, "<td>");
        if let Some(cb) = &field.callback {
            cb(ctx, &field.args);
        }
        e(ctx, "</td>");
        e(ctx, "</tr>");
    }
}

/// `add_settings_error( $setting, $code, $message, $type )`.
pub fn add_settings_error(ctx: &Ctx, setting: &str, code: &str, message: &str, kind: &str) {
    rf_formatting::sanitize::add_settings_error(ctx, setting, code, message, kind);
}

/// One settings error.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsErrorItem {
    pub setting: String,
    pub code: String,
    pub message: String,
    pub kind: String,
}

impl SettingsErrorItem {
    pub fn to_value(&self) -> Value {
        json!({"setting": self.setting, "code": self.code, "message": self.message, "type": self.kind})
    }
}

fn all_settings_errors(ctx: &Ctx) -> Vec<SettingsErrorItem> {
    ctx.st::<rf_formatting::sanitize::SettingsErrors>()
        .borrow()
        .0
        .iter()
        .map(|e| SettingsErrorItem { setting: e.setting.clone(), code: e.code.clone(), message: e.message.clone(), kind: e.kind.clone() })
        .collect()
}

/// `get_settings_errors( $setting, $sanitize )`.
pub fn get_settings_errors(ctx: &Ctx, setting: &str, sanitize: bool) -> Vec<SettingsErrorItem> {
    if sanitize {
        let v = rf_core::options::get_option(ctx, setting);
        let _ = rf_core::options::sanitize_option(ctx, setting, v);
    }
    if ctx.req.query("settings-updated").is_some_and(|v| truthy(&Value::String(v.to_string()))) {
        let t = rf_core::options::get_transient(ctx, "settings_errors");
        if truthy(&t) {
            let list = match &t {
                Value::Array(a) => a.clone(),
                Value::Object(m) => m.values().cloned().collect(),
                _ => Vec::new(),
            };
            for item in list {
                rf_formatting::sanitize::add_settings_error(
                    ctx,
                    &item.get("setting").map(to_php_string).unwrap_or_default(),
                    &item.get("code").map(to_php_string).unwrap_or_default(),
                    &item.get("message").map(to_php_string).unwrap_or_default(),
                    &item.get("type").map(to_php_string).unwrap_or_default(),
                );
            }
            let _ = rf_core::options::delete_transient(ctx, "settings_errors");
        }
    }
    let all = all_settings_errors(ctx);
    if setting.is_empty() {
        return all;
    }
    all.into_iter().filter(|e| e.setting == setting).collect()
}

/// `settings_errors( $setting, $sanitize, $hide_on_update )`.
pub fn settings_errors(ctx: &Ctx, setting: &str, sanitize: bool, hide_on_update: bool) {
    if hide_on_update && ctx.req.query("settings-updated").is_some_and(|v| !v.is_empty() && v != "0") {
        return;
    }
    let errors = get_settings_errors(ctx, setting, sanitize);
    if errors.is_empty() {
        return;
    }
    let mut out = String::new();
    for d in errors {
        let mut kind = d.kind.clone();
        if kind == "updated" {
            kind = "success".into();
        }
        if ["error", "success", "warning", "info"].contains(&kind.as_str()) {
            kind = format!("notice-{kind}");
        }
        let css_id = format!("setting-error-{}", esc_attr(ctx, &d.code));
        let css_class = format!("notice {} settings-error is-dismissible", esc_attr(ctx, &kind));
        out.push_str(&format!("<div id='{css_id}' class='{css_class}'> \n"));
        out.push_str(&format!("<p><strong>{}</strong></p>", d.message));
        out.push_str("</div> \n");
    }
    e(ctx, &out);
}

/// `settings_fields( $option_group )` (plugin.php).
pub fn settings_fields(ctx: &Ctx, option_group: &str) {
    e(ctx, &format!("<input type='hidden' name='option_page' value='{}' />", esc_attr(ctx, option_group)));
    e(ctx, "<input type=\"hidden\" name=\"action\" value=\"update\" />");
    e(ctx, &crate::util::wp_nonce_field(ctx, &format!("{option_group}-options"), "_wpnonce", true));
}

// ---------------------------------------------------------------------------------------
// Buttons & misc.
// ---------------------------------------------------------------------------------------

/// `submit_button( $text, $type, $name, $wrap, $other_attributes )` (`other`: raw attribute
/// string or `None`).
pub fn submit_button(ctx: &Ctx, text: &str, kind: &str, name: &str, wrap: bool, other: Option<&str>) {
    e(ctx, &get_submit_button(ctx, text, kind, name, wrap, other));
}

/// `get_submit_button()` with attributes given as a string.
pub fn get_submit_button(ctx: &Ctx, text: &str, kind: &str, name: &str, wrap: bool, other: Option<&str>) -> String {
    get_submit_button_ex(ctx, text, kind, name, wrap, other.unwrap_or(""), &[])
}

/// `get_submit_button()` with `$other_attributes` as an array (`id` overrides the id).
pub fn get_submit_button_attrs(ctx: &Ctx, text: &str, kind: &str, name: &str, wrap: bool, attrs: &[(&str, &str)]) -> String {
    get_submit_button_ex(ctx, text, kind, name, wrap, "", attrs)
}

fn get_submit_button_ex(ctx: &Ctx, text: &str, kind: &str, name: &str, wrap: bool, other_str: &str, attrs: &[(&str, &str)]) -> String {
    let shorthand = ["primary", "small", "large", "compact"];
    let mut classes: Vec<String> = vec!["button".into()];
    for t in kind.split(' ') {
        if t == "secondary" || t == "button-secondary" {
            continue;
        }
        classes.push(if shorthand.contains(&t) { format!("button-{t}") } else { t.to_string() });
    }
    let mut uniq: Vec<String> = Vec::new();
    for c in classes {
        if !c.is_empty() && !uniq.contains(&c) {
            uniq.push(c);
        }
    }
    let class = uniq.join(" ");
    let text = if text.is_empty() { __(ctx, "Save Changes") } else { text.to_string() };
    let mut id = name.to_string();
    let mut attributes = String::new();
    if !attrs.is_empty() {
        for (k, v) in attrs {
            if *k == "id" {
                id = v.to_string();
                continue;
            }
            attributes.push_str(&format!("{k}=\"{}\" ", esc_attr(ctx, v)));
        }
    } else {
        attributes = other_str.to_string();
    }
    let name_attr = if name.is_empty() { String::new() } else { format!(" name=\"{}\"", esc_attr(ctx, name)) };
    let id_attr = if id.is_empty() { String::new() } else { format!(" id=\"{}\"", esc_attr(ctx, &id)) };
    let mut button = format!("<input type=\"submit\"{name_attr}{id_attr} class=\"{}", esc_attr(ctx, &class));
    button.push_str(&format!("\" value=\"{}\" {attributes} />", esc_attr(ctx, &text)));
    if wrap {
        button = format!("<p class=\"submit\">{button}</p>");
    }
    button
}

/// `get_language_attributes( 'html' )` (rf-core's shared implementation).
pub fn get_language_attributes(ctx: &Ctx) -> String {
    rf_core::bloginfo::get_language_attributes(ctx, "html")
}

/// `_wp_admin_html_begin()`.
pub fn wp_admin_html_begin(ctx: &Ctx) {
    let class = if crate::admin_bar::is_admin_bar_showing(ctx) { "wp-toolbar" } else { "" };
    e(ctx, "<!DOCTYPE html>\n<html class=\"");
    e(ctx, class);
    e(ctx, "\"\n\t");
    do_action(ctx, "admin_xml_ns", &[]);
    e(ctx, &get_language_attributes(ctx));
    e(ctx, ">\n<head>\n<meta http-equiv=\"Content-Type\" content=\"");
    e(ctx, &get_bloginfo_filter(ctx, "html_type", "display"));
    e(ctx, "; charset=");
    e(ctx, &opt(ctx, "blog_charset"));
    e(ctx, "\" />\n\t");
}

/// `compression_test()`.
pub fn compression_test(ctx: &Ctx) {
    let nonce = rf_auth::wp_create_nonce(ctx, "update_can_compress_scripts");
    e(ctx, "\t<script>\n\tvar compressionNonce = ");
    e(ctx, &rf_core::util::php_json_encode(&Value::String(nonce), rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() }));
    e(ctx, COMPRESSION_TEST_JS);
}

const COMPRESSION_TEST_JS: &str = ";\n\tvar testCompression = {\n\t\tget : function(test) {\n\t\t\tvar x;\n\t\t\tif ( window.XMLHttpRequest ) {\n\t\t\t\tx = new XMLHttpRequest();\n\t\t\t} else {\n\t\t\t\ttry{x=new ActiveXObject('Msxml2.XMLHTTP');}catch(e){try{x=new ActiveXObject('Microsoft.XMLHTTP');}catch(e){};}\n\t\t\t}\n\n\t\t\tif (x) {\n\t\t\t\tx.onreadystatechange = function() {\n\t\t\t\t\tvar r, h;\n\t\t\t\t\tif ( x.readyState == 4 ) {\n\t\t\t\t\t\tr = x.responseText.substr(0, 18);\n\t\t\t\t\t\th = x.getResponseHeader('Content-Encoding');\n\t\t\t\t\t\ttestCompression.check(r, h, test);\n\t\t\t\t\t}\n\t\t\t\t};\n\n\t\t\t\tx.open('GET', ajaxurl + '?action=wp-compression-test&test='+test+'&_ajax_nonce='+compressionNonce+'&'+(new Date()).getTime(), true);\n\t\t\t\tx.send('');\n\t\t\t}\n\t\t},\n\n\t\tcheck : function(r, h, test) {\n\t\t\tif ( ! r && ! test )\n\t\t\t\tthis.get(1);\n\n\t\t\tif ( 1 == test ) {\n\t\t\t\tif ( h && ( h.match(/deflate/i) || h.match(/gzip/i) ) )\n\t\t\t\t\tthis.get('no');\n\t\t\t\telse\n\t\t\t\t\tthis.get(2);\n\n\t\t\t\treturn;\n\t\t\t}\n\n\t\t\tif ( 2 == test ) {\n\t\t\t\tif ( '\"wpCompressionTest' === r )\n\t\t\t\t\tthis.get('yes');\n\t\t\t\telse\n\t\t\t\t\tthis.get('no');\n\t\t\t}\n\t\t}\n\t};\n\ttestCompression.check();\n\t</script>\n\t";

/// `_draft_or_post_title( $post )`.
pub fn draft_or_post_title(ctx: &Ctx, post_id: u64) -> String {
    let title = crate::links::get_the_title(ctx, post_id);
    let title = if title.is_empty() { __(ctx, "(no title)") } else { title };
    esc_html(ctx, &title)
}

/// `_admin_search_query()` (returns the escaped value).
pub fn admin_search_query(ctx: &Ctx) -> String {
    ctx.req.param("s").map(|s| esc_attr(ctx, s)).unwrap_or_default()
}

/// `wp_dropdown_roles( $selected, $editable_roles )` (returns the `<option>`s).
pub fn wp_dropdown_roles(ctx: &Ctx, selected: &str) -> String {
    wp_dropdown_roles_from(ctx, selected, &crate::users::get_editable_roles(ctx))
}

/// `wp_dropdown_roles( $selected, $editable_roles )` with an explicit (already filtered)
/// `$editable_roles` list (slug => name, in `get_editable_roles()` order; printed reversed).
pub fn wp_dropdown_roles_from(ctx: &Ctx, selected: &str, roles: &indexmap::IndexMap<String, String>) -> String {
    let mut r = String::new();
    for (role, name) in roles.iter().rev() {
        let name = rf_l10n::translate_user_role(ctx, name, "default");
        if selected == role {
            r.push_str(&format!("\n\t<option selected='selected' value='{}'>{}</option>", esc_attr(ctx, role), name));
        } else {
            r.push_str(&format!("\n\t<option value='{}'>{}</option>", esc_attr(ctx, role), name));
        }
    }
    r
}

/// `wp_star_rating()` is not needed by RustFolio's screens (plugin/theme install cards).
#[allow(dead_code)]
fn _unused() {}
