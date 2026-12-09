//! `WP_Screen` (`wp-admin/includes/class-wp-screen.php`) and the screen helpers of
//! `wp-admin/includes/screen.php` (`get_column_headers()`, `get_hidden_columns()`,
//! `meta_box_prefs()`, `get_hidden_meta_boxes()`, `add_screen_option()`,
//! `get_current_screen()`, `set_current_screen()`, `convert_to_screen()`).
//!
//! PHP keeps the screen registry in a static (`WP_Screen::$_registry`) and the current
//! screen in `$current_screen`; RustFolio keeps both per request in [`ScreenState`].
//! Screens are shared mutable objects in PHP; here they are `Rc<RefCell<WpScreen>>`
//! ([`ScreenRef`]).

use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{add_filter, apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Help tab content callback: `(ctx, screen, tab)`.
pub type HelpTabCallback = Arc<dyn Fn(&Ctx, &ScreenRef, &HelpTab) + Send + Sync>;

/// One contextual help tab (`add_help_tab()` args).
#[derive(Clone)]
pub struct HelpTab {
    pub id: String,
    pub title: String,
    pub content: String,
    pub callback: Option<HelpTabCallback>,
    pub priority: i64,
}

impl HelpTab {
    /// A tab with content only (priority 10).
    pub fn new(id: &str, title: &str, content: &str) -> HelpTab {
        HelpTab { id: id.into(), title: title.into(), content: content.into(), callback: None, priority: 10 }
    }
}

/// `WP_Screen`.
#[derive(Clone, Default)]
pub struct WpScreen {
    pub action: String,
    pub base: String,
    columns: i64,
    pub id: String,
    /// `false` | `site` | `network` | `user` (`""` = false).
    pub in_admin: String,
    pub is_network: bool,
    pub is_user: bool,
    pub parent_base: Option<String>,
    pub parent_file: Option<String>,
    pub post_type: String,
    pub taxonomy: String,
    help_tabs: IndexMap<String, HelpTab>,
    help_sidebar: String,
    screen_reader_content: IndexMap<String, String>,
    options: IndexMap<String, Value>,
    show_screen_options: Option<bool>,
    screen_settings: String,
    pub is_block_editor: bool,
}

/// A shared screen object.
pub type ScreenRef = Rc<RefCell<WpScreen>>;

/// Per-request `WP_Screen::$_registry`, `$current_screen`, `$_old_compat_help` and the
/// `get_column_headers()` static cache.
#[derive(Default)]
pub struct ScreenState {
    pub registry: IndexMap<String, ScreenRef>,
    pub current: Option<ScreenRef>,
    pub old_compat_help: IndexMap<String, String>,
    pub column_headers: IndexMap<String, Value>,
    /// `$GLOBALS['screen_layout_columns']`.
    pub screen_layout_columns: i64,
}

fn state(ctx: &Ctx) -> Rc<RefCell<ScreenState>> {
    ctx.st::<ScreenState>()
}

impl WpScreen {
    /// The screen as a PHP-like object for hook arguments.
    pub fn to_value(&self) -> Value {
        json!({
            "action": self.action,
            "base": self.base,
            "id": self.id,
            "is_network": self.is_network,
            "is_user": self.is_user,
            "parent_base": self.parent_base,
            "parent_file": self.parent_file,
            "post_type": self.post_type,
            "taxonomy": self.taxonomy,
            "is_block_editor": self.is_block_editor,
        })
    }

    /// `in_admin( $admin )`.
    pub fn in_admin(&self, admin: Option<&str>) -> bool {
        match admin {
            None | Some("") => !self.in_admin.is_empty(),
            Some(a) => a == self.in_admin,
        }
    }

    /// `set_parentage( $parent_file )`.
    pub fn set_parentage(&mut self, parent_file: &str) {
        self.parent_file = Some(parent_file.to_string());
        let base = parent_file.split('?').next().unwrap_or("");
        self.parent_base = Some(base.replace(".php", ""));
    }

    /// `add_option( $option, $args )`.
    pub fn add_option(&mut self, option: &str, args: Value) {
        self.options.insert(option.to_string(), args);
    }
    /// `remove_option( $option )`.
    pub fn remove_option(&mut self, option: &str) {
        self.options.shift_remove(option);
    }
    /// `remove_options()`.
    pub fn remove_options(&mut self) {
        self.options.clear();
    }
    /// `get_options()`.
    pub fn get_options(&self) -> &IndexMap<String, Value> {
        &self.options
    }
    /// `get_option( $option )` (`None` = null).
    pub fn get_option(&self, option: &str) -> Option<&Value> {
        self.options.get(option)
    }
    /// `get_option( $option, $key )`.
    pub fn get_option_key(&self, option: &str, key: &str) -> Option<&Value> {
        self.options.get(option).and_then(|o| o.get(key)).filter(|v| !v.is_null())
    }

    /// `get_help_tabs()` sorted by priority (stable within a priority).
    pub fn get_help_tabs(&self) -> Vec<HelpTab> {
        let mut prios: Vec<(i64, Vec<HelpTab>)> = Vec::new();
        for tab in self.help_tabs.values() {
            match prios.iter_mut().find(|(p, _)| *p == tab.priority) {
                Some((_, l)) => l.push(tab.clone()),
                None => prios.push((tab.priority, vec![tab.clone()])),
            }
        }
        prios.sort_by_key(|(p, _)| *p);
        let mut sorted: IndexMap<String, HelpTab> = IndexMap::new();
        for (_, list) in prios {
            for t in list {
                sorted.insert(t.id.clone(), t);
            }
        }
        sorted.into_values().collect()
    }
    /// `get_help_tab( $id )`.
    pub fn get_help_tab(&self, id: &str) -> Option<&HelpTab> {
        self.help_tabs.get(id)
    }
    /// `add_help_tab( $args )` (the id goes through `sanitize_html_class()`).
    pub fn add_help_tab(&mut self, ctx: &Ctx, mut tab: HelpTab) {
        tab.id = sanitize_html_class(ctx, &tab.id, "");
        if tab.id.is_empty() || tab.title.is_empty() {
            return;
        }
        self.help_tabs.insert(tab.id.clone(), tab);
    }
    /// `remove_help_tab( $id )`.
    pub fn remove_help_tab(&mut self, id: &str) {
        self.help_tabs.shift_remove(id);
    }
    /// `remove_help_tabs()`.
    pub fn remove_help_tabs(&mut self) {
        self.help_tabs.clear();
    }
    /// `get_help_sidebar()`.
    pub fn get_help_sidebar(&self) -> &str {
        &self.help_sidebar
    }
    /// `set_help_sidebar( $content )`.
    pub fn set_help_sidebar(&mut self, content: &str) {
        self.help_sidebar = content.to_string();
    }
    /// `get_columns()` (layout columns).
    pub fn get_columns(&self) -> i64 {
        self.columns
    }
    /// `get_screen_reader_content()`.
    pub fn get_screen_reader_content(&self) -> &IndexMap<String, String> {
        &self.screen_reader_content
    }
    /// `get_screen_reader_text( $key )`.
    pub fn get_screen_reader_text(&self, key: &str) -> Option<&str> {
        self.screen_reader_content.get(key).map(String::as_str)
    }
    /// `set_screen_reader_content( $content )`.
    pub fn set_screen_reader_content(&mut self, ctx: &Ctx, content: &[(&str, &str)]) {
        let mut m: IndexMap<String, String> = IndexMap::new();
        m.insert("heading_views".into(), __(ctx, "Filter items list"));
        m.insert("heading_pagination".into(), __(ctx, "Items list navigation"));
        m.insert("heading_list".into(), __(ctx, "Items list"));
        // wp_parse_args(): given keys first (in given order), then remaining defaults.
        let mut out: IndexMap<String, String> = IndexMap::new();
        for (k, v) in content {
            out.insert(k.to_string(), v.to_string());
        }
        for (k, v) in m {
            out.entry(k).or_insert(v);
        }
        // wp_parse_args( $args, $defaults ) = array_merge( $defaults, $args ): defaults' order.
        let mut merged: IndexMap<String, String> = IndexMap::new();
        for k in ["heading_views", "heading_pagination", "heading_list"] {
            if let Some(v) = out.get(k) {
                merged.insert(k.into(), v.clone());
            }
        }
        for (k, v) in out {
            merged.entry(k).or_insert(v);
        }
        self.screen_reader_content = merged;
    }
    /// `remove_screen_reader_content()`.
    pub fn remove_screen_reader_content(&mut self) {
        self.screen_reader_content.clear();
    }
    /// `is_block_editor( $set )`.
    pub fn set_block_editor(&mut self, set: bool) {
        self.is_block_editor = set;
    }
}

/// `WP_Screen::get( $hook_name )`.
pub fn wp_screen_get(ctx: &Ctx, hook_name: &str) -> RfResult<ScreenRef> {
    let mut id = String::new();
    let mut post_type: Option<String> = None;
    let mut post_type_false = false;
    let mut taxonomy: Option<String> = None;
    let mut taxonomy_false = false;
    let mut in_admin = String::new();
    let mut action = String::new();
    let mut is_block_editor = false;
    let mut post_id: u64 = 0;
    if !hook_name.is_empty() {
        id = hook_name.to_string();
    } else {
        let hs = ctx.env().hook_suffix.clone();
        if !hs.is_empty() {
            id = hs;
        }
    }
    if !hook_name.is_empty() && rf_models::post_types::post_type_exists(ctx, hook_name) {
        post_type = Some(id.clone());
        id = "post".into();
    } else {
        if id.ends_with(".php") {
            id.truncate(id.len() - 4);
        }
        if ["post-new", "link-add", "media-new", "user-new"].contains(&id.as_str()) {
            id.truncate(id.len() - 4);
            action = "add".into();
        }
    }
    if post_type.is_none() && !hook_name.is_empty() {
        if let Some(s) = id.strip_suffix("-network") {
            id = s.to_string();
            in_admin = "network".into();
        } else if let Some(s) = id.strip_suffix("-user") {
            id = s.to_string();
            in_admin = "user".into();
        }
        id = sanitize_key(ctx, &id);
        if id != "edit-comments" && id != "edit-tags" && id.starts_with("edit-") {
            let maybe = id[5..].to_string();
            if rf_models::taxonomies::taxonomy_exists(ctx, &maybe) {
                id = "edit-tags".into();
                taxonomy = Some(maybe);
            } else if rf_models::post_types::post_type_exists(ctx, &maybe) {
                id = "edit".into();
                post_type = Some(maybe);
            }
        }
        if in_admin.is_empty() {
            in_admin = "site".into();
        }
    } else {
        let env = ctx.env();
        in_admin = if env.is_network_admin {
            "network".into()
        } else if env.is_user_admin {
            "user".into()
        } else {
            "site".into()
        };
    }
    if id == "index" {
        id = "dashboard".into();
    } else if id == "front" {
        in_admin = String::new();
    }
    let base = id.clone();
    if hook_name.is_empty() {
        if let Some(pt) = ctx.req.param("post_type") {
            if rf_models::post_types::post_type_exists(ctx, pt) {
                post_type = Some(pt.to_string());
            } else {
                post_type = None;
                post_type_false = true;
            }
        }
        if let Some(t) = ctx.req.param("taxonomy") {
            if rf_models::taxonomies::taxonomy_exists(ctx, t) {
                taxonomy = Some(t.to_string());
            } else {
                taxonomy = None;
                taxonomy_false = true;
            }
        }
        match base.as_str() {
            "post" => {
                let get_post = ctx.req.get.get("post").map(rf_core::php::value_intval);
                let post_id_post = ctx.req.post.get("post_ID").map(rf_core::php::value_intval);
                if let (Some(g), Some(p)) = (get_post, post_id_post)
                    && g != p
                {
                    return Err(rf_auth::die::wp_die(
                        ctx,
                        __(ctx, "A post ID mismatch has been detected."),
                        &__(ctx, "Sorry, you are not allowed to edit this item."),
                        400u16,
                    ));
                }
                post_id = get_post.or(post_id_post).unwrap_or(0).max(0) as u64;
                if post_id > 0
                    && let Ok(Some(post)) = rf_models::posts::get_post(ctx, post_id)
                {
                    post_type = Some(post.post_type.clone());
                    post_type_false = false;
                    let replace = apply_filters(ctx, "replace_editor", Value::Bool(false), &[post.to_value()]);
                    if !truthy(&replace) {
                        is_block_editor = rf_models::posts::use_block_editor_for_post(ctx, post_id).unwrap_or(false);
                    }
                }
            }
            "edit-tags" | "term" => {
                let tax = taxonomy.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| "post_tag".into());
                if post_type.is_none() && !post_type_false && rf_models::taxonomies::is_object_in_taxonomy(ctx, "post", &tax) {
                    post_type = Some("post".into());
                }
            }
            "upload" => {
                post_type = Some("attachment".into());
                post_type_false = false;
            }
            _ => {}
        }
    }
    match base.as_str() {
        "post" => {
            if post_type.is_none() && !post_type_false {
                post_type = Some("post".into());
            }
            if post_id == 0 {
                is_block_editor = rf_models::posts::use_block_editor_for_post_type(ctx, post_type.as_deref().unwrap_or(""));
            }
            id = post_type.clone().unwrap_or_default();
        }
        "edit" => {
            if post_type.is_none() && !post_type_false {
                post_type = Some("post".into());
            }
            id = format!("{id}-{}", post_type.clone().unwrap_or_default());
        }
        "edit-tags" | "term" => {
            if taxonomy.is_none() && !taxonomy_false {
                taxonomy = Some("post_tag".into());
            }
            if post_type.is_none() && !post_type_false {
                post_type = Some("post".into());
                if let Some(pt) = ctx.req.param("post_type")
                    && rf_models::post_types::post_type_exists(ctx, pt)
                {
                    post_type = Some(pt.to_string());
                }
            }
            id = format!("edit-{}", taxonomy.clone().unwrap_or_default());
        }
        _ => {}
    }
    let mut base = base;
    if in_admin == "network" {
        id.push_str("-network");
        base.push_str("-network");
    } else if in_admin == "user" {
        id.push_str("-user");
        base.push_str("-user");
    }
    let st = state(ctx);
    let existing = st.borrow().registry.get(&id).cloned();
    let screen = match existing {
        Some(s) => {
            let cur = st.borrow().current.clone();
            if cur.is_some_and(|c| Rc::ptr_eq(&c, &s)) {
                return Ok(s);
            }
            s
        }
        None => Rc::new(RefCell::new(WpScreen { id: id.clone(), ..Default::default() })),
    };
    {
        let mut s = screen.borrow_mut();
        s.base = base;
        s.action = action;
        s.post_type = post_type.unwrap_or_default();
        s.taxonomy = taxonomy.unwrap_or_default();
        s.is_user = in_admin == "user";
        s.is_network = in_admin == "network";
        s.in_admin = in_admin;
        s.is_block_editor = is_block_editor;
    }
    st.borrow_mut().registry.insert(id, screen.clone());
    Ok(screen)
}

