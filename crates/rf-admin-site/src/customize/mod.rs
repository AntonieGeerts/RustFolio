//! `wp-admin/customize.php` — the Customizer controls page — with the subset of
//! `WP_Customize_Manager` (and its panels, sections, controls, settings and
//! `WP_Customize_Nav_Menus`) it needs.
//!
//! Ported: the theme to customize (`_wp_customize_include()`, `setup_theme()`,
//! `start_previewing_theme()`: `?theme=` previews an installed theme), changeset discovery (`establish_loaded_changeset()`), `register_controls()`,
//! `WP_Customize_Nav_Menus::customize_register()` (locations / "New Menu"),
//! `prepare_controls()`, the control scripts and styles, every `print_template()` /
//! static JS template, `customize_pane_settings()` and the page markup. Not ported (see the
//! crate docs, "Limits"): the preview iframe
//! front end (`customize_preview_init()`), saving (`customize_save` & co.), starter
//! content, widgets (block themes never load that component), classic menus' sections and
//! items, the custom header image control and the scheduled-changeset auto-publish.

pub mod templates;

use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{add_action, apply_filters, do_action, has_filter_id};
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Response, RfResult, Value, json};
use std::sync::Arc;

// =========================================================================================
// Pluggable slot.

/// `get_registered_nav_menus()` callback: location slug => description.
pub type RegisteredNavMenusFn = Arc<dyn Fn(&Ctx) -> IndexMap<String, String> + Send + Sync>;

/// `get_registered_nav_menus()` provider. The nav-menu registry lives in a wave-3 crate
/// (rf-widgets); register an implementation at boot (see the crate's "Wiring" docs).
/// Without one the theme is treated as registering no menu locations.
#[derive(Default, Clone)]
pub struct CustomizeNavMenusSlot {
    pub registered_nav_menus: Option<RegisteredNavMenusFn>,
}

pub(crate) fn get_registered_nav_menus(ctx: &Ctx) -> IndexMap<String, String> {
    match ctx.reg::<CustomizeNavMenusSlot>().and_then(|s| s.registered_nav_menus.clone()) {
        Some(f) => f(ctx),
        None => IndexMap::new(),
    }
}

// =========================================================================================
// Data model.

/// A `WP_Customize_Setting`.
#[derive(Clone, Debug)]
pub struct Setting {
    pub id: String,
    /// `$type`: `theme_mod`, `option`, `custom_css`.
    pub kind: String,
    pub default: Value,
    pub transport: String,
    pub capability: String,
    pub theme_supports: Vec<String>,
    pub dirty: bool,
    /// `sanitize_js_callback` is `maybe_hash_hex_color`.
    pub hash_hex_color: bool,
}

impl Setting {
    fn new(id: &str) -> Self {
        Setting {
            id: id.into(),
            kind: "theme_mod".into(),
            default: json!(""),
            transport: "refresh".into(),
            capability: "edit_theme_options".into(),
            theme_supports: Vec::new(),
            dirty: false,
            hash_hex_color: false,
        }
    }
    fn kind(mut self, k: &str) -> Self {
        self.kind = k.into();
        self
    }
    fn cap(mut self, c: &str) -> Self {
        self.capability = c.into();
        self
    }
    fn default(mut self, v: Value) -> Self {
        self.default = v;
        self
    }
    fn transport(mut self, t: &str) -> Self {
        self.transport = t.into();
        self
    }
    fn supports(mut self, s: &[&str]) -> Self {
        self.theme_supports = s.iter().map(|x| x.to_string()).collect();
        self
    }
}

/// The class-specific part of a control.
#[derive(Clone, Debug)]
pub enum ControlClass {
    /// `WP_Customize_Control` (server-rendered `render_content()`).
    Base,
    Color,
    /// Media family: `mime_type`, `(width, height, flex_width, flex_height)` for cropped.
    Media { mime_type: String, cropped: Option<[i64; 4]> },
    CodeEditor { code_type: String },
    /// Controls whose markup isn't ported (custom header image, background position);
    /// only ever shown for classic themes with the matching theme support.
    Other,
}

/// A `WP_Customize_Control`.
#[derive(Clone, Debug)]
pub struct Control {
    pub id: String,
    pub instance_number: i64,
    pub kind: String,
    pub section: String,
    pub priority: i64,
    pub label: String,
    pub description: String,
    /// `(key, setting id)`.
    pub settings: Vec<(String, String)>,
    pub choices: Vec<(String, String)>,
    pub input_attrs: Vec<(String, String)>,
    pub allow_addition: bool,
    pub capability: String,
    pub class: ControlClass,
}

/// A `WP_Customize_Section`.
#[derive(Clone, Debug)]
pub struct Section {
    pub id: String,
    pub instance_number: i64,
    pub title: String,
    pub description: String,
    pub priority: i64,
    pub panel: String,
    pub capability: String,
    pub theme_supports: Vec<String>,
    pub kind: String,
    pub description_hidden: bool,
    /// `active_callback` is `has_published_pages`.
    pub needs_published_pages: bool,
    /// `WP_Customize_Themes_Section` (`action`, `filter_type`).
    pub themes: Option<(String, String)>,
}

/// A `WP_Customize_Panel`.
#[derive(Clone, Debug)]
pub struct Panel {
    pub id: String,
    pub instance_number: i64,
    pub title: String,
    pub description: String,
    pub priority: i64,
    pub capability: String,
    pub kind: String,
}

/// Per-request `WP_Customize_Manager` state.
#[derive(Default)]
pub struct Manager {
    panel_count: i64,
    section_count: i64,
    control_count: i64,
    pub settings: IndexMap<String, Setting>,
    pub controls: IndexMap<String, Control>,
    pub sections: IndexMap<String, Section>,
    pub panels: IndexMap<String, Panel>,
    /// After `prepare_controls()`: panel id → its sections (sorted).
    pub panel_sections: IndexMap<String, Vec<String>>,
    pub changeset_uuid: String,
    pub changeset_post: Option<rf_models::Post>,
    /// `unsanitized_post_values()` (`setting id → value`): stashed theme mods and the
    /// changeset's values.
    pub post_values: Map<String, Value>,
    /// `autosaved()` (`customize_autosaved=on`).
    pub autosaved: bool,
    pub preview_url: String,
    pub return_url: String,
    pub autofocus: Map<String, Value>,
    /// `WP_Customize_Code_Editor_Control::$editor_settings` of the `custom_css` control.
    pub editor_settings: Value,
}