/// `WP_Screen::set_current_screen()`: sets `$current_screen`, `$typenow`, `$taxnow` and
/// fires `current_screen`.
pub fn screen_set_current(ctx: &Ctx, screen: &ScreenRef) {
    state(ctx).borrow_mut().current = Some(screen.clone());
    {
        let s = screen.borrow();
        let mut env = ctx.env_mut();
        env.typenow = s.post_type.clone();
        env.taxnow = s.taxonomy.clone();
    }
    let v = screen.borrow().to_value();
    do_action(ctx, "current_screen", &[v]);
}

/// `set_current_screen( $hook_name )`.
pub fn set_current_screen(ctx: &Ctx, hook_name: &str) -> RfResult<()> {
    let s = wp_screen_get(ctx, hook_name)?;
    screen_set_current(ctx, &s);
    Ok(())
}

/// `get_current_screen()`.
pub fn get_current_screen(ctx: &Ctx) -> Option<ScreenRef> {
    state(ctx).borrow().current.clone()
}

/// `convert_to_screen( $hook_name )`.
pub fn convert_to_screen(ctx: &Ctx, hook_name: &str) -> ScreenRef {
    match wp_screen_get(ctx, hook_name) {
        Ok(s) => s,
        Err(_) => Rc::new(RefCell::new(WpScreen { id: hook_name.to_string(), ..Default::default() })),
    }
}