fn mgr(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<Manager>> {
    ctx.st::<Manager>()
}

/// `++WP_Customize_Control::$instance_count` for a temporary control (templates).
pub(crate) fn next_control_instance(ctx: &Ctx) -> i64 {
    let m = mgr(ctx);
    let mut m = m.borrow_mut();
    m.control_count += 1;
    m.control_count
}

pub(crate) fn theme_supports(ctx: &Ctx, feature: &str) -> bool {
    rf_theme::supports::current_theme_supports(ctx, feature, &[])
}

fn theme_supports_list(ctx: &Ctx, list: &[String]) -> bool {
    match list.split_first() {
        None => true,
        Some((f, rest)) => {
            let args: Vec<Value> = rest.iter().map(|a| json!(a)).collect();
            rf_theme::supports::current_theme_supports(ctx, f, &args)
        }
    }
}

/// The theme part of `WP_Customize_Manager` (per request): set by
/// [`wp_customize_include`] for customize.php.
#[derive(Default, Clone)]
pub struct ThemePreview {
    /// `$original_stylesheet`: `get_stylesheet()` when the manager was constructed.
    pub original_stylesheet: String,
    /// `theme()->get_stylesheet()` / `get_template()` of the customized theme.
    pub stylesheet: String,
    pub template: String,
    /// `theme()->display( 'Name' )`.
    pub name: String,
    /// `theme()->errors()->get_error_message()`.
    pub error: Option<String>,
    /// `is_preview()`.
    pub previewing: bool,
}

fn preview_state(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<Option<ThemePreview>>> {
    ctx.st::<Option<ThemePreview>>()
}

/// `is_theme_active()`: the customized theme is the active one (always true outside
/// customize.php).
pub fn is_theme_active(ctx: &Ctx) -> bool {
    preview_state(ctx).borrow().as_ref().is_none_or(|p| p.stylesheet == p.original_stylesheet)
}

/// `_wp_customize_include()` (on `plugins_loaded`) for the customize.php admin page: the
/// theme of `WP_Customize_Manager::__construct()` (`theme` request argument) and its
/// `setup_theme` callback (`WP_Customize_Manager::setup_theme()`).
pub fn wp_customize_include(ctx: &Ctx) {
    if !(ctx.is_admin() && ctx.env().pagenow == "customize.php") {
        return;
    }
    let original_stylesheet = rf_theme::dirs::get_stylesheet(ctx);
    let requested = req(ctx, "theme").or_else(|| req(ctx, "customize_theme")).filter(|t| validate_file(t, &[]) == 0).unwrap_or_default();
    let theme = rf_theme::themes::wp_get_theme(ctx, &requested, "");
    let preview = ThemePreview {
        original_stylesheet,
        stylesheet: theme.get_stylesheet().to_string(),
        template: theme.get_template().to_string(),
        name: vs(&theme.display(ctx, "Name", true, true)),
        error: theme.errors().map(|e| e.get_error_message().to_string()),
        previewing: false,
    };
    *preview_state(ctx).borrow_mut() = Some(preview);
    add_action(ctx, "setup_theme", "WP_Customize_Manager::setup_theme", 10, |ctx, _| setup_theme(ctx));
}

/// The theme checks of `WP_Customize_Manager::setup_theme()` and
/// `start_previewing_theme()`. The permission, changeset and `validate_current_theme()`
/// checks run in [`customize_php`] (same outcomes; nothing is printed before them).
fn setup_theme(ctx: &Ctx) {
    if !can(ctx, "customize") {
        return;
    }
    if req(ctx, "changeset_uuid").is_some_and(|u| !rf_admin::authorize_application::wp_is_uuid(&sanitize_key(ctx, &u))) {
        return;
    }
    let Some(p) = preview_state(ctx).borrow().clone() else { return };
    if !is_theme_active(ctx) {
        let message = if !can(ctx, "switch_themes") { Some(__(ctx, "Sorry, you are not allowed to edit theme options on this site.")) } else { p.error.clone() };
        if let Some(m) = message {
            // `$this->wp_die( -1, $message )` outside Ajax: `wp_die( $message )`.
            if let rf_core::RfError::Halt(resp) = rf_auth::die::wp_die(ctx, m.as_str(), "", rf_auth::die::DieArgs::default()) {
                ctx.exit(Some(*resp));
            }
            return;
        }
    }
    start_previewing_theme(ctx, &p);
}

/// `start_previewing_theme()`.
fn start_previewing_theme(ctx: &Ctx, p: &ThemePreview) {
    if let Some(state) = preview_state(ctx).borrow_mut().as_mut() {
        if state.previewing {
            return;
        }
        state.previewing = true;
    }
    if p.stylesheet != p.original_stylesheet {
        let (stylesheet, template, name) = (p.stylesheet.clone(), p.template.clone(), p.name.clone());
        let (s1, s2, t1, t2) = (stylesheet.clone(), stylesheet.clone(), template.clone(), template.clone());
        let id = "WP_Customize_Manager::preview";
        rf_core::hooks::add_filter(ctx, "template", id, 10, move |_, _, _| json!(t1));
        rf_core::hooks::add_filter(ctx, "stylesheet", id, 10, move |_, _, _| json!(s1));
        rf_core::hooks::add_filter(ctx, "pre_option_current_theme", id, 10, move |_, _, _| json!(name));
        rf_core::hooks::add_filter(ctx, "pre_option_stylesheet", id, 10, move |_, _, _| json!(s2));
        rf_core::hooks::add_filter(ctx, "pre_option_template", id, 10, move |_, _, _| json!(t2));
        rf_core::hooks::add_filter(ctx, "pre_option_stylesheet_root", id, 10, move |ctx, _, _| {
            rf_theme::dirs::get_raw_theme_root(ctx, &stylesheet, true).map(Value::String).unwrap_or(Value::Bool(false))
        });
        rf_core::hooks::add_filter(ctx, "pre_option_template_root", id, 10, move |ctx, _, _| {
            rf_theme::dirs::get_raw_theme_root(ctx, &template, true).map(Value::String).unwrap_or(Value::Bool(false))
        });
    }
    do_action(ctx, "start_previewing_theme", &[Value::Null]);
}

/// `is_ios()`.
fn is_ios(ctx: &Ctx) -> bool {
    let ua = ctx.req.user_agent();
    wp_is_mobile(ctx) && (ua.contains("iPad") || ua.contains("iPod") || ua.contains("iPhone"))
}

/// `get_document_title_template()`.
fn get_document_title_template(ctx: &Ctx) -> String {
    let tmpl = if is_theme_active(ctx) { __(ctx, "Customize: %s") } else { __(ctx, "Live Preview: %s") };
    rf_formatting::entities::html_entity_decode(&tmpl)
}

/// `branching()`.
pub(crate) fn branching(ctx: &Ctx) -> bool {
    truthy(&apply_filters(ctx, "customize_changeset_branching", json!(false), &[]))
}

pub(crate) fn nav_menus_panel_title(ctx: &Ctx) -> String {
    mgr(ctx).borrow().panels.get("nav_menus").map(|p| p.title.clone()).unwrap_or_default()
}

// =========================================================================================
// Registration.

impl Manager {
    fn add_setting(&mut self, s: Setting) {
        self.settings.insert(s.id.clone(), s);
    }
    fn add_panel(&mut self, id: &str, title: String, description: String, priority: i64, capability: &str, kind: &str) {
        self.panel_count += 1;
        let p = Panel { id: id.into(), instance_number: self.panel_count, title, description, priority, capability: capability.into(), kind: kind.into() };
        self.panels.insert(id.into(), p);
    }
    fn section(&mut self, id: &str, title: String, priority: i64) -> &mut Section {
        self.section_count += 1;
        let s = Section {
            id: id.into(),
            instance_number: self.section_count,
            title,
            description: String::new(),
            priority,
            panel: String::new(),
            capability: "edit_theme_options".into(),
            theme_supports: Vec::new(),
            kind: "default".into(),
            description_hidden: false,
            needs_published_pages: false,
            themes: None,
        };
        self.sections.insert(id.into(), s);
        self.sections.get_mut(id).expect("just inserted")
    }
    fn control(&mut self, id: &str, kind: &str, section: &str, label: String) -> &mut Control {
        self.control_count += 1;
        let c = Control {
            id: id.into(),
            instance_number: self.control_count,
            kind: kind.into(),
            section: section.into(),
            priority: 10,
            label,
            description: String::new(),
            settings: vec![("default".into(), id.into())],
            choices: Vec::new(),
            input_attrs: Vec::new(),
            allow_addition: false,
            capability: String::new(),
            class: ControlClass::Base,
        };
        self.controls.insert(id.into(), c);
        self.controls.get_mut(id).expect("just inserted")
    }
}

fn media_labels(ctx: &Ctx, mime_type: &str) -> Value {
    let base = mime_type.trim_start_matches('/').split('/').next().unwrap_or("");
    match if mime_type.is_empty() { "default" } else { base } {
        "video" => json!({"select": __(ctx, "Select video"), "change": __(ctx, "Change video"), "default": __(ctx, "Default"), "remove": __(ctx, "Remove"), "placeholder": __(ctx, "No video selected"), "frame_title": __(ctx, "Select video"), "frame_button": __(ctx, "Choose video")}),
        "audio" => json!({"select": __(ctx, "Select audio"), "change": __(ctx, "Change audio"), "default": __(ctx, "Default"), "remove": __(ctx, "Remove"), "placeholder": __(ctx, "No audio selected"), "frame_title": __(ctx, "Select audio"), "frame_button": __(ctx, "Choose audio")}),
        "image" => json!({"select": __(ctx, "Select image"), "site_icon": __(ctx, "Select Site Icon"), "change": __(ctx, "Change image"), "default": __(ctx, "Default"), "remove": __(ctx, "Remove"), "placeholder": __(ctx, "No image selected"), "frame_title": __(ctx, "Select image"), "frame_button": __(ctx, "Choose image")}),
        _ => json!({"select": __(ctx, "Select file"), "change": __(ctx, "Change file"), "default": __(ctx, "Default"), "remove": __(ctx, "Remove"), "placeholder": __(ctx, "No file selected"), "frame_title": __(ctx, "Select file"), "frame_button": __(ctx, "Choose file")}),
    }
}

fn support_arg(ctx: &Ctx, feature: &str, arg: &str) -> Value {
    rf_theme::supports::get_theme_support_arg(ctx, feature, arg)
}

/// `WP_Customize_Manager::register_controls()`.
fn register_controls(ctx: &Ctx, m: &mut Manager) {
    let theme = rf_theme::themes::wp_get_theme(ctx, "", "");
    let theme_name = vs(&theme.display(ctx, "Name", true, true));
    m.add_panel(
        "themes",
        theme_name,
        format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "Looking for a theme? You can search or browse the WordPress.org theme directory, install and preview themes, then activate them right here."),
            __(ctx, "While previewing a new theme, you can continue to tailor things like widgets and menus, and explore theme-specific options.")
        ),
        0,
        "switch_themes",
        "themes",
    );
    {
        let s = m.section("installed_themes", __(ctx, "Installed themes"), 0);
        s.kind = "themes".into();
        s.capability = "switch_themes".into();
        s.panel = "themes".into();
        s.themes = Some(("installed".into(), "local".into()));
    }
    {
        let s = m.section("wporg_themes", __(ctx, "WordPress.org themes"), 5);
        s.kind = "themes".into();
        s.capability = "install_themes".into();
        s.panel = "themes".into();
        s.themes = Some(("wporg".into(), "remote".into()));
    }
    m.add_setting(Setting::new("active_theme").cap("switch_themes"));

    // Site Identity.
    m.section("title_tagline", __(ctx, "Site Identity"), 20);
    m.add_setting(Setting::new("blogname").default(opt_value(ctx, "blogname")).kind("option").cap("manage_options"));
    m.control("blogname", "text", "title_tagline", __(ctx, "Site Title"));
    m.add_setting(Setting::new("blogdescription").default(opt_value(ctx, "blogdescription")).kind("option").cap("manage_options"));
    m.control("blogdescription", "text", "title_tagline", __(ctx, "Tagline"));
    if !rf_theme::supports::current_theme_supports(ctx, "custom-header", &[json!("header-text")]) {
        m.add_setting(Setting::new("header_text").supports(&["custom-logo", "header-text"]).default(json!(1)));
        m.control("header_text", "checkbox", "title_tagline", __(ctx, "Display Site Title and Tagline"));
    }
    m.add_setting(Setting::new("site_icon").kind("option").cap("manage_options").transport("postMessage"));
    {
        let c = m.control("site_icon", "site_icon", "title_tagline", __(ctx, "Site Icon"));
        c.description = sprintf(
            &format!("<p>{}</p>", __(ctx, "The Site Icon is what you see in browser tabs, bookmark bars, and within the WordPress mobile apps. It should be square and at least <strong>%1$s by %2$s</strong> pixels.")),
            &["512", "512"],
        );
        c.priority = 60;
        c.class = ControlClass::Media { mime_type: "image".into(), cropped: Some([512, 512, 0, 0]) };
    }
    m.add_setting(Setting::new("custom_logo").supports(&["custom-logo"]).transport("postMessage"));
    {
        let num = |k: &str| rf_core::php::value_intval(&support_arg(ctx, "custom-logo", k)).max(0);
        let dims = [num("width"), num("height"), i64::from(truthy(&support_arg(ctx, "custom-logo", "flex-width"))), i64::from(truthy(&support_arg(ctx, "custom-logo", "flex-height")))];
        let c = m.control("custom_logo", "cropped_image", "title_tagline", __(ctx, "Logo"));
        c.priority = 8;
        c.class = ControlClass::Media { mime_type: "image".into(), cropped: Some(dims) };
    }

    // Colors.
    m.section("colors", __(ctx, "Colors"), 40);
    {
        let mut s = Setting::new("header_textcolor").supports(&["custom-header", "header-text"]).default(support_arg(ctx, "custom-header", "default-text-color"));
        s.hash_hex_color = true;
        m.add_setting(s);
    }
    {
        let c = m.control("display_header_text", "checkbox", "title_tagline", __(ctx, "Display Site Title and Tagline"));
        c.settings = vec![("default".into(), "header_textcolor".into())];
        c.priority = 40;
    }
    m.control("header_textcolor", "color", "colors", __(ctx, "Header Text Color")).class = ControlClass::Color;
    {
        let mut s = Setting::new("background_color").default(support_arg(ctx, "custom-background", "default-color")).supports(&["custom-background"]);
        s.hash_hex_color = true;
        m.add_setting(s);
    }
    m.control("background_color", "color", "colors", __(ctx, "Background Color")).class = ControlClass::Color;

    // Custom Header.
    let video = rf_theme::supports::current_theme_supports(ctx, "custom-header", &[json!("video")]);
    let (title, description) = if video {
        (__(ctx, "Header Media"), format!("<p>{}</p>", __(ctx, "If you add a video, the image will be used as a fallback while the video loads.")))
    } else {
        (__(ctx, "Header Image"), String::new())
    };
    {
        let s = m.section("header_image", title, 60);
        s.description = description;
        s.theme_supports = vec!["custom-header".into()];
    }
    for id in ["header_video", "external_header_video"] {
        m.add_setting(Setting::new(id).supports(&["custom-header", "video"]).transport("postMessage"));
    }
    m.add_setting(Setting::new("header_image").supports(&["custom-header"]));
    m.add_setting(Setting::new("header_image_data").supports(&["custom-header"]));
    {
        let c = m.control("header_video", "media", "header_image", __(ctx, "Header Video"));
        c.class = ControlClass::Media { mime_type: "video".into(), cropped: None };
    }
    {
        let c = m.control("external_header_video", "url", "header_image", String::new());
        c.description = __(ctx, "Or, enter a YouTube URL:");
    }
    {
        let c = m.control("header_image", "header", "header_image", __(ctx, "Header Image"));
        c.settings = vec![("default".into(), "header_image".into()), ("data".into(), "header_image_data".into())];
        c.class = ControlClass::Other;
    }

    // Custom Background.
    m.section("background_image", __(ctx, "Background Image"), 80).theme_supports = vec!["custom-background".into()];
    m.add_setting(Setting::new("background_image").default(support_arg(ctx, "custom-background", "default-image")).supports(&["custom-background"]));
    m.add_setting(Setting::new("background_image_thumb").supports(&["custom-background"]));
    {
        let c = m.control("background_image", "background", "background_image", __(ctx, "Background Image"));
        c.class = ControlClass::Media { mime_type: "image".into(), cropped: None };
    }
    m.add_setting(Setting::new("background_preset").default(support_arg(ctx, "custom-background", "default-preset")).supports(&["custom-background"]));
    {
        let c = m.control("background_preset", "select", "background_image", _x(ctx, "Preset", "Background Preset"));
        c.choices = vec![
            ("default".into(), _x(ctx, "Default", "Default Preset")),
            ("fill".into(), __(ctx, "Fill Screen")),
            ("fit".into(), __(ctx, "Fit to Screen")),
            ("repeat".into(), _x(ctx, "Repeat", "Repeat Image")),
            ("custom".into(), _x(ctx, "Custom", "Custom Preset")),
        ];
    }
    m.add_setting(Setting::new("background_position_x").default(support_arg(ctx, "custom-background", "default-position-x")).supports(&["custom-background"]));
    m.add_setting(Setting::new("background_position_y").default(support_arg(ctx, "custom-background", "default-position-y")).supports(&["custom-background"]));
    {
        let c = m.control("background_position", "background_position", "background_image", __(ctx, "Image Position"));
        c.settings = vec![("x".into(), "background_position_x".into()), ("y".into(), "background_position_y".into())];
        c.class = ControlClass::Other;
    }
    m.add_setting(Setting::new("background_size").default(support_arg(ctx, "custom-background", "default-size")).supports(&["custom-background"]));
    m.control("background_size", "select", "background_image", __(ctx, "Image Size")).choices =
        vec![("auto".into(), _x(ctx, "Original", "Original Size")), ("contain".into(), __(ctx, "Fit to Screen")), ("cover".into(), __(ctx, "Fill Screen"))];
    m.add_setting(Setting::new("background_repeat").default(support_arg(ctx, "custom-background", "default-repeat")).supports(&["custom-background"]));
    m.control("background_repeat", "checkbox", "background_image", __(ctx, "Repeat Background Image"));
    m.add_setting(Setting::new("background_attachment").default(support_arg(ctx, "custom-background", "default-attachment")).supports(&["custom-background"]));
    m.control("background_attachment", "checkbox", "background_image", __(ctx, "Scroll with Page"));

    // Static front page.
    {
        let s = m.section("static_front_page", __(ctx, "Homepage Settings"), 120);
        s.description = __(ctx, "You can choose what&#8217;s displayed on the homepage of your site. It can be posts in reverse chronological order (classic blog), or a fixed/static page. To set a static homepage, you first need to create two Pages. One will become the homepage, and the other will be where your posts are displayed.");
        s.needs_published_pages = true;
    }
    m.add_setting(Setting::new("show_on_front").default(opt_value(ctx, "show_on_front")).cap("manage_options").kind("option"));
    m.control("show_on_front", "radio", "static_front_page", __(ctx, "Your homepage displays")).choices =
        vec![("posts".into(), __(ctx, "Your latest posts")), ("page".into(), __(ctx, "A static page"))];
    for (id, label) in [("page_on_front", __(ctx, "Homepage")), ("page_for_posts", __(ctx, "Posts page"))] {
        m.add_setting(Setting::new(id).kind("option").cap("manage_options"));
        m.control(id, "dropdown-pages", "static_front_page", label).allow_addition = true;
    }

    // Custom CSS.
    let mut d = format!(
        "<p>{}{}</p>",
        __(ctx, "Add your own CSS code here to customize the appearance and layout of your site."),
        sprintf(
            " <a href=\"%1$s\" class=\"external-link\" target=\"_blank\">%2$s<span class=\"screen-reader-text\"> %3$s</span></a>",
            &[&esc_url(ctx, &__(ctx, "https://developer.wordpress.org/advanced-administration/wordpress/css/")), &__(ctx, "Learn more about CSS"), &__(ctx, "(opens in a new tab)")]
        )
    );
    d.push_str(&format!("<p id=\"editor-keyboard-trap-help-1\">{}</p>", __(ctx, "When using a keyboard to navigate:")));
    d.push_str("<ul>");
    d.push_str(&format!("<li id=\"editor-keyboard-trap-help-2\">{}</li>", __(ctx, "In the editing area, the Tab key enters a tab character.")));
    d.push_str(&format!("<li id=\"editor-keyboard-trap-help-3\">{}</li>", __(ctx, "To move away from this area, press the Esc key followed by the Tab key.")));
    d.push_str(&format!("<li id=\"editor-keyboard-trap-help-4\">{}</li>", __(ctx, "Screen reader users: when in forms mode, you may need to press the Esc key twice.")));
    d.push_str("</ul>");
    let uid = current_user_id(ctx);
    if vs(&rf_models::users::get_user_meta(ctx, uid, "syntax_highlighting", true)) != "false" {
        d.push_str("<p>");
        d.push_str(&sprintf(
            &__(ctx, "The edit field automatically highlights code syntax. You can disable this in your <a href=\"%1$s\" %2$s>user profile%3$s</a> to work in plain text mode."),
            &[
                &esc_url(ctx, &rf_admin::links::get_edit_profile_url(ctx, uid, "admin")),
                "class=\"external-link\" target=\"_blank\"",
                &sprintf("<span class=\"screen-reader-text\"> %s</span>", &[&__(ctx, "(opens in a new tab)")]),
            ],
        ));
        d.push_str("</p>");
    }
    d.push_str("<p class=\"section-description-buttons\">");
    d.push_str(&format!("<button type=\"button\" class=\"button-link section-description-close\">{}</button>", __(ctx, "Close")));
    d.push_str("</p>");
    {
        let s = m.section("custom_css", __(ctx, "Additional CSS"), 200);
        s.description_hidden = true;
        s.description = d;
    }
    let css_id = format!("custom_css[{}]", rf_core::bloginfo::get_stylesheet(ctx));
    m.add_setting(Setting::new(&css_id).kind("custom_css").cap("edit_css").transport("postMessage"));
    {
        let c = m.control("custom_css", "code_editor", "custom_css", __(ctx, "CSS code"));
        c.settings = vec![("default".into(), css_id)];
        c.input_attrs = vec![("aria-describedby".into(), "editor-keyboard-trap-help-1 editor-keyboard-trap-help-2 editor-keyboard-trap-help-3 editor-keyboard-trap-help-4".into())];
        c.class = ControlClass::CodeEditor { code_type: "text/css".into() };
    }
}