/// `add_screen_option( $option, $args )`.
pub fn add_screen_option(ctx: &Ctx, option: &str, args: Value) {
    if let Some(s) = get_current_screen(ctx) {
        s.borrow_mut().add_option(option, args);
    }
}

/// `WP_Screen::add_old_compat_help()`.
pub fn add_old_compat_help(ctx: &Ctx, screen_id: &str, help: &str) {
    state(ctx).borrow_mut().old_compat_help.insert(screen_id.to_string(), help.to_string());
}

/// `get_column_headers( $screen )` — `manage_{$screen->id}_columns` (cached per id).
pub fn get_column_headers(ctx: &Ctx, screen_id: &str) -> IndexMap<String, String> {
    let cached = state(ctx).borrow().column_headers.get(screen_id).cloned();
    let v = match cached {
        Some(v) => v,
        None => {
            let v = apply_filters(ctx, &format!("manage_{screen_id}_columns"), Value::Array(vec![]), &[]);
            state(ctx).borrow_mut().column_headers.insert(screen_id.to_string(), v.clone());
            v
        }
    };
    value_to_str_map(&v)
}

/// Clear the `get_column_headers()` cache for a screen (tests / re-registration).
pub fn reset_column_headers(ctx: &Ctx, screen_id: &str) {
    state(ctx).borrow_mut().column_headers.shift_remove(screen_id);
}

/// A PHP array of strings as an ordered map.
pub fn value_to_str_map(v: &Value) -> IndexMap<String, String> {
    match v {
        Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), to_php_string(v))).collect(),
        _ => IndexMap::new(),
    }
}

/// A PHP array of strings as a list of values.
pub fn value_to_str_list(v: &Value) -> Vec<String> {
    match v {
        Value::Object(m) => m.values().map(to_php_string).collect(),
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `get_hidden_columns( $screen )`.
pub fn get_hidden_columns(ctx: &Ctx, screen: &ScreenRef) -> Vec<String> {
    let id = screen.borrow().id.clone();
    let hidden = rf_models::users::get_user_option(ctx, &format!("manage{id}columnshidden"), 0);
    let use_defaults = !matches!(hidden, Value::Array(_) | Value::Object(_));
    let sv = screen.borrow().to_value();
    let hidden = if use_defaults {
        apply_filters(ctx, "default_hidden_columns", Value::Array(vec![]), std::slice::from_ref(&sv))
    } else {
        hidden
    };
    value_to_str_list(&apply_filters(ctx, "hidden_columns", hidden, &[sv, Value::Bool(use_defaults)]))
}

/// `get_hidden_meta_boxes( $screen )`.
pub fn get_hidden_meta_boxes(ctx: &Ctx, screen: &ScreenRef) -> Vec<String> {
    let (id, base, post_type) = {
        let s = screen.borrow();
        (s.id.clone(), s.base.clone(), s.post_type.clone())
    };
    let hidden = rf_models::users::get_user_option(ctx, &format!("metaboxhidden_{id}"), 0);
    let use_defaults = !matches!(hidden, Value::Array(_) | Value::Object(_));
    let sv = screen.borrow().to_value();
    let hidden = if use_defaults {
        let mut h: Vec<&str> = Vec::new();
        if base == "post" {
            if ["post", "page", "attachment"].contains(&post_type.as_str()) {
                h = vec!["slugdiv", "trackbacksdiv", "postcustom", "postexcerpt", "commentstatusdiv", "commentsdiv", "authordiv", "revisionsdiv"];
            } else {
                h = vec!["slugdiv"];
            }
        }
        apply_filters(ctx, "default_hidden_meta_boxes", json!(h), std::slice::from_ref(&sv))
    } else {
        hidden
    };
    value_to_str_list(&apply_filters(ctx, "hidden_meta_boxes", hidden, &[sv, Value::Bool(use_defaults)]))
}

/// `meta_box_prefs( $screen )`.
pub fn meta_box_prefs(ctx: &Ctx, screen: &ScreenRef) {
    let id = screen.borrow().id.clone();
    let boxes = crate::template::meta_boxes_for(ctx, &id);
    let Some(boxes) = boxes else { return };
    if boxes.is_empty() {
        return;
    }
    let hidden = get_hidden_meta_boxes(ctx, screen);
    for (_context, prios) in boxes.iter() {
        for priority in ["high", "core", "default", "low"] {
            let Some(list) = prios.get(priority) else { continue };
            for b in list.values() {
                let Some(b) = b else { continue };
                if b.title.is_empty() {
                    continue;
                }
                if b.id == "submitdiv" || b.id == "linksubmitdiv" {
                    continue;
                }
                let mut widget_title = b.title.clone();
                if let Some(bn) = b.args.get("__widget_basename") {
                    widget_title = to_php_string(bn);
                }
                let is_hidden = hidden.contains(&b.id);
                ctx.echo(&format!(
                    "<label for=\"{0}-hide\"><input class=\"hide-postbox-tog\" name=\"{0}-hide\" type=\"checkbox\" id=\"{0}-hide\" value=\"{0}\" {1} />{2}</label>",
                    esc_attr(ctx, &b.id),
                    checked_bool(!is_hidden),
                    widget_title
                ));
            }
        }
    }
}

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// `WP_Screen::show_screen_options()`.
pub fn show_screen_options(ctx: &Ctx, screen: &ScreenRef) -> bool {
    if let Some(b) = screen.borrow().show_screen_options {
        return b;
    }
    let (id, base) = {
        let s = screen.borrow();
        (s.id.clone(), s.base.clone())
    };
    let columns = get_column_headers(ctx, &id);
    let has_boxes = crate::template::meta_boxes_for(ctx, &id).is_some_and(|b| !b.is_empty());
    let mut show = has_boxes || !columns.is_empty() || screen.borrow().get_option("per_page").is_some_and(truthy);
    let mut settings = String::new();
    if base == "post" {
        settings = format!(
            "<fieldset class=\"editor-expand hidden\"><legend>{}</legend><label for=\"editor-expand-toggle\"><input type=\"checkbox\" id=\"editor-expand-toggle\"{} />{}</label></fieldset>",
            __(ctx, "Additional settings"),
            checked(&crate::usersettings::get_user_setting(ctx, "editor_expand", "on"), "on"),
            __(ctx, "Enable full-height editor and distraction-free functionality.")
        );
    }
    let sv = screen.borrow().to_value();
    let settings = to_php_string(&apply_filters(ctx, "screen_settings", Value::String(settings), std::slice::from_ref(&sv)));
    if !settings.is_empty() || !screen.borrow().options.is_empty() {
        show = true;
    }
    let show = truthy(&apply_filters(ctx, "screen_options_show_screen", Value::Bool(show), &[sv]));
    let mut s = screen.borrow_mut();
    s.screen_settings = settings;
    s.show_screen_options = Some(show);
    show
}

/// `WP_Screen::render_screen_meta()`.
pub fn render_screen_meta(ctx: &Ctx, screen: &ScreenRef) {
    let id = screen.borrow().id.clone();
    let st = state(ctx);
    let mut old_help = st.borrow().old_compat_help.get(&id).cloned().unwrap_or_default();
    if has_filter(ctx, "contextual_help") {
        let sv = screen.borrow().to_value();
        old_help = to_php_string(&apply_filters(ctx, "contextual_help", Value::String(old_help), &[json!(id), sv]));
    }
    if old_help.is_empty() && screen.borrow().help_tabs.is_empty() {
        let default_help = to_php_string(&apply_filters(ctx, "default_contextual_help", Value::String(String::new()), &[]));
        if !default_help.is_empty() {
            old_help = format!("<p>{default_help}</p>");
        }
    }
    if !old_help.is_empty() {
        screen.borrow_mut().add_help_tab(ctx, HelpTab::new("old-contextual-help", &__(ctx, "Overview"), &old_help));
    }
    let help_sidebar = screen.borrow().help_sidebar.clone();
    let mut help_class = "hidden".to_string();
    if help_sidebar.is_empty() {
        help_class.push_str(" no-sidebar");
    }
    e(ctx, "\t\t<div id=\"screen-meta\" class=\"metabox-prefs\">\n\n\t\t\t<div id=\"contextual-help-wrap\" class=\"");
    e(ctx, &esc_attr(ctx, &help_class));
    e(ctx, "\" tabindex=\"-1\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Contextual Help Tab"));
    e(ctx, "\">\n\t\t\t\t<div id=\"contextual-help-back\"></div>\n\t\t\t\t<div id=\"contextual-help-columns\">\n\t\t\t\t\t<div class=\"contextual-help-tabs\">\n\t\t\t\t\t\t<ul>\n\t\t\t\t\t\t");
    let tabs = screen.borrow().get_help_tabs();
    let mut class = " class=\"active\"";
    for tab in &tabs {
        let link_id = format!("tab-link-{}", tab.id);
        let panel_id = format!("tab-panel-{}", tab.id);
        e(ctx, "\n\t\t\t\t\t\t\t<li id=\"");
        e(ctx, &esc_attr(ctx, &link_id));
        e(ctx, "\"");
        e(ctx, class);
        e(ctx, ">\n\t\t\t\t\t\t\t\t<a href=\"");
        e(ctx, &esc_url(ctx, &format!("#{panel_id}")));
        e(ctx, "\" aria-controls=\"");
        e(ctx, &esc_attr(ctx, &panel_id));
        e(ctx, "\">\n\t\t\t\t\t\t\t\t\t");
        e(ctx, &esc_html(ctx, &tab.title));
        e(ctx, "\t\t\t\t\t\t\t\t</a>\n\t\t\t\t\t\t\t</li>\n\t\t\t\t\t\t\t");
        class = "";
    }
    e(ctx, "\t\t\t\t\t\t</ul>\n\t\t\t\t\t</div>\n\n\t\t\t\t\t");
    if !help_sidebar.is_empty() {
        e(ctx, "\t\t\t\t\t<div class=\"contextual-help-sidebar\">\n\t\t\t\t\t\t");
        e(ctx, &help_sidebar);
        e(ctx, "\t\t\t\t\t</div>\n\t\t\t\t\t");
    }
    e(ctx, "\n\t\t\t\t\t<div class=\"contextual-help-tabs-wrap\">\n\t\t\t\t\t\t");
    let mut classes = "help-tab-content active";
    for tab in &tabs {
        let panel_id = format!("tab-panel-{}", tab.id);
        e(ctx, "\n\t\t\t\t\t\t\t<div id=\"");
        e(ctx, &esc_attr(ctx, &panel_id));
        e(ctx, "\" class=\"");
        e(ctx, classes);
        e(ctx, "\">\n\t\t\t\t\t\t\t\t");
        e(ctx, &tab.content);
        if let Some(cb) = &tab.callback {
            cb(ctx, screen, tab);
        }
        e(ctx, "\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t");
        classes = "help-tab-content";
    }
    e(ctx, "\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t");
    // Layout columns.
    let sv = screen.borrow().to_value();
    let columns = apply_filters(ctx, "screen_layout_columns", Value::Array(vec![]), &[json!(id), sv]);
    if let Some(max) = columns.get(&id).filter(|_| truthy(&columns)) {
        screen.borrow_mut().add_option("layout_columns", json!({"max": max}));
    }
    if screen.borrow().get_option("layout_columns").is_some_and(truthy) {
        let cols = rf_core::php::value_intval(&rf_models::users::get_user_option(ctx, &format!("screen_layout_{id}"), 0));
        let layout_default = screen.borrow().get_option_key("layout_columns", "default").map(rf_core::php::value_intval).unwrap_or(0);
        let cols = if cols == 0 && layout_default != 0 { layout_default } else { cols };
        screen.borrow_mut().columns = cols;
    }
    st.borrow_mut().screen_layout_columns = screen.borrow().columns;
    if show_screen_options(ctx, screen) {
        render_screen_options(ctx, screen, true);
    }
    e(ctx, "\t\t</div>\n\t\t");
    let has_tabs = !screen.borrow().help_tabs.is_empty();
    if !has_tabs && !show_screen_options(ctx, screen) {
        return;
    }
    e(ctx, "\t\t<div id=\"screen-meta-links\">\n\t\t");
    if show_screen_options(ctx, screen) {
        e(ctx, "\t\t\t<div id=\"screen-options-link-wrap\" class=\"hide-if-no-js screen-meta-toggle\">\n\t\t\t<button type=\"button\" id=\"show-settings-link\" class=\"button button-compact show-settings\" aria-controls=\"screen-options-wrap\" aria-expanded=\"false\">");
        e(ctx, &__(ctx, "Screen Options"));
        e(ctx, "</button>\n\t\t\t</div>\n\t\t\t");
    }
    if has_tabs {
        e(ctx, "\t\t\t<div id=\"contextual-help-link-wrap\" class=\"hide-if-no-js screen-meta-toggle\">\n\t\t\t<button type=\"button\" id=\"contextual-help-link\" class=\"button button-compact show-settings\" aria-controls=\"contextual-help-wrap\" aria-expanded=\"false\">");
        e(ctx, &__(ctx, "Help"));
        e(ctx, "</button>\n\t\t\t</div>\n\t\t");
    }
    e(ctx, "\t\t</div>\n\t\t");
}

/// `WP_Screen::render_screen_options( array( 'wrap' => $wrap ) )`.
pub fn render_screen_options(ctx: &Ctx, screen: &ScreenRef, wrap: bool) {
    let (mut wrapper_start, mut wrapper_end, mut form_start, mut form_end) = (String::new(), String::new(), String::new(), String::new());
    if wrap {
        wrapper_start = format!("<div id=\"screen-options-wrap\" class=\"hidden\" tabindex=\"-1\" aria-label=\"{}\">", esc_attr__(ctx, "Screen Options Tab"));
        wrapper_end = "</div>".into();
    }
    if screen.borrow().base != "widgets" {
        form_start = "\n<form id='adv-settings' method='post'>\n".into();
        form_end = format!("\n{}\n</form>\n", rf_auth::nonces::wp_nonce_field(ctx, "screen-options-nonce", "screenoptionnonce", false));
    }
    e(ctx, &format!("{wrapper_start}{form_start}"));
    render_meta_boxes_preferences(ctx, screen);
    render_list_table_columns_preferences(ctx, screen);
    render_screen_layout(ctx, screen);
    render_per_page_options(ctx, screen);
    render_view_mode(ctx, screen);
    let settings = screen.borrow().screen_settings.clone();
    e(ctx, &settings);
    let sv = screen.borrow().to_value();
    let show_button = truthy(&apply_filters(ctx, "screen_options_show_submit", Value::Bool(false), &[sv]));
    if show_button {
        crate::template::submit_button(ctx, &__(ctx, "Apply"), "primary", "screen-options-apply", true, None);
    }
    e(ctx, &format!("{form_end}{wrapper_end}"));
}

/// `WP_Screen::render_meta_boxes_preferences()`.
pub fn render_meta_boxes_preferences(ctx: &Ctx, screen: &ScreenRef) {
    let id = screen.borrow().id.clone();
    if crate::template::meta_boxes_for(ctx, &id).is_none() {
        return;
    }
    e(ctx, "\t\t<fieldset class=\"metabox-prefs\">\n\t\t<legend>");
    e(ctx, &__(ctx, "Screen elements"));
    e(ctx, "</legend>\n\t\t<p>\n\t\t\t");
    e(ctx, &__(ctx, "Some screen elements can be shown or hidden by using the checkboxes."));
    e(ctx, "\t\t\t");
    e(ctx, &__(ctx, "Expand or collapse the elements by clicking on their headings, and arrange them by dragging their headings or by clicking on the up and down arrows."));
    e(ctx, "\t\t</p>\n\t\t<div class=\"metabox-prefs-container\">\n\t\t");
    meta_box_prefs(ctx, screen);
    if id == "dashboard" && has_filter(ctx, "welcome_panel") && can(ctx, "edit_theme_options") {
        let uid = ctx.current_user_id();
        let welcome_checked: bool = if let Some(w) = ctx.req.get.get("welcome") {
            let checked = truthy(w);
            let _ = rf_models::users::update_user_meta(ctx, uid, "show_welcome_panel", json!(if checked { 1 } else { 0 }));
            checked
        } else {
            let wc = rf_core::php::value_intval(&rf_models::users::get_user_meta(ctx, uid, "show_welcome_panel", true));
            if wc == 2 && rf_models::users::wp_get_current_user(ctx).user_email != opt(ctx, "admin_email") {
                false
            } else {
                wc != 0
            }
        };
        e(ctx, "<label for=\"wp_welcome_panel-hide\">");
        e(ctx, &format!("<input type=\"checkbox\" id=\"wp_welcome_panel-hide\"{} />", checked_bool(welcome_checked)));
        e(ctx, &format!("{}</label>\n", _x(ctx, "Welcome", "Welcome panel")));
    }
    e(ctx, "\t\t</div>\n\t\t</fieldset>\n\t\t");
}

/// `WP_Screen::render_list_table_columns_preferences()`.
pub fn render_list_table_columns_preferences(ctx: &Ctx, screen: &ScreenRef) {
    let id = screen.borrow().id.clone();
    let columns = get_column_headers(ctx, &id);
    let hidden = get_hidden_columns(ctx, screen);
    if columns.is_empty() {
        return;
    }
    let legend = columns.get("_title").filter(|t| !t.is_empty()).cloned().unwrap_or_else(|| __(ctx, "Columns"));
    e(ctx, "\t\t<fieldset class=\"metabox-prefs\">\n\t\t<legend>");
    e(ctx, &legend);
    e(ctx, "</legend>\n\t\t");
    let special = ["_title", "cb", "comment", "media", "name", "title", "username", "blogname"];
    for (column, title) in &columns {
        if special.contains(&column.as_str()) || title.is_empty() || title == "0" {
            continue;
        }
        let title = wp_strip_all_tags(title);
        let cid = format!("{column}-hide");
        e(ctx, "<label>");
        e(ctx, &format!(
            "<input class=\"hide-column-tog\" name=\"{cid}\" type=\"checkbox\" id=\"{cid}\" value=\"{column}\"{} />",
            checked_bool(!hidden.contains(column))
        ));
        e(ctx, &format!("{title}</label>\n"));
    }
    e(ctx, "\t\t</fieldset>\n\t\t");
}

/// `WP_Screen::render_screen_layout()`.
pub fn render_screen_layout(ctx: &Ctx, screen: &ScreenRef) {
    if !screen.borrow().get_option("layout_columns").is_some_and(truthy) {
        return;
    }
    let cols = screen.borrow().get_columns();
    let num = screen.borrow().get_option_key("layout_columns", "max").map(rf_core::php::value_intval).unwrap_or(0);
    e(ctx, "\t\t<fieldset class='columns-prefs'>\n\t\t<legend class=\"screen-layout\">");
    e(ctx, &__(ctx, "Layout"));
    e(ctx, "</legend>\n\t\t");
    for i in 1..=num {
        e(ctx, "\t\t\t<label class=\"columns-prefs-");
        e(ctx, &i.to_string());
        e(ctx, "\">\n\t\t\t<input type='radio' name='screen_columns' value='");
        e(ctx, &esc_attr(ctx, &i.to_string()));
        e(ctx, "' ");
        e(ctx, &checked(&cols.to_string(), &i.to_string()));
        e(ctx, " />\n\t\t\t");
        e(ctx, &sprintf(&_n(ctx, "%s column", "%s columns", i), &[&number_format_i18n(ctx, i)]));
        e(ctx, "\t\t\t</label>\n\t\t");
    }
    e(ctx, "\t\t</fieldset>\n\t\t");
}

/// `WP_Screen::render_per_page_options()`.
pub fn render_per_page_options(ctx: &Ctx, screen: &ScreenRef) {
    if screen.borrow().get_option("per_page").is_none() {
        return;
    }
    let (id, post_type) = {
        let s = screen.borrow();
        (s.id.clone(), s.post_type.clone())
    };
    let label = screen.borrow().get_option_key("per_page", "label").map(to_php_string);
    let per_page_label = label.unwrap_or_else(|| __(ctx, "Number of items per page:"));
    let mut option = screen.borrow().get_option_key("per_page", "option").map(to_php_string).unwrap_or_default();
    if option.is_empty() {
        option = format!("{id}_per_page").replace('-', "_");
    }
    let mut per_page = rf_core::php::value_intval(&rf_models::users::get_user_option(ctx, &option, 0));
    if per_page < 1 {
        per_page = screen.borrow().get_option_key("per_page", "default").map(rf_core::php::value_intval).unwrap_or(0);
        if per_page == 0 {
            per_page = 20;
        }
    }
    let mut pp = json!(per_page);
    if option == "edit_comments_per_page" {
        let status = ctx.req.param("comment_status").unwrap_or("all").to_string();
        pp = apply_filters(ctx, "comments_per_page", pp, &[json!(status)]);
    } else if option == "categories_per_page" {
        pp = apply_filters(ctx, "edit_categories_per_page", pp, &[]);
    } else {
        pp = apply_filters(ctx, &option, pp, &[]);
    }
    pp = apply_filters(ctx, "edit_posts_per_page", pp, &[json!(post_type)]);
    add_filter(ctx, "screen_options_show_submit", "__return_true", 10, |_, _, _| Value::Bool(true));
    e(ctx, "\t\t<fieldset class=\"screen-options\">\n\t\t<legend>");
    e(ctx, &__(ctx, "Pagination"));
    e(ctx, "</legend>\n\t\t\t");
    if !per_page_label.is_empty() {
        e(ctx, "\t\t\t\t<label for=\"");
        e(ctx, &esc_attr(ctx, &option));
        e(ctx, "\">");
        e(ctx, &per_page_label);
        e(ctx, "</label>\n\t\t\t\t<input type=\"number\" step=\"1\" min=\"1\" max=\"999\" class=\"screen-per-page small-text\" name=\"wp_screen_options[value]\"\n\t\t\t\t\tid=\"");
        e(ctx, &esc_attr(ctx, &option));
        e(ctx, "\"\n\t\t\t\t\tvalue=\"");
        e(ctx, &esc_attr(ctx, &to_php_string(&pp)));
        e(ctx, "\" />\n\t\t\t");
    }
    e(ctx, "\t\t\t\t<input type=\"hidden\" name=\"wp_screen_options[option]\" value=\"");
    e(ctx, &esc_attr(ctx, &option));
    e(ctx, "\" />\n\t\t</fieldset>\n\t\t");
}

/// `$mode` (list table view mode) for the current request.
#[derive(Default)]
pub struct ViewMode(pub Option<String>);

/// `WP_Screen::render_view_mode()`.
pub fn render_view_mode(ctx: &Ctx, screen: &ScreenRef) {
    let Some(cur) = get_current_screen(ctx) else { return };
    let (base, post_type) = {
        let s = cur.borrow();
        (s.base.clone(), s.post_type.clone())
    };
    if base != "edit" && base != "edit-comments" {
        return;
    }
    let types = rf_models::post_types::get_post_types(ctx, &json!({"show_ui": true}), "and");
    let types = value_to_str_list(&apply_filters(ctx, "view_mode_post_types", json!(types), &[]));
    if base == "edit" && !types.contains(&screen.borrow().post_type) {
        let _ = post_type;
        return;
    }
    let mode = {
        let st = ctx.st::<ViewMode>();
        let cur = st.borrow().0.clone();
        match cur {
            Some(m) => m,
            None => {
                let m = crate::usersettings::get_user_setting(ctx, "posts_list_mode", "list");
                st.borrow_mut().0 = Some(m.clone());
                m
            }
        }
    };
    add_filter(ctx, "screen_options_show_submit", "__return_true", 10, |_, _, _| Value::Bool(true));
    e(ctx, "\t\t<fieldset class=\"metabox-prefs view-mode\">\n\t\t\t<legend>");
    e(ctx, &__(ctx, "View mode"));
    e(ctx, "</legend>\n\t\t\t<label for=\"list-view-mode\">\n\t\t\t\t<input id=\"list-view-mode\" type=\"radio\" name=\"mode\" value=\"list\" ");
    e(ctx, &checked("list", &mode));
    e(ctx, " />\n\t\t\t\t");
    e(ctx, &__(ctx, "Compact view"));
    e(ctx, "\t\t\t</label>\n\t\t\t<label for=\"excerpt-view-mode\">\n\t\t\t\t<input id=\"excerpt-view-mode\" type=\"radio\" name=\"mode\" value=\"excerpt\" ");
    e(ctx, &checked("excerpt", &mode));
    e(ctx, " />\n\t\t\t\t");
    e(ctx, &__(ctx, "Extended view"));
    e(ctx, "\t\t\t</label>\n\t\t</fieldset>\n\t\t");
}

/// `WP_Screen::render_screen_reader_content( $key, $tag )`.
pub fn render_screen_reader_content(ctx: &Ctx, screen: &ScreenRef, key: &str, tag: &str) {
    let text = screen.borrow().get_screen_reader_text(key).map(str::to_string);
    if let Some(t) = text {
        e(ctx, &format!("<{tag} class='screen-reader-text'>{t}</{tag}>"));
    }
}

/// Map helper: `Map` of a screen for filters that receive `$screen` objects.
pub fn screen_value(ctx: &Ctx) -> Value {
    get_current_screen(ctx).map(|s| s.borrow().to_value()).unwrap_or(Value::Null)
}

#[allow(dead_code)]
fn _unused(_: Map<String, Value>) {}