/// `WP_Customize_Nav_Menus::customize_register()` (menu locations, "New Menu"; existing
/// classic menus' sections/items are not ported).
fn nav_menus_register(ctx: &Ctx, m: &mut Manager) {
    let mut description = format!("<p>{}</p>", __(ctx, "This panel is used for managing navigation menus for content you have already published on your site. You can create menus and add items for existing content such as pages, posts, categories, tags, formats, or custom links."));
    if theme_supports(ctx, "widgets") {
        description.push_str(&format!(
            "<p>{}</p>",
            sprintf(
                &__(ctx, "Menus can be displayed in locations defined by your theme or in <a href=\"%s\">widget areas</a> by adding a &#8220;Navigation Menu&#8221; widget."),
                &["javascript:wp.customize.panel( 'widgets' ).focus();"]
            )
        ));
    } else {
        description.push_str(&format!("<p>{}</p>", __(ctx, "Menus can be displayed in locations defined by your theme.")));
    }
    m.add_panel("nav_menus", __(ctx, "Menus"), description, 100, "edit_theme_options", "nav_menus");
    let locations = get_registered_nav_menus(ctx);
    let n = locations.len() as i64;
    let mut description = if n == 1 {
        format!("<p>{}</p>", __(ctx, "Your theme can display menus in one location. Select which menu you would like to use."))
    } else {
        format!(
            "<p>{}</p>",
            sprintf(
                &_n(ctx, "Your theme can display menus in %s location. Select which menu you would like to use.", "Your theme can display menus in %s locations. Select which menu appears in each location.", n),
                &[&number_format_i18n(ctx, n)]
            )
        )
    };
    if theme_supports(ctx, "widgets") {
        description.push_str(&format!(
            "<p>{}</p>",
            sprintf(
                &__(ctx, "If your theme has widget areas, you can also add menus there. Visit the <a href=\"%s\">Widgets panel</a> and add a &#8220;Navigation Menu widget&#8221; to display a menu in a sidebar or footer."),
                &["javascript:wp.customize.panel( 'widgets' ).focus();"]
            )
        ));
    }
    {
        let title = if n == 1 { _x(ctx, "View Location", "menu locations") } else { _x(ctx, "View All Locations", "menu locations") };
        let s = m.section("menu_locations", title, 30);
        s.panel = "nav_menus".into();
        s.description = description;
    }
    let mut choices = vec![("0".to_string(), __(ctx, "&mdash; Select &mdash;"))];
    for menu in rf_admin::export::wp_get_nav_menus(ctx) {
        choices.push((menu.term_id.to_string(), rf_formatting::text::wp_html_excerpt(&menu.name, 40, Some("&hellip;"))));
    }
    for (location, label) in &locations {
        let setting_id = format!("nav_menu_locations[{location}]");
        if !m.settings.contains_key(&setting_id) {
            m.add_setting(Setting::new(&setting_id).supports(&["menus"]).transport("postMessage").default(json!(0)));
        } else if let Some(s) = m.settings.get_mut(&setting_id) {
            s.transport = "postMessage".into();
        }
        let c = m.control(&setting_id, "nav_menu_location", "menu_locations", label.clone());
        c.choices = choices.clone();
        c.class = ControlClass::Other;
    }
    {
        let s = m.section("add_menu", __(ctx, "New Menu"), 20);
        s.kind = "new_menu".into();
        s.panel = "nav_menus".into();
    }
    m.add_setting(Setting::new("nav_menus_created_posts").transport("postMessage").kind("option").default(json!([])));
}

// =========================================================================================
// Values and capabilities.

fn setting_check(ctx: &Ctx, s: &Setting) -> bool {
    if !s.capability.is_empty() && !can(ctx, &s.capability) {
        return false;
    }
    theme_supports_list(ctx, &s.theme_supports)
}

/// `WP_Customize_Setting::value()`.
fn setting_value(ctx: &Ctx, m: &Manager, s: &Setting) -> Value {
    if let Some(v) = m.post_values.get(&s.id) {
        return v.clone();
    }
    match s.kind.as_str() {
        "option" => rf_core::options::get_option_or(ctx, &s.id, s.default.clone()),
        "custom_css" => {
            let stylesheet = s.id.trim_start_matches("custom_css[").trim_end_matches(']');
            let v = rf_theme::mods::wp_get_custom_css_post(ctx, stylesheet).map(|p| p.post_content.clone()).unwrap_or_default();
            let v = if v.is_empty() { s.default.clone() } else { json!(v) };
            apply_filters(ctx, "customize_value_custom_css", v, &[])
        }
        _ => rf_theme::mods::get_theme_mod(ctx, &s.id, s.default.clone()),
    }
}

/// `WP_Customize_Setting::js_value()`.
fn setting_js_value(ctx: &Ctx, m: &Manager, s: &Setting) -> Value {
    let mut v = setting_value(ctx, m, s);
    if s.hash_hex_color {
        let raw = vs(&v);
        if regex::Regex::new(r"^([A-Fa-f0-9]{3}){1,2}$").expect("regex").is_match(&raw) {
            v = json!(format!("#{raw}"));
        }
    }
    let v = apply_filters(ctx, &format!("customize_sanitize_js_{}", s.id), v, &[]);
    match v {
        Value::String(s) => json!(rf_formatting::entities::html_entity_decode(&s)),
        o => o,
    }
}

fn section_check(ctx: &Ctx, s: &Section) -> bool {
    if !s.capability.is_empty() && !can(ctx, &s.capability) {
        return false;
    }
    theme_supports_list(ctx, &s.theme_supports)
}

fn control_check(ctx: &Ctx, m: &Manager, c: &Control) -> bool {
    if !c.capability.is_empty() && !can(ctx, &c.capability) {
        return false;
    }
    for (_, sid) in &c.settings {
        match m.settings.get(sid) {
            Some(s) if setting_check(ctx, s) => {}
            _ => return false,
        }
    }
    match m.sections.get(&c.section) {
        Some(s) => section_check(ctx, s),
        None => true,
    }
}

/// `WP_Customize_Manager::has_published_pages()`.
fn has_published_pages(ctx: &Ctx, m: &Manager) -> bool {
    if let Some(s) = m.settings.get("nav_menus_created_posts")
        && let Value::Array(ids) = setting_value(ctx, m, s)
    {
        for id in ids {
            let id = rf_core::php::value_intval(&id).max(0) as u64;
            if rf_models::posts::get_post(ctx, id).ok().flatten().is_some_and(|p| p.post_type == "page") {
                return true;
            }
        }
    }
    ctx.db()
        .get_var(&format!("SELECT ID FROM {}posts WHERE post_type = 'page' AND post_status = 'publish' LIMIT 1", ctx.cfg().table_prefix), ())
        .ok()
        .flatten()
        .is_some()
}

/// `WP_Customize_Manager::prepare_controls()`.
fn prepare_controls(ctx: &Ctx, m: &mut Manager) {
    let mut controls: Vec<Control> = m.controls.values().cloned().collect();
    controls.sort_by_key(|c| (c.priority, c.instance_number));
    let mut kept = IndexMap::new();
    for c in controls {
        if !m.sections.contains_key(&c.section) || !control_check(ctx, m, &c) {
            continue;
        }
        kept.insert(c.id.clone(), c);
    }
    m.controls = kept;
    let mut sections: Vec<Section> = m.sections.values().cloned().collect();
    sections.sort_by_key(|s| (s.priority, s.instance_number));
    let mut top = IndexMap::new();
    let mut panel_sections: IndexMap<String, Vec<String>> = IndexMap::new();
    let mut all = IndexMap::new();
    for s in sections {
        if !section_check(ctx, &s) {
            continue;
        }
        if s.panel.is_empty() {
            top.insert(s.id.clone(), s.clone());
        } else if m.panels.contains_key(&s.panel) {
            panel_sections.entry(s.panel.clone()).or_default().push(s.id.clone());
        }
        all.insert(s.id.clone(), s);
    }
    let mut panels: Vec<Panel> = m.panels.values().cloned().collect();
    panels.sort_by_key(|p| (p.priority, p.instance_number));
    m.panels = panels.into_iter().filter(|p| p.capability.is_empty() || can(ctx, &p.capability)).map(|p| (p.id.clone(), p)).collect();
    // `$this->sections` keeps the top-level ones; panel sections stay reachable through
    // `panel_sections` (their objects are kept in `all`).
    m.panel_sections = panel_sections;
    for (id, s) in all {
        top.entry(id).or_insert(s);
    }
    m.sections = top;
}

// =========================================================================================
// JSON exports.

fn panel_active(ctx: &Ctx, p: &Panel) -> bool {
    let mut active = true;
    // `_add_default_theme_supports()`: block themes hide the Menus panel unless they
    // support menus or widgets.
    if rf_theme::wp_is_block_theme(ctx) && p.id == "nav_menus" && !theme_supports(ctx, "menus") && !theme_supports(ctx, "widgets") {
        active = false;
    }
    truthy(&apply_filters(ctx, "customize_panel_active", json!(active), &[json!(p.id)]))
}

fn panel_json(ctx: &Ctx, p: &Panel) -> Value {
    do_action(ctx, "customize_render_panel", &[json!(p.id)]);
    do_action(ctx, &format!("customize_render_panel_{}", p.id), &[]);
    json!({
        "id": p.id, "description": p.description, "priority": p.priority, "type": p.kind,
        "title": rf_formatting::entities::html_entity_decode(&p.title),
        "content": "", "active": panel_active(ctx, p), "instanceNumber": p.instance_number,
        "autoExpandSoleSection": false,
    })
}

fn section_json(ctx: &Ctx, m: &Manager, s: &Section) -> Value {
    do_action(ctx, "customize_render_section", &[json!(s.id)]);
    do_action(ctx, &format!("customize_render_section_{}", s.id), &[]);
    let active = if s.needs_published_pages { has_published_pages(ctx, m) } else { true };
    let active = truthy(&apply_filters(ctx, "customize_section_active", json!(active), &[json!(s.id)]));
    let mut j = json!({
        "id": s.id, "description": s.description, "priority": s.priority, "panel": s.panel, "type": s.kind,
        "description_hidden": s.description_hidden,
        "title": rf_formatting::entities::html_entity_decode(&s.title),
        "content": "", "active": active, "instanceNumber": s.instance_number,
    });
    j["customizeAction"] = if s.panel.is_empty() {
        json!(__(ctx, "Customizing"))
    } else {
        let title = m.panels.get(&s.panel).map(|p| p.title.clone()).unwrap_or_default();
        json!(sprintf(&__(ctx, "Customizing &#9656; %s"), &[&esc_html(ctx, &title)]))
    };
    if let Some((action, filter_type)) = &s.themes {
        j["action"] = json!(action);
        j["filter_type"] = json!(filter_type);
    }
    j
}

/// `WP_Customize_Control::render_content()` for the server-rendered control types.
fn render_content(ctx: &Ctx, m: &Manager, c: &Control) {
    let value = || c.settings.iter().find(|(k, _)| k == "default").and_then(|(_, sid)| m.settings.get(sid)).map(|s| setting_value(ctx, m, s)).unwrap_or(Value::Null);
    let link = || match c.settings.iter().find(|(k, _)| k == "default") {
        Some((_, sid)) if m.settings.contains_key(sid) => format!("data-customize-setting-link=\"{}\"", esc_attr(ctx, sid)),
        _ => "data-customize-setting-key-link=\"default\"".to_string(),
    };
    let input_attrs = |attrs: &[(String, String)]| attrs.iter().map(|(k, v)| format!("{k}=\"{}\" ", esc_attr(ctx, v))).collect::<String>();
    let input_id = format!("_customize-input-{}", c.id);
    let description_id = format!("_customize-description-{}", c.id);
    let describedby = if c.description.is_empty() { String::new() } else { format!(" aria-describedby=\"{}\" ", esc_attr(ctx, &description_id)) };
    let label_title = |ctx: &Ctx| {
        e(ctx, "\t\t\t\t");
        if !c.label.is_empty() {
            e(ctx, &format!("\t\t\t\t\t<label for=\"{}\" class=\"customize-control-title\">{}</label>\n\t\t\t\t", esc_attr(ctx, &input_id), esc_html(ctx, &c.label)));
        }
    };
    let desc = |ctx: &Ctx| {
        e(ctx, "\t\t\t\t");
        if !c.description.is_empty() {
            e(ctx, &format!("\t\t\t\t\t<span id=\"{}\" class=\"description customize-control-description\">{}</span>\n\t\t\t\t", esc_attr(ctx, &description_id), c.description));
        }
    };
    match c.kind.as_str() {
        "checkbox" => {
            let v = value();
            e(ctx, &format!("\t\t\t\t<span class=\"customize-inside-control-row\">\n\t\t\t\t\t<input\n\t\t\t\t\t\tid=\"{}\"\n\t\t\t\t\t\t", esc_attr(ctx, &input_id)));
            e(ctx, &describedby);
            e(ctx, &format!("\t\t\t\t\t\ttype=\"checkbox\"\n\t\t\t\t\t\tvalue=\"{}\"\n\t\t\t\t\t\t", esc_attr(ctx, &vs(&v))));
            e(ctx, &link());
            e(ctx, "\t\t\t\t\t\t");
            e(ctx, &checked_bool(rf_core::php::to_php_string(&v) == "1" || v == json!(true)));
            e(ctx, &format!("\t\t\t\t\t/>\n\t\t\t\t\t<label for=\"{}\">{}</label>\n\t\t\t\t\t", esc_attr(ctx, &input_id), esc_html(ctx, &c.label)));
            if !c.description.is_empty() {
                e(ctx, &format!("\t\t\t\t\t\t<span id=\"{}\" class=\"description customize-control-description\">{}</span>\n\t\t\t\t\t", esc_attr(ctx, &description_id), c.description));
            }
            e(ctx, "\t\t\t\t</span>\n\t\t\t\t");
        }
        "radio" => {
            if c.choices.is_empty() {
                return;
            }
            let name = format!("_customize-radio-{}", c.id);
            let v = vs(&value());
            e(ctx, "\t\t\t\t");
            if !c.label.is_empty() {
                e(ctx, &format!("\t\t\t\t\t<span class=\"customize-control-title\">{}</span>\n\t\t\t\t", esc_html(ctx, &c.label)));
            }
            desc(ctx);
            e(ctx, "\n\t\t\t\t");
            for (val, label) in &c.choices {
                let rid = format!("{input_id}-radio-{val}");
                e(ctx, &format!("\t\t\t\t\t<span class=\"customize-inside-control-row\">\n\t\t\t\t\t\t<input\n\t\t\t\t\t\t\tid=\"{}\"\n\t\t\t\t\t\t\ttype=\"radio\"\n\t\t\t\t\t\t\t", esc_attr(ctx, &rid)));
                e(ctx, &describedby);
                e(ctx, &format!("\t\t\t\t\t\t\tvalue=\"{}\"\n\t\t\t\t\t\t\tname=\"{}\"\n\t\t\t\t\t\t\t", esc_attr(ctx, val), esc_attr(ctx, &name)));
                e(ctx, &link());
                e(ctx, "\t\t\t\t\t\t\t");
                e(ctx, &checked(&v, val));
                e(ctx, &format!("\t\t\t\t\t\t\t/>\n\t\t\t\t\t\t<label for=\"{}\">{}</label>\n\t\t\t\t\t</span>\n\t\t\t\t", esc_attr(ctx, &rid), esc_html(ctx, label)));
            }
            e(ctx, "\t\t\t\t");
        }
        "select" => {
            if c.choices.is_empty() {
                return;
            }
            let v = vs(&value());
            label_title(ctx);
            desc(ctx);
            e(ctx, &format!("\n\t\t\t\t<select id=\"{}\" {describedby} {}>\n\t\t\t\t\t", esc_attr(ctx, &input_id), link()));
            for (val, label) in &c.choices {
                e(ctx, &format!("<option value=\"{}\"{}>{}</option>", esc_attr(ctx, val), selected(&v, val), esc_html(ctx, label)));
            }
            e(ctx, "\t\t\t\t</select>\n\t\t\t\t");
        }
        "textarea" => {
            let mut attrs = c.input_attrs.clone();
            if !attrs.iter().any(|(k, _)| k == "rows") {
                attrs.push(("rows".into(), "5".into()));
            }
            label_title(ctx);
            desc(ctx);
            e(ctx, &format!("\t\t\t\t<textarea\n\t\t\t\t\tid=\"{}\"\n\t\t\t\t\t{describedby}\t\t\t\t\t{}\t\t\t\t\t{}\t\t\t\t>{}</textarea>\n\t\t\t\t", esc_attr(ctx, &input_id), input_attrs(&attrs), link(), esc_textarea(ctx, &vs(&value()))));
        }
        "dropdown-pages" => {
            label_title(ctx);
            desc(ctx);
            e(ctx, "\n\t\t\t\t");
            let dropdown_name = format!("_customize-dropdown-pages-{}", c.id);
            let none = __(ctx, "&mdash; Select &mdash;");
            let mut dropdown = rf_admin::dropdowns::wp_dropdown_pages(
                ctx,
                &json!({"name": dropdown_name, "echo": 0, "show_option_none": none, "option_none_value": "0", "selected": value()}),
            );
            if dropdown.is_empty() {
                dropdown = format!("<select id=\"{0}\" name=\"{0}\">", esc_attr(ctx, &dropdown_name));
                dropdown.push_str(&format!("<option value=\"0\">{}</option>", esc_html(ctx, &none)));
                dropdown.push_str("</select>");
            }
            dropdown = dropdown.replace("<select", &format!("<select {} id=\"{}\" {describedby}", link(), esc_attr(ctx, &input_id)));
            if let Some(s) = m.settings.get("nav_menus_created_posts")
                && can(ctx, "publish_pages")
            {
                let mut opts = String::new();
                if let Value::Array(ids) = setting_value(ctx, m, s) {
                    for id in ids {
                        let id = rf_core::php::value_intval(&id).max(0) as u64;
                        if let Some(p) = rf_models::posts::get_post(ctx, id).ok().flatten().filter(|p| p.post_type == "page") {
                            opts.push_str(&format!("<option value=\"{}\">{}</option>", p.id, esc_html(ctx, &p.post_title)));
                        }
                    }
                }
                if !opts.is_empty() {
                    dropdown = dropdown.replace("</select>", &format!("{opts}</select>"));
                }
            }
            e(ctx, &dropdown);
            e(ctx, "\t\t\t\t");
            if c.allow_addition && can(ctx, "publish_pages") && can(ctx, "edit_theme_options") {
                let add_new = rf_models::post_types::get_post_type_object(ctx, "page").map(|p| p.labels.get("add_new_item").cloned().unwrap_or_default()).unwrap_or_default();
                let id = esc_attr(ctx, &c.id);
                e(ctx, "\t\t\t\t\t<button type=\"button\" class=\"button-link add-new-toggle\">\n\t\t\t\t\t\t");
                e(ctx, &sprintf(&__(ctx, "+ %s"), &[&add_new]));
                e(ctx, &format!("\t\t\t\t\t</button>\n\t\t\t\t\t<div class=\"new-content-item-wrapper\">\n\t\t\t\t\t\t<label for=\"create-input-{id}\">{}</label>\n\t\t\t\t\t\t<div class=\"new-content-item\">\n\t\t\t\t\t\t\t<input type=\"text\" id=\"create-input-{id}\" class=\"create-item-input form-required\">\n\t\t\t\t\t\t\t<button type=\"button\" class=\"button add-content\">{}</button>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t\t<span id=\"create-input-{id}-error\" class=\"create-item-error error-message\" style=\"display: none;\">{}</span>\n\n\t\t\t\t\t</div>\n\t\t\t\t", __(ctx, "New page title"), __(ctx, "Add"), __(ctx, "Please enter a page title")));
            }
            e(ctx, "\t\t\t\t");
        }
        _ => {
            label_title(ctx);
            desc(ctx);
            e(ctx, &format!("\t\t\t\t<input\n\t\t\t\t\tid=\"{}\"\n\t\t\t\t\ttype=\"{}\"\n\t\t\t\t\t{describedby}\t\t\t\t\t{}\t\t\t\t\t", esc_attr(ctx, &input_id), esc_attr(ctx, &c.kind), input_attrs(&c.input_attrs)));
            if !c.input_attrs.iter().any(|(k, _)| k == "value") {
                e(ctx, &format!("\t\t\t\t\t\tvalue=\"{}\"\n\t\t\t\t\t", esc_attr(ctx, &vs(&value()))));
            }
            e(ctx, "\t\t\t\t\t");
            e(ctx, &link());
            e(ctx, "\t\t\t\t\t/>\n\t\t\t\t");
        }
    }
}

/// `WP_Customize_Control::get_content()`.
fn control_content(ctx: &Ctx, m: &Manager, c: &Control) -> String {
    ctx.ob_start();
    do_action(ctx, "customize_render_control", &[json!(c.id)]);
    do_action(ctx, &format!("customize_render_control_{}", c.id), &[json!(c.id)]);
    let id = format!("customize-control-{}", c.id.replace('[', "-").replace(']', ""));
    e(ctx, &format!("<li id=\"{}\" class=\"{}\">", esc_attr(ctx, &id), esc_attr(ctx, &format!("customize-control customize-control-{}", c.kind))));
    if matches!(c.class, ControlClass::Base) {
        render_content(ctx, m, c);
    }
    e(ctx, "</li>");
    ctx.ob_get_clean().unwrap_or_default().trim().to_string()
}

/// `WP_Customize_Control::json()` (with the subclasses' `to_json()` / `json()`).
fn control_json(ctx: &Ctx, m: &Manager, c: &Control, editor_settings: &Value) -> Value {
    let settings: Map<String, Value> = c.settings.iter().map(|(k, sid)| (k.clone(), json!(sid))).collect();
    let active = truthy(&apply_filters(ctx, "customize_control_active", json!(true), &[json!(c.id)]));
    let mut j = json!({
        "settings": settings, "type": c.kind, "priority": c.priority, "active": active, "section": c.section,
        "content": control_content(ctx, m, c), "label": c.label, "description": c.description, "instanceNumber": c.instance_number,
    });
    if c.kind == "dropdown-pages" {
        j["allow_addition"] = json!(c.allow_addition);
    }
    let setting = c.settings.iter().find(|(k, _)| k == "default").and_then(|(_, sid)| m.settings.get(sid));
    match &c.class {
        ControlClass::Color => {
            j["statuses"] = json!([]);
            j["defaultValue"] = setting.map(|s| s.default.clone()).unwrap_or(json!(""));
            j["mode"] = json!("full");
        }
        ControlClass::Media { mime_type, cropped } => {
            j["label"] = json!(rf_formatting::entities::html_entity_decode(&c.label));
            j["mime_type"] = json!(mime_type);
            j["button_labels"] = media_labels(ctx, mime_type);
            j["canUpload"] = json!(can(ctx, "upload_files"));
            if let Some(s) = setting {
                let v = setting_value(ctx, m, s);
                if truthy(&v) {
                    let id = rf_core::php::value_intval(&v).max(0) as u64;
                    if let Ok(Some(a)) = rf_media::js::wp_prepare_attachment_for_js(ctx, id) {
                        j["attachment"] = a;
                    } else {
                        j["attachment"] = json!(false);
                    }
                }
            }
            if let Some([w, h, fw, fh]) = cropped {
                j["width"] = json!(w);
                j["height"] = json!(h);
                j["flex_width"] = json!(fw);
                j["flex_height"] = json!(fh);
            }
        }
        ControlClass::CodeEditor { .. } => {
            j["editor_settings"] = editor_settings.clone();
            let attrs: Map<String, Value> = c.input_attrs.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
            j["input_attrs"] = Value::Object(attrs);
        }
        ControlClass::Base | ControlClass::Other => {}
    }
    j
}

// =========================================================================================
// Date/time control template helpers (`WP_Customize_Date_Time_Control`).

pub(crate) fn date_time_template_data(ctx: &Ctx, instance_number: i64) -> Value {
    let mut months = Map::new();
    for i in 1..13 {
        let month = rf_l10n::wp_locale(ctx).get_month(i).to_string();
        let abbrev = rf_l10n::wp_locale(ctx).get_month_abbrev(&month).to_string();
        months.insert(i.to_string(), json!({"text": sprintf(&__(ctx, "%1$s-%2$s"), &[&i.to_string(), &abbrev]), "value": i}));
    }
    json!({
        "settings": [], "type": "date_time", "priority": 10, "active": truthy(&apply_filters(ctx, "customize_control_active", json!(true), &[json!("temp")])), "section": "",
        "content": "<li id=\"customize-control-temp\" class=\"customize-control customize-control-date_time\"></li>",
        "label": "", "description": "", "instanceNumber": instance_number,
        "maxYear": 9999, "minYear": 1000, "allowPastDate": true, "twelveHourFormat": true, "includeTime": true,
        "month_choices": months,
    })
}

fn format_gmt_offset(offset: f64) -> String {
    let n = rf_core::php::float_to_string(offset);
    let s = if offset >= 0.0 { format!("+{n}") } else { n };
    s.replace(".25", ":15").replace(".5", ":30").replace(".75", ":45")
}

pub(crate) fn date_time_timezone_description(ctx: &Ctx) -> String {
    let tz_string = opt(ctx, "timezone_string");
    if !tz_string.is_empty() {
        let Some(tz) = rf_l10n::timelib::parse_timezone(&tz_string) else { return String::new() };
        let secs = rf_core::php::intval(&rf_l10n::date::wp_date(ctx, "Z", None, Some(&tz)));
        let off = format_gmt_offset(secs as f64 / 3600.0);
        let abbr = rf_l10n::date::wp_date(ctx, "T", None, Some(&tz));
        return sprintf(
            &__(ctx, "Your timezone is set to %1$s (%2$s), currently %3$s (Coordinated Universal Time %4$s)."),
            &[&tz_string.replace('_', " "), &format!("<abbr>{abbr}</abbr>"), &format!("<abbr>UTC</abbr>{off}"), &off],
        );
    }
    let off = format_gmt_offset(rf_core::php::value_intval(&opt_value(ctx, "gmt_offset")) as f64);
    sprintf(&__(ctx, "Your timezone is set to %1$s (Coordinated Universal Time %2$s)."), &[&format!("<abbr>UTC</abbr>{off}"), &off])
}

pub(crate) fn date_time_date_format(ctx: &Ctx) -> String {
    let f = opt(ctx, "date_format");
    let rep = |s: &str, set: &str, to: &str| {
        let mut out = String::new();
        let mut prev = '\0';
        for ch in s.chars() {
            if set.contains(ch) && prev != '\\' {
                out.push_str(to);
            } else {
                out.push(ch);
            }
            prev = ch;
        }
        out
    };
    let f = rep(&f, "Yyo", "%1$s");
    let f = rep(&f, "FmMn", "%2$s");
    let f = rep(&f, "jd", "%3$s");
    if f.matches("%1$s").count() != 1 || f.matches("%2$s").count() != 1 || f.matches("%3$s").count() != 1 {
        return "%1$s-%2$s-%3$s".into();
    }
    f
}

// =========================================================================================
// Nav menus helpers.

/// `WP_Customize_Nav_Menus::available_item_types()`.
pub(crate) fn available_item_types(ctx: &Ctx) -> Vec<Value> {
    let mut out = Vec::new();
    for pt in rf_models::post_types::get_post_types_objects(ctx, &json!({"show_in_nav_menus": true}), "and") {
        out.push(json!({"title": pt.labels.get("name"), "type_label": pt.labels.get("singular_name"), "type": "post_type", "object": pt.name}));
    }
    for tax in rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({"show_in_nav_menus": true}), "and") {
        out.push(json!({"title": tax.labels.get("name"), "type_label": tax.labels.get("singular_name"), "type": "taxonomy", "object": tax.name}));
    }
    match apply_filters(ctx, "customize_nav_menu_available_item_types", Value::Array(out), &[]) {
        Value::Array(a) => a,
        Value::Object(o) => o.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    }
}

/// `WP_Customize_Nav_Menus_Panel::render_screen_options()`.
pub(crate) fn nav_menus_render_screen_options(ctx: &Ctx) {
    let tag = "manage_nav-menus_columns";
    if has_filter_id(ctx, tag, "wp_nav_menu_manage_columns").is_none() {
        add_filter_value(ctx, tag, "wp_nav_menu_manage_columns", |ctx, _| {
            json!({
                "_title": __(ctx, "Show advanced menu properties"), "cb": "<input type=\"checkbox\" />",
                "link-target": __(ctx, "Link Target"), "title-attribute": __(ctx, "Title Attribute"),
                "css-classes": __(ctx, "CSS Classes"), "xfn": __(ctx, "Link Relationship (XFN)"),
                "description": __(ctx, "Description"),
            })
        });
    }
    if let Ok(screen) = rf_admin::screen::wp_screen_get(ctx, "nav-menus.php") {
        rf_admin::screen::render_screen_options(ctx, &screen, false);
    }
}

fn add_filter_value(ctx: &Ctx, tag: &str, id: &str, f: fn(&Ctx, Value) -> Value) {
    rf_core::hooks::add_filter(ctx, tag, id, 10, move |ctx, v, _| f(ctx, v));
}

/// `WP_Customize_Nav_Menus::enqueue_scripts()`.
fn nav_menus_enqueue_scripts(ctx: &Ctx) {
    rf_assets::styles::wp_enqueue_style_handle(ctx, "customize-nav-menus");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "customize-nav-menus");
    let n = get_registered_nav_menus(ctx).len() as i64;
    let locations_description = if n == 1 {
        __(ctx, "Your theme can display menus in one location.")
    } else {
        sprintf(&_n(ctx, "Your theme can display menus in %s location.", "Your theme can display menus in %s locations.", n), &[&number_format_i18n(ctx, n)])
    };
    let all_menus: Vec<Value> = rf_admin::export::wp_get_nav_menus(ctx)
        .into_iter()
        .map(|t| json!({"term_id": t.term_id, "name": t.name, "slug": t.slug, "term_group": t.term_group, "term_taxonomy_id": t.term_taxonomy_id, "taxonomy": t.taxonomy, "description": t.description, "parent": t.parent, "count": t.count, "filter": "raw"}))
        .collect();
    let page_label = rf_models::post_types::get_post_type_object(ctx, "page").map(|p| p.labels.get("singular_name").cloned().unwrap_or_default()).unwrap_or_default();
    let locations = get_registered_nav_menus(ctx);
    let location_map = if locations.is_empty() { json!([]) } else { Value::Object(locations.into_iter().map(|(k, v)| (k, json!(v))).collect()) };
    let settings = json!({
        "allMenus": all_menus,
        "itemTypes": available_item_types(ctx),
        "l10n": {
            "untitled": _x(ctx, "(no label)", "missing menu item navigation label"),
            "unnamed": _x(ctx, "(unnamed)", "Missing menu name."),
            "custom_label": __(ctx, "Custom Link"),
            "page_label": page_label,
            "menuLocation": _x(ctx, "(Currently set to: %s)", "menu"),
            "locationsTitle": if n == 1 { __(ctx, "Menu Location") } else { __(ctx, "Menu Locations") },
            "locationsDescription": locations_description,
            "menuNameLabel": __(ctx, "Menu Name"),
            "newMenuNameDescription": __(ctx, "If your theme has multiple menus, giving them clear names will help you manage them."),
            "itemAdded": __(ctx, "Menu item added"),
            "itemDeleted": __(ctx, "Menu item deleted"),
            "menuAdded": __(ctx, "Menu created"),
            "menuDeleted": __(ctx, "Menu deleted"),
            "movedUp": __(ctx, "Menu item moved up"),
            "movedDown": __(ctx, "Menu item moved down"),
            "movedLeft": __(ctx, "Menu item moved out of submenu"),
            "movedRight": __(ctx, "Menu item is now a sub-item"),
            "customizingMenus": sprintf(&__(ctx, "Customizing &#9656; %s"), &[&esc_html(ctx, &nav_menus_panel_title(ctx))]),
            "invalidTitleTpl": __(ctx, "%s (Invalid)"),
            "pendingTitleTpl": __(ctx, "%s (Pending)"),
            "itemsFound": __(ctx, "Number of items found: %d"),
            "itemsFoundMore": __(ctx, "Additional items found: %d"),
            "itemsLoadingMore": __(ctx, "Loading more results... please wait."),
            "reorderModeOn": __(ctx, "Reorder mode enabled"),
            "reorderModeOff": __(ctx, "Reorder mode closed"),
            "reorderLabelOn": esc_attr__(ctx, "Reorder menu items"),
            "reorderLabelOff": esc_attr__(ctx, "Close reorder mode"),
        },
        "settingTransport": "postMessage",
        "phpIntMax": i64::MAX,
        "defaultSettingValues": {
            "nav_menu": {"name": "", "description": "", "parent": 0, "auto_add": false},
            "nav_menu_item": {
                "object_id": 0, "object": "", "menu_item_parent": 0, "position": 0, "type": "custom", "title": "", "url": "",
                "target": "", "attr_title": "", "description": "", "classes": "", "xfn": "", "status": "publish",
                "nav_menu_term_id": 0, "_invalid": false,
            },
        },
        "locationSlugMappedToName": location_map,
    });
    let data = format!("var _wpCustomizeNavMenusSettings = {};", rf_core::util::php_json_encode(&settings, rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() }));
    rf_assets::scripts::with_scripts(ctx, (), |s| {
        s.add_data("customize-nav-menus", "data", json!(data));
    });
    rf_assets::scripts::wp_localize_script(
        ctx,
        "nav-menu",
        "menus",
        json!({
            "oneThemeLocationNoMenus": null,
            "moveUp": __(ctx, "Move up one"),
            "moveDown": __(ctx, "Move down one"),
            "moveToTop": __(ctx, "Move to the top"),
            "moveUnder": __(ctx, "Move under %s"),
            "moveOutFrom": __(ctx, "Move out from under %s"),
            "under": __(ctx, "Under %s"),
            "outFrom": __(ctx, "Out from under %s"),
            "menuFocus": __(ctx, "Edit %1$s (%2$s, %3$d of %4$d)"),
            "subMenuFocus": __(ctx, "Edit %1$s (%2$s, sub-item %3$d of %4$d under %5$s)"),
            "subMenuMoreDepthFocus": __(ctx, "Edit %1$s (%2$s, sub-item %3$d of %4$d under %5$s, level %6$d)"),
        }),
    );
}

// =========================================================================================
// Changeset and URLs.

fn find_changeset_post(ctx: &Ctx, uuid: &str) -> Option<rf_models::Post> {
    let id = ctx
        .db()
        .get_var(&format!("SELECT ID FROM {}posts WHERE post_type = 'customize_changeset' AND post_name = ? ORDER BY post_date DESC, ID DESC LIMIT 1", ctx.cfg().table_prefix), (uuid.to_string(),))
        .ok()
        .flatten()?;
    rf_models::posts::get_post(ctx, rf_core::php::intval(&id).max(0) as u64).ok().flatten()
}

/// `get_changeset_post_data( $post_id )`: the decoded JSON of a changeset (or of its
/// autosave revision); `None` for PHP's `WP_Error`s.
fn get_changeset_post_data(ctx: &Ctx, post: &rf_models::Post) -> RfResult<Option<Map<String, Value>>> {
    let parent_is_changeset = || -> RfResult<bool> {
        Ok(rf_models::posts::get_post(ctx, post.post_parent)?.is_some_and(|p| p.post_type == "customize_changeset"))
    };
    if post.post_type == "revision" {
        if !parent_is_changeset()? {
            return Ok(None);
        }
    } else if post.post_type != "customize_changeset" {
        return Ok(None);
    }
    Ok(match serde_json::from_str::<Value>(&post.post_content) {
        Ok(Value::Object(m)) => Some(m),
        Ok(Value::Array(a)) => Some(a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect()),
        _ => None,
    })
}

/// `changeset_data()`: the changeset's data, from the user's autosave revision when
/// `autosaved()`.
fn changeset_data(ctx: &Ctx, m: &Manager) -> RfResult<Map<String, Value>> {
    let Some(post) = &m.changeset_post else { return Ok(Map::new()) };
    let user = current_user_id(ctx);
    if m.autosaved
        && user != 0
        && let Some(autosave) = rf_models::revisions::wp_get_post_autosave(ctx, post.id, user)?
        && let Some(data) = get_changeset_post_data(ctx, &autosave)?
    {
        return Ok(data);
    }
    Ok(get_changeset_post_data(ctx, post)?.unwrap_or_default())
}

/// `unsanitized_post_values()` without the post data (`customized` is never sent to
/// customize.php itself): the stashed theme mods of a theme switch, then the changeset
/// values (theme mods only when saved under the customized theme).
fn unsanitized_post_values(ctx: &Ctx, changeset: Map<String, Value>) -> Map<String, Value> {
    let mut values = Map::new();
    let stylesheet = rf_core::bloginfo::get_stylesheet(ctx);
    if !is_theme_active(ctx) {
        let stashed = rf_core::options::get_option(ctx, "customize_stashed_theme_mods");
        if let Some(Value::Object(mods)) = stashed.get(&stylesheet) {
            for (id, params) in mods {
                if let Some(v) = params.get("value").filter(|v| !v.is_null()) {
                    values.insert(id.clone(), v.clone());
                }
            }
        }
    }
    for (setting_id, params) in changeset {
        let Some(value) = params.as_object().and_then(|p| p.get("value")) else { continue };
        if params.get("type").and_then(Value::as_str) == Some("theme_mod") {
            // `/^(?P<stylesheet>.+?)::(?P<setting_id>.+)$/`
            let split = (1..setting_id.len()).find(|&i| setting_id.is_char_boundary(i) && setting_id[i..].starts_with("::") && setting_id.len() > i + 2);
            if let Some(i) = split
                && setting_id[..i] == stylesheet
            {
                values.insert(setting_id[i + 2..].to_string(), value.clone());
            }
        } else {
            values.insert(setting_id, value.clone());
        }
    }
    values
}

/// `establish_loaded_changeset()` (no `changeset_uuid` given).
fn establish_loaded_changeset(ctx: &Ctx) -> String {
    if !branching(ctx) && is_theme_active(ctx) && can(ctx, "customize") {
        let row = ctx
            .db()
            .get_var(
                &format!("SELECT post_name FROM {}posts WHERE post_type = 'customize_changeset' AND post_status IN ('future','draft','pending','request-pending','request-confirmed','request-failed','request-completed') ORDER BY post_date DESC, ID DESC LIMIT 1", ctx.cfg().table_prefix),
                (),
            )
            .ok()
            .flatten();
        if let Some(uuid) = row.filter(|u| rf_admin::authorize_application::wp_is_uuid(u)) {
            return uuid;
        }
    }
    rf_auth::password::wp_generate_uuid4()
}

/// `get_return_url()`.
fn get_return_url(ctx: &Ctx, m: &Manager) -> String {
    if !m.return_url.is_empty() {
        let path = m.return_url.split(['?', '#']).next().unwrap_or("");
        let path = path.split_once("://").map(|(_, r)| r.find('/').map(|i| &r[i..]).unwrap_or("")).unwrap_or(path);
        let query = m.return_url.split_once('?').map(|(_, q)| q.split('#').next().unwrap_or("")).unwrap_or("");
        if basename(path, "") == "themes.php"
            && !query.is_empty()
            && let Some(page) = parse_str(query).get("page").filter(|p| !p.is_null())
        {
            let hookname = format!("appearance_page_{}", vs(page));
            if !rf_admin::state::read_state(ctx, |s| s.registered_pages.contains(&hookname)) {
                return admin_url(ctx, "themes.php");
            }
        }
        return m.return_url.clone();
    }
    if let Some(r) = rf_auth::nonces::wp_get_referer(ctx) {
        let path = r.split(['?', '#']).next().unwrap_or("");
        let b = basename(path, "");
        if b != "customize.php" && b != "wp-login.php" {
            return r;
        }
    }
    if !m.preview_url.is_empty() {
        return m.preview_url.clone();
    }
    home_url(ctx, "/")
}

fn get_preview_url(ctx: &Ctx, m: &Manager) -> String {
    if m.preview_url.is_empty() { home_url(ctx, "/") } else { m.preview_url.clone() }
}

fn is_cross_domain(ctx: &Ctx) -> bool {
    let host = |u: &str| u.split_once("://").map(|(_, r)| r.split(['/', ':', '?']).next().unwrap_or("").to_lowercase()).unwrap_or_default();
    host(&admin_url(ctx, "")) != host(&home_url(ctx, ""))
}

fn get_previewable_devices(ctx: &Ctx) -> Value {
    apply_filters(
        ctx,
        "customize_previewable_devices",
        json!({"desktop": {"label": __(ctx, "Desktop"), "default": true}, "tablet": {"label": __(ctx, "Tablet")}, "mobile": {"label": __(ctx, "Mobile")}}),
        &[],
    )
}

fn get_nonces(ctx: &Ctx) -> Value {
    let st = rf_core::bloginfo::get_stylesheet(ctx);
    let mut n = json!({
        "save": create_nonce(ctx, &format!("save-customize_{st}")),
        "preview": create_nonce(ctx, &format!("preview-customize_{st}")),
        "switch_themes": create_nonce(ctx, "switch_themes"),
        "dismiss_autosave_or_lock": create_nonce(ctx, "customize_dismiss_autosave_or_lock"),
        "override_lock": create_nonce(ctx, "customize_override_changeset_lock"),
        "trash": create_nonce(ctx, "trash_customize_changeset"),
    });
    if can(ctx, "edit_theme_options") {
        n["customize-menus"] = json!(create_nonce(ctx, "customize-menus"));
    }
    apply_filters(ctx, "customize_refresh_nonces", n, &[])
}

// =========================================================================================
// `customize_pane_settings()`.

fn customize_pane_settings(ctx: &Ctx, editor_settings: &Value) {
    let m = mgr(ctx);
    let m = m.borrow();
    let login_url = rf_core::util::add_query_arg(&[("interim-login", Some("1")), ("customize-login", Some("1"))], &rf_core::links::wp_login_url(ctx, "", false));
    let can_publish = can(ctx, "customize");
    let mut status_choices = Vec::new();
    if can_publish {
        status_choices.push(json!({"status": "publish", "label": __(ctx, "Publish")}));
    }
    status_choices.push(json!({"status": "draft", "label": __(ctx, "Save Draft")}));
    if can_publish {
        status_choices.push(json!({"status": "future", "label": _x(ctx, "Schedule", "customizer changeset action/button label")}));
    }
    let current_time = rf_l10n::date::current_time(ctx, "mysql", false);
    let mut initial_date = current_time.clone();
    if let Some(p) = &m.changeset_post
        && p.post_date > current_time
    {
        initial_date = p.post_date.clone();
    }
    let has_autosave_revision = match &m.changeset_post {
        Some(p) if !m.autosaved && current_user_id(ctx) != 0 => rf_models::revisions::wp_get_post_autosave(ctx, p.id, current_user_id(ctx)).ok().flatten().is_some(),
        _ => false,
    };
    let latest_auto_draft = if m.changeset_post.is_none() && !m.autosaved {
        ctx.db()
            .get_var(
                &format!("SELECT p.post_name FROM {0}posts p WHERE p.post_type = 'customize_changeset' AND p.post_status = 'auto-draft' AND p.post_author = ? AND NOT EXISTS (SELECT 1 FROM {0}postmeta pm WHERE pm.post_id = p.ID AND pm.meta_key = '_customize_restore_dismissed') ORDER BY p.post_date DESC, p.ID DESC LIMIT 1", ctx.cfg().table_prefix),
                (current_user_id(ctx) as i64,),
            )
            .ok()
            .flatten()
            .map(Value::String)
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let lock_user = match m.changeset_post.as_ref().and_then(|p| rf_models::posts::extras::wp_check_post_lock(ctx, p.id).ok().flatten()) {
        Some(uid) => match rf_models::users::get_userdata(ctx, uid).ok().flatten() {
            Some(u) => {
                let mut d = json!({"id": u.id, "name": u.display_name});
                if truthy(&opt_value(ctx, "show_avatars")) {
                    d["avatar"] = json!(rf_admin::avatar::get_avatar_url(ctx, &rf_admin::avatar::AvatarFor::User(uid), &json!({"size": 128})));
                }
                d
            }
            None => Value::Null,
        },
        None => Value::Null,
    };
    let home = home_url(ctx, "/");
    let allowed = {
        let mut a = vec![json!(home)];
        if rf_core::links::is_ssl(ctx) && !is_cross_domain(ctx) {
            a.push(json!(rf_core::links::home_url_scheme(ctx, "/", Some("https"))));
        }
        let v = apply_filters(ctx, "customize_allowed_urls", Value::Array(a), &[]);
        let mut seen = Vec::<String>::new();
        let mut out = Vec::new();
        for u in rf_admin::screen::value_to_str_list(&v) {
            if !seen.contains(&u) {
                seen.push(u.clone());
                out.push(json!(esc_url_raw(ctx, &u)));
            }
        }
        out
    };
    let now_ms = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)) as i64;
    let mut settings = json!({
        "changeset": {
            "uuid": m.changeset_uuid,
            "branching": branching(ctx),
            "autosaved": m.autosaved,
            "hasAutosaveRevision": has_autosave_revision,
            "latestAutoDraftUuid": latest_auto_draft,
            "status": m.changeset_post.as_ref().map(|p| p.post_status.clone()).unwrap_or_default(),
            "currentUserCanPublish": can_publish,
            "publishDate": initial_date,
            "statusChoices": status_choices,
            "lockUser": lock_user,
        },
        "initialServerDate": current_time,
        "dateFormat": opt_value(ctx, "date_format"),
        "timeFormat": opt_value(ctx, "time_format"),
        "initialServerTimestamp": now_ms,
        "initialClientTimestamp": -1,
        "timeouts": {"windowRefresh": 250, "changesetAutoSave": 60000, "keepAliveCheck": 2500, "reflowPaneContents": 100, "previewFrameSensitivity": 2000},
        "theme": {"stylesheet": rf_core::bloginfo::get_stylesheet(ctx), "active": is_theme_active(ctx), "_canInstall": can(ctx, "install_themes")},
        "url": {
            "preview": esc_url_raw(ctx, &get_preview_url(ctx, &m)),
            "return": esc_url_raw(ctx, &get_return_url(ctx, &m)),
            "parent": esc_url_raw(ctx, &admin_url(ctx, "")),
            "activated": esc_url_raw(ctx, &home),
            "ajax": esc_url_raw(ctx, &rf_core::links::admin_url_scheme(ctx, "admin-ajax.php", "relative")),
            "allowed": allowed,
            "isCrossDomain": is_cross_domain(ctx),
            "home": esc_url_raw(ctx, &home),
            "login": esc_url_raw(ctx, &login_url),
        },
        "browser": {"mobile": wp_is_mobile(ctx), "ios": is_ios(ctx)},
        "panels": {},
        "sections": {},
        "nonce": get_nonces(ctx),
        "autofocus": if m.autofocus.is_empty() { json!([]) } else { Value::Object(m.autofocus.clone()) },
        "documentTitleTmpl": get_document_title_template(ctx),
        "previewableDevices": get_previewable_devices(ctx),
        "l10n": {
            "confirmDeleteTheme": __(ctx, "Are you sure you want to delete this theme?"),
            "themeSearchResults": __(ctx, "%d themes found"),
            "announceThemeCount": __(ctx, "Displaying %d themes"),
            "announceThemeDetails": __(ctx, "Theme details: %s"),
        },
    });
    let mut sections = Map::new();
    for s in m.sections.values().filter(|s| s.panel.is_empty()) {
        if section_check(ctx, s) {
            sections.insert(s.id.clone(), section_json(ctx, &m, s));
        }
    }
    let mut panels = Map::new();
    for p in m.panels.values() {
        panels.insert(p.id.clone(), panel_json(ctx, p));
        for sid in m.panel_sections.get(&p.id).cloned().unwrap_or_default() {
            if let Some(s) = m.sections.get(&sid)
                && section_check(ctx, s)
            {
                sections.insert(sid.clone(), section_json(ctx, &m, s));
            }
        }
    }
    settings["panels"] = Value::Object(panels);
    settings["sections"] = Value::Object(sections);
    let flags = rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() };
    let enc = |v: &Value| rf_core::util::php_json_encode(v, flags);
    let mut out = String::from("<script>\n\t\t\tvar _wpCustomizeSettings = ");
    out.push_str(&enc(&settings));
    out.push_str(";\n\t\t\t_wpCustomizeSettings.initialClientTimestamp = _.now();\n\t\t\t_wpCustomizeSettings.controls = {};\n\t\t\t_wpCustomizeSettings.settings = {};\n\t\t\t");
    out.push_str("(function ( s ){\n");
    for s in m.settings.values() {
        if setting_check(ctx, s) {
            let dirty = s.dirty || m.post_values.contains_key(&s.id);
            let j = json!({"value": setting_js_value(ctx, &m, s), "transport": s.transport, "dirty": dirty, "type": s.kind});
            out.push_str(&format!("s[{}] = {};\n", enc(&json!(s.id)), enc(&j)));
        }
    }
    out.push_str("})( _wpCustomizeSettings.settings );\n");
    out.push_str("(function ( c ){\n");
    for c in m.controls.values() {
        if control_check(ctx, &m, c) {
            out.push_str(&format!("c[{}] = {};\n", enc(&json!(c.id)), enc(&control_json(ctx, &m, c, editor_settings))));
        }
    }
    out.push_str("})( _wpCustomizeSettings.controls );\n");
    out.push_str("\t\t</script>\n\t\t");
    let js = rf_assets::tags::wp_remove_surrounding_empty_script_tags(&out);
    rf_assets::tags::wp_print_inline_script_tag(ctx, &format!("{js}\n//# sourceURL={}", rawurlencode("WP_Customize_Manager::customize_pane_settings")), Map::new());
}

fn rawurlencode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

// =========================================================================================
// The screen.

/// Adds `id` to `tag` unless a callback with that id is already attached.
fn hook(ctx: &Ctx, tag: &str, id: &str, prio: i32, f: impl Fn(&Ctx) + Send + Sync + 'static) {
    if has_filter_id(ctx, tag, id).is_none() {
        add_action(ctx, tag, id, prio, move |ctx, _| f(ctx));
    }
}

/// `wp-admin/customize.php`.
pub fn customize_php(ctx: &Ctx) -> RfResult<Response> {
    // `WP_Customize_Manager::__construct()` runs before `admin_init`.
    for f in ["_maybe_update_core", "_maybe_update_plugins", "_maybe_update_themes"] {
        rf_core::hooks::remove_filter(ctx, "admin_init", f, None);
    }
    rf_core::hooks::add_filter(ctx, "heartbeat_settings", "WP_Customize_Manager::add_customize_screen_to_heartbeat_settings", 10, |_, mut v, _| {
        if let Value::Object(m) = &mut v {
            m.insert("screenId".into(), json!("customize"));
        }
        v
    });
    rf_admin::admin_bar::show_admin_bar(ctx, false);
    admin_bootstrap(ctx)?;
    let denied = || format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), __(ctx, "Sorry, you are not allowed to customize this site."));
    if !can(ctx, "customize") {
        return Err(die_status(ctx, &denied(), 403));
    }
    // `_wp_customize_include()` / `setup_theme()`.
    let uuid_arg = req(ctx, "changeset_uuid").map(|u| sanitize_key(ctx, &u));
    if let Some(u) = &uuid_arg
        && !rf_admin::authorize_application::wp_is_uuid(u)
    {
        return Err(die(ctx, &__(ctx, "Invalid changeset UUID")));
    }
    // `after_setup_theme()` (attached only when customizing the active theme).
    if is_theme_active(ctx) && !rf_theme::themes::validate_current_theme(ctx)? {
        return Err(redirect_status_exit(ctx, "themes.php?broken=true", 302));
    }
    {
        let m = mgr(ctx);
        let mut m = m.borrow_mut();
        m.changeset_uuid = match uuid_arg.filter(|u| !u.is_empty()) {
            Some(u) => u,
            None => establish_loaded_changeset(ctx),
        };
        m.changeset_post = find_changeset_post(ctx, &m.changeset_uuid);
        m.autosaved = req(ctx, "customize_autosaved").as_deref() == Some("on");
        let data = changeset_data(ctx, &m)?;
        m.post_values = unsanitized_post_values(ctx, data);
    }
    // `wp_loaded()` → `customize_register`.
    {
        let m = mgr(ctx);
        let mut m = m.borrow_mut();
        register_controls(ctx, &mut m);
        nav_menus_register(ctx, &mut m);
    }
    do_action(ctx, "customize_register", &[]);
    preview_settings(ctx);
    if let Some(id) = mgr(ctx).borrow().changeset_post.as_ref().map(|p| p.id) {
        set_changeset_lock(ctx, id)?;
    }

    // customize.php.
    let changeset_post = mgr(ctx).borrow().changeset_post.clone();
    if let Some(p) = &changeset_post {
        let edit_cap = rf_models::post_types::get_post_type_object(ctx, "customize_changeset").and_then(|t| t.cap.get("edit_post").cloned()).unwrap_or_else(|| "customize".into());
        if !can_id(ctx, &edit_cap, p.id) {
            return Err(die_status(ctx, &format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), __(ctx, "Sorry, you are not allowed to edit this changeset.")), 403));
        }
        if p.post_status == "publish" || p.post_status == "trash" {
            let m = format!(
                "<h1>{}</h1><p>{}</p><p><a href=\"{}\">{}</a></p>",
                __(ctx, "An error occurred while saving your changeset."),
                __(ctx, "Please try again or start a new changeset. This changeset cannot be further modified."),
                esc_url(ctx, &rf_core::util::remove_query_arg(&["changeset_uuid"], &request_uri(ctx))),
                __(ctx, "Customize New Changes")
            );
            return Err(die_status(ctx, &m, 403));
        }
    }
    {
        let m = mgr(ctx);
        let mut m = m.borrow_mut();
        if let Some(url) = req(ctx, "url").filter(|u| !u.is_empty()) {
            let url = esc_url_raw(ctx, &url);
            m.preview_url = rf_auth::redirect::wp_validate_redirect(ctx, &esc_url_raw(ctx, &url), &home_url(ctx, "/"));
        }
        if let Some(ret) = req(ctx, "return").filter(|u| !u.is_empty()) {
            let ret = esc_url_raw(ctx, &esc_url_raw(ctx, &ret));
            let removable = wp_removable_query_args(ctx);
            let keys: Vec<&str> = removable.iter().map(String::as_str).collect();
            let ret = rf_core::util::remove_query_arg(&keys, &ret);
            m.return_url = rf_auth::redirect::wp_validate_redirect(ctx, &ret, "");
        }
        if let Some(Value::Object(a)) = ctx.req.param_value("autofocus") {
            for k in ["panel", "section", "control"] {
                if let Some(Value::String(v)) = a.get(k) {
                    m.autofocus.insert(k.into(), json!(sanitize_text_field(ctx, v)));
                }
            }
        }
    }

    ctx.header("Content-Type", &format!("{}; charset={}", opt(ctx, "html_type"), opt(ctx, "blog_charset")));
    rf_admin::usersettings::wp_user_settings(ctx);
    rf_admin::template::wp_admin_html_begin(ctx);
    // `$wp_scripts = new WP_Scripts()` keeping the registered scripts.
    rf_assets::scripts::with_scripts(ctx, (), |s| {
        let registered = std::mem::take(&mut s.deps.registered);
        s.deps = rf_assets::dependencies::Dependencies::new(rf_assets::dependencies::DepKind::Scripts);
        s.deps.registered = registered;
        s.in_footer.clear();
        s.concat.clear();
        s.concat_version.clear();
        s.print_html.clear();
        s.print_code.clear();
        s.ext_handles.clear();
        s.ext_version.clear();
    });

    // Hooks, in PHP's registration order.
    hook(ctx, "customize_controls_init", "WP_Customize_Manager::prepare_controls", 10, |ctx| {
        let m = mgr(ctx);
        let mut m = m.borrow_mut();
        prepare_controls(ctx, &mut m);
    });
    hook(ctx, "customize_controls_enqueue_scripts", "wp_plupload_default_settings", 10, rf_media::js::wp_plupload_default_settings);
    if can(ctx, "edit_theme_options") {
        hook(ctx, "customize_controls_enqueue_scripts", "WP_Customize_Nav_Menus::enqueue_scripts", 10, nav_menus_enqueue_scripts);
    }
    hook(ctx, "customize_controls_enqueue_scripts", "WP_Customize_Manager::enqueue_control_scripts", 10, |ctx| {
        let controls: Vec<Control> = mgr(ctx).borrow().controls.values().cloned().collect();
        for c in controls {
            match &c.class {
                ControlClass::Media { cropped, .. } => {
                    if cropped.is_some() {
                        rf_assets::scripts::wp_enqueue_script_handle(ctx, "customize-views");
                    }
                    rf_media::js::wp_enqueue_media(ctx, None).ok();
                }
                ControlClass::Color => {
                    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-color-picker");
                    rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-color-picker");
                }
                ControlClass::CodeEditor { code_type } => {
                    let v = crate::code_editor::wp_enqueue_code_editor(ctx, &json!({"type": code_type, "codemirror": {"indentUnit": 2, "tabSize": 2}}));
                    mgr(ctx).borrow_mut().editor_settings = v;
                }
                _ => {}
            }
        }
        if can(ctx, "install_themes") || can(ctx, "update_themes") || can(ctx, "delete_themes") {
            rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
            rf_assets::scripts::wp_localize_script(ctx, "updates", "_wpUpdatesItemCounts", json!({"totals": rf_admin::menu::wp_get_update_data(ctx)}));
        }
    });
    hook(ctx, "customize_controls_print_styles", "wp_resource_hints", 1, rf_assets::resource_hints::wp_resource_hints);
    hook(ctx, "customize_controls_print_styles", "print_admin_styles", 20, |ctx| {
        rf_assets::loader::print_admin_styles(ctx);
    });
    hook(ctx, "customize_controls_print_styles", "wp_site_icon", 99, wp_site_icon);
    hook(ctx, "customize_controls_print_scripts", "print_head_scripts", 20, |ctx| {
        rf_assets::loader::print_head_scripts(ctx);
    });
    hook(ctx, "customize_controls_head", "wp_admin_viewport_meta", 10, rf_admin::header::wp_admin_viewport_meta);
    hook(ctx, "customize_controls_print_footer_scripts", "WP_Customize_Manager::render_panel_templates", 1, templates::render_panel_templates);
    hook(ctx, "customize_controls_print_footer_scripts", "WP_Customize_Manager::render_section_templates", 1, templates::render_section_templates);
    hook(ctx, "customize_controls_print_footer_scripts", "WP_Customize_Manager::render_control_templates", 1, templates::manager_control_templates);
    if can(ctx, "edit_theme_options") {
        hook(ctx, "customize_controls_print_footer_scripts", "WP_Customize_Nav_Menus::print_templates", 10, templates::nav_menus_print_templates);
        hook(ctx, "customize_controls_print_footer_scripts", "WP_Customize_Nav_Menus::available_items_template", 10, templates::nav_menus_available_items);
    }
    if can(ctx, "install_themes") || can(ctx, "update_themes") {
        hook(ctx, "customize_controls_print_footer_scripts", "wp_print_admin_notice_templates", 10, crate::update_api::wp_print_admin_notice_templates);
    }
    hook(ctx, "customize_controls_print_footer_scripts", "customize_themes_print_templates", 10, templates::themes_print_templates);
    hook(ctx, "customize_controls_print_footer_scripts", "_wp_footer_scripts", 10, rf_assets::loader::_wp_footer_scripts);
    hook(ctx, "customize_controls_print_footer_scripts", "WP_Customize_Manager::customize_pane_settings", 1000, |ctx| {
        let v = mgr(ctx).borrow().editor_settings.clone();
        customize_pane_settings(ctx, &v);
    });

    do_action(ctx, "customize_controls_init", &[]);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "heartbeat");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "customize-controls");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "customize-controls");
    do_action(ctx, "customize_controls_enqueue_scripts", &[]);

    let mut body_class = String::from("wp-core-ui wp-customizer js");
    if wp_is_mobile(ctx) {
        body_class.push_str(" mobile");
        add_filter_value(ctx, "admin_viewport_meta", "_customizer_mobile_viewport_meta", |_, v| json!(format!("{},minimum-scale=0.5,maximum-scale=1.2", vs(&v))));
    }
    if is_ios(ctx) {
        body_class.push_str(" ios");
    }
    if rf_l10n::is_rtl(ctx) {
        body_class.push_str(" rtl");
    }
    let locale = rf_l10n::get_user_locale(ctx, 0);
    body_class.push_str(&format!(" locale-{}", sanitize_html_class(ctx, &locale.replace('_', "-").to_lowercase(), "")));
    let color = rf_models::users::get_user_option(ctx, "admin_color", 0);
    let color = if let Value::String(c) = color { c } else { String::new() };
    body_class.push_str(&format!(" admin-color-{}", sanitize_html_class(ctx, &color, "modern")));
    if use_widgets_block_editor(ctx) {
        body_class.push_str(" wp-embed-responsive");
    }
    let admin_title = sprintf(&get_document_title_template(ctx), &[&__(ctx, "Loading&hellip;")]);

    e(ctx, &format!("<title>{}</title>\n\n<script>\nvar ajaxurl = ", esc_html(ctx, &admin_title)));
    let flags = rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() };
    e(ctx, &rf_core::util::php_json_encode(&json!(rf_core::links::admin_url_scheme(ctx, "admin-ajax.php", "relative")), flags));
    e(ctx, ",\n\tpagenow = 'customize';\n</script>\n\n");
    do_action(ctx, "customize_controls_print_styles", &[]);
    do_action(ctx, "customize_controls_print_scripts", &[]);
    do_action(ctx, "customize_controls_head", &[]);
    e(ctx, &format!("</head>\n<body class=\"{}\">\n<div class=\"wp-full-overlay expanded\">\n\t<form id=\"customize-controls\" class=\"wrap wp-full-overlay-sidebar\">\n\t\t<div id=\"customize-header-actions\" class=\"wp-full-overlay-header\">\n\t\t\t", esc_attr(ctx, &body_class)));
    let theme = rf_theme::themes::wp_get_theme(ctx, "", "");
    let compatible_wp = rf_theme::util::is_wp_version_compatible(&theme.get_str(ctx, "RequiresWP"));
    let compatible_php = rf_theme::util::is_php_version_compatible(&theme.get_str(ctx, "RequiresPHP"));
    e(ctx, "\t\t\t");
    if compatible_wp && compatible_php {
        let save_text = if is_theme_active(ctx) { __(ctx, "Publish") } else { __(ctx, "Activate &amp; Publish") };
        e(ctx, "\t\t\t\t");
        e(ctx, "\t\t\t\t<div id=\"customize-save-button-wrapper\" class=\"customize-save-button-wrapper\" >\n\t\t\t\t\t");
        rf_admin::template::submit_button(ctx, &save_text, "primary compact save", "save", false, None);
        e(ctx, &format!("\t\t\t\t\t<button id=\"publish-settings\" class=\"publish-settings button-primary button-compact button dashicons dashicons-admin-generic\" aria-label=\"{}\" aria-expanded=\"false\" disabled></button>\n\t\t\t\t</div>\n\t\t\t", esc_attr__(ctx, "Publish Settings")));
    } else {
        let save_text = _x(ctx, "Cannot Activate", "theme");
        e(ctx, "\t\t\t\t");
        e(ctx, &format!("\t\t\t\t<div id=\"customize-save-button-wrapper\" class=\"customize-save-button-wrapper disabled\" >\n\t\t\t\t\t<button class=\"button button-primary button-compact disabled\" aria-label=\"{}\" aria-expanded=\"false\" disabled>{save_text}</button>\n\t\t\t\t</div>\n\t\t\t", esc_attr__(ctx, "Publish Settings")));
    }
    let return_url = get_return_url(ctx, &mgr(ctx).borrow());
    e(ctx, &format!("\t\t\t<span class=\"spinner\"></span>\n\t\t\t<button type=\"button\" class=\"customize-controls-preview-toggle\">\n\t\t\t\t<span class=\"controls\">{}</span>\n\t\t\t\t<span class=\"preview\">{}</span>\n\t\t\t</button>\n\t\t\t<a class=\"customize-controls-close\" href=\"{}\">\n\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t", __(ctx, "Customize"), esc_html_x(ctx, "Preview", "noun"), esc_url(ctx, &return_url)));
    e(ctx, &__(ctx, "Close the Customizer and go back to the previous page"));
    e(ctx, "\t\t\t\t</span>\n\t\t\t</a>\n\t\t</div>\n\n\t\t<div id=\"customize-sidebar-outer-content\">\n\t\t\t<div id=\"customize-outer-theme-controls\">\n\t\t\t\t<ul class=\"customize-outer-pane-parent\"></ul>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<div id=\"widgets-right\" class=\"wp-clearfix\"><!-- For Widget Customizer, many widgets try to look for instances under div#widgets-right, so we have to add that ID to a container div in the Customizer for compat -->\n\t\t\t<div id=\"customize-notifications-area\" class=\"customize-control-notifications-container\">\n\t\t\t\t<ul></ul>\n\t\t\t</div>\n\t\t\t<div class=\"wp-full-overlay-sidebar-content\" tabindex=\"-1\">\n\t\t\t\t<div id=\"customize-info\" class=\"accordion-section customize-info\" data-block-theme=\"");
    e(ctx, if rf_theme::wp_is_block_theme(ctx) { "1" } else { "0" });
    e(ctx, "\">\n\t\t\t\t\t<div class=\"accordion-section-title\">\n\t\t\t\t\t\t<h2 class=\"preview-notice\">\n\t\t\t\t\t\t");
    e(ctx, &sprintf(&__(ctx, "You are customizing %s"), &[&format!("<strong class=\"panel-title site-title\">{}</strong>", get_bloginfo_filter(ctx, "name", "display"))]));
    e(ctx, "\t\t\t\t\t\t</h2>\n\t\t\t\t\t\t<button type=\"button\" class=\"customize-help-toggle dashicons dashicons-editor-help\" aria-expanded=\"false\"><span class=\"screen-reader-text\">\n\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "Help"));
    e(ctx, "\t\t\t\t\t\t</span></button>\n\t\t\t\t\t</div>\n\t\t\t\t\t<div class=\"customize-panel-description\">\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "The Customizer allows you to preview changes to your site before publishing them. You can navigate to different pages on your site within the preview. Edit shortcuts are shown for some editable elements. The Customizer is intended for use with non-block themes."));
    e(ctx, "\t\t\t\t\t\t</p>\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t");
    e(ctx, &__(ctx, "<a href=\"https://wordpress.org/documentation/article/customizer/\">Documentation on Customizer</a>"));
    e(ctx, "\t\t\t\t\t\t</p>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\n\t\t\t\t<div id=\"customize-theme-controls\">\n\t\t\t\t\t<ul class=\"customize-pane-parent\"></ul>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t</div>\n\n\t\t<div id=\"customize-footer-actions\" class=\"wp-full-overlay-footer\">\n\t\t\t<button type=\"button\" class=\"collapse-sidebar button\" aria-expanded=\"true\" aria-label=\"");
    e(ctx, &esc_attr_x(ctx, "Hide Controls", "label for hide controls button without length constraints"));
    e(ctx, "\">\n\t\t\t\t<span class=\"collapse-sidebar-arrow\" aria-hidden=\"true\"></span>\n\t\t\t\t<span class=\"collapse-sidebar-label\">");
    e(ctx, &_x(ctx, "Hide Controls", "short (~12 characters) label for hide controls button"));
    e(ctx, "</span>\n\t\t\t</button>\n\t\t\t");
    let devices = get_previewable_devices(ctx);
    e(ctx, "\t\t\t");
    if truthy(&devices) {
        e(ctx, "\t\t\t<div class=\"devices-wrapper\" role=\"group\" aria-label=\"");
        e(ctx, &esc_attr_x(ctx, "Responsive Views", "label for responsive previews group"));
        e(ctx, "\">\n\t\t\t\t<div class=\"devices\">\n\t\t\t\t\t");
        if let Value::Object(devs) = &devices {
            for (device, settings) in devs {
                e(ctx, "\t\t\t\t\t\t");
                let label = settings.get("label").cloned().unwrap_or(Value::Null);
                if !truthy(&label) {
                    continue;
                }
                let active = settings.get("default").is_some_and(truthy);
                let mut class = format!("preview-{device}");
                if active {
                    class.push_str(" active");
                }
                e(ctx, &format!(
                    "\t\t\t\t\t\t<button type=\"button\" class=\"{}\" aria-pressed=\"{}\" data-device=\"{}\">\n\t\t\t\t\t\t\t<span class=\"devices__preview-label\">{}</span>\n\t\t\t\t\t\t</button>\n\t\t\t\t\t",
                    esc_attr(ctx, &class),
                    if active { "1" } else { "" },
                    esc_attr(ctx, device),
                    esc_html(ctx, &vs(&label))
                ));
            }
        }
        e(ctx, "\t\t\t\t</div>\n\t\t\t</div>\n\t\t\t");
    }
    e(ctx, "\t\t</div>\n\t</form>\n\t<div id=\"customize-preview\" class=\"wp-full-overlay-main\"></div>\n\t");
    do_action(ctx, "customize_controls_print_footer_scripts", &[]);
    e(ctx, "</div>\n</body>\n</html>\n");
    Ok(finish(ctx))
}

/// `wp_use_widgets_block_editor()` (the `use_widgets_block_editor` filter over
/// `get_theme_support( 'widgets-block-editor' )`).
fn use_widgets_block_editor(ctx: &Ctx) -> bool {
    let supported = truthy(&rf_theme::supports::get_theme_support(ctx, "widgets-block-editor"));
    truthy(&apply_filters(ctx, "use_widgets_block_editor", json!(supported), &[]))
}

/// `$_SERVER['REQUEST_URI']`.
fn request_uri(ctx: &Ctx) -> String {
    if ctx.req.query_string.is_empty() { ctx.req.path.clone() } else { format!("{}?{}", ctx.req.path, ctx.req.query_string) }
}

/// `wp_site_icon()` while previewing in the Customizer (`is_customize_preview()`): without a
/// site icon the default `/favicon.ico` is served so the element can be updated.
fn wp_site_icon(ctx: &Ctx) {
    if rf_admin::admin_bar::has_site_icon(ctx) {
        rf_admin::header::wp_site_icon(ctx);
        return;
    }
    let tags = apply_filters(ctx, "site_icon_meta_tags", json!(["<link rel=\"icon\" href=\"/favicon.ico\" sizes=\"32x32\" />"]), &[]);
    for t in rf_admin::screen::value_to_str_list(&tags).iter().filter(|t| !t.is_empty()) {
        e(ctx, &format!("{t}\n"));
    }
}

/// `WP_Customize_Setting::preview()` for the settings with changeset values: options are
/// previewed through `pre_option_{$id}`, theme mods through `theme_mod_{$id}`.
fn preview_settings(ctx: &Ctx) {
    let previews: Vec<(String, String, Value)> = {
        let m = mgr(ctx);
        let m = m.borrow();
        m.post_values.iter().filter_map(|(id, v)| m.settings.get(id).map(|s| (s.kind.clone(), id.clone(), v.clone()))).collect()
    };
    for (kind, id, v) in previews {
        let tag = match kind.as_str() {
            "option" => format!("pre_option_{id}"),
            "theme_mod" => format!("theme_mod_{id}"),
            _ => continue,
        };
        rf_core::hooks::add_filter(ctx, &tag, "WP_Customize_Setting::_preview_filter", 10, move |_, _, _| v.clone());
    }
}

/// `set_changeset_lock( $changeset_post_id )` (with `refresh_changeset_lock()`).
fn set_changeset_lock(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let lock = vs(&rf_models::meta::get_post_meta(ctx, post_id, "_edit_lock", true)?);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let uid = current_user_id(ctx);
    let write = if !truthy(&json!(lock)) {
        true
    } else {
        lock.split(':').nth(1).is_some_and(|u| !u.is_empty() && u != "0" && rf_core::php::intval(u) == uid as i64)
    };
    if write {
        rf_models::meta::update_post_meta(ctx, post_id, "_edit_lock", json!(format!("{now}:{uid}")), &Value::String(String::new()))?;
    }
    Ok(())
}
