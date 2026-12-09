//! `_WP_Editors` / `wp_editor()` (wp-includes/class-wp-editor.php), Code-editor (Quicktags)
//! mode.
//!
//! The admin screens of this crate only use `wp_editor()` with `'tinymce' => false` (the
//! comment reply/quick-edit row and the comment edit form), so only the Quicktags path is
//! ported: the editor markup, `editor_settings()` (qtInit), `enqueue_scripts()`,
//! `editor_js()` and `wp_link_dialog()`. A `'tinymce' => true` request renders the same
//! Code editor (the TinyMCE configuration is not ported).

use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{add_action, apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};

/// The static state of `_WP_Editors` for one request.
#[derive(Default)]
struct EditorsState {
    /// `self::$qt_settings`.
    qt_settings: IndexMap<String, Map<String, Value>>,
    /// `self::$qt_buttons`.
    qt_buttons: Vec<String>,
    /// `self::$has_quicktags`.
    has_quicktags: bool,
    /// `self::$has_medialib`.
    has_medialib: bool,
    /// `! self::$editor_buttons_css`.
    editor_buttons_css_printed: bool,
    /// `self::$link_dialog_printed`.
    link_dialog_printed: bool,
}

/// `_WP_Editors::parse_settings( $editor_id, $settings )`.
pub fn parse_settings(ctx: &Ctx, editor_id: &str, settings: &Value) -> Map<String, Value> {
    let settings = apply_filters(ctx, "wp_editor_settings", settings.clone(), &[json!(editor_id)]);
    let mut set = match settings {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let defaults = json!({
        "wpautop": true,
        "media_buttons": true,
        "default_editor": "",
        "drag_drop_upload": false,
        "textarea_name": editor_id,
        "textarea_rows": 20,
        "tabindex": "",
        "tabfocus_elements": ":prev,:next",
        "editor_css": "",
        "editor_class": "",
        "teeny": false,
        "_content_editor_dfw": false,
        "tinymce": true,
        "quicktags": true,
    });
    if let Value::Object(d) = defaults {
        for (k, v) in d {
            set.entry(k).or_insert(v);
        }
    }
    let quicktags = truthy(&set["quicktags"]);
    if quicktags {
        ctx.st::<EditorsState>().borrow_mut().has_quicktags = true;
    }
    if let Some(h) = set.get("editor_height").filter(|v| truthy(v)).map(value_intval) {
        set.insert("editor_height".into(), json!(h.clamp(50, 5000)));
    }
    set
}

/// `wp_editor( $content, $editor_id, $settings )` / `_WP_Editors::editor()`.
pub fn wp_editor(ctx: &Ctx, content: &str, editor_id: &str, settings: &Value) {
    let mut set = parse_settings(ctx, editor_id, settings);
    let this_quicktags = truthy(&set["quicktags"]);
    let class = format!("{} wp-editor-area", esc_attr(ctx, &to_php_string(&set["editor_class"])));
    let editor_class = format!(" class=\"{}\"", class.trim());
    let tabindex = if truthy(&set["tabindex"]) { format!(" tabindex=\"{}\"", value_intval(&set["tabindex"])) } else { String::new() };
    let id_attr = esc_attr(ctx, editor_id);
    let height = match set.get("editor_height").filter(|v| truthy(v)) {
        Some(h) => format!(" style=\"height: {}px\"", value_intval(h)),
        None => format!(" rows=\"{}\"", value_intval(&set["textarea_rows"])),
    };
    if !can(ctx, "upload_files") {
        set.insert("media_buttons".into(), json!(false));
    }
    let mut wrap_class = "wp-core-ui wp-editor-wrap html-active".to_string();
    if truthy(&set["_content_editor_dfw"]) {
        wrap_class.push_str(" has-dfw");
    }
    ctx.echo(&format!("<div id=\"wp-{id_attr}-wrap\" class=\"{wrap_class}\">"));
    let print_css = !ctx.st::<EditorsState>().borrow().editor_buttons_css_printed;
    if print_css {
        crate::header::flush_assets(ctx);
        rf_assets::styles::wp_print_styles(ctx, Some(vec!["editor-buttons".into()]));
        crate::header::flush_assets(ctx);
        ctx.st::<EditorsState>().borrow_mut().editor_buttons_css_printed = true;
    }
    let editor_css = to_php_string(&set["editor_css"]);
    if truthy(&set["editor_css"]) {
        ctx.echo(&format!("{editor_css}\n"));
    }
    if truthy(&set["media_buttons"]) {
        ctx.st::<EditorsState>().borrow_mut().has_medialib = true;
        ctx.echo(&format!("<div id=\"wp-{id_attr}-editor-tools\" class=\"wp-editor-tools hide-if-no-js\">"));
        ctx.echo(&format!("<div id=\"wp-{id_attr}-media-buttons\" class=\"wp-media-buttons\">"));
        do_action(ctx, "media_buttons", &[json!(editor_id)]);
        ctx.echo("</div>\n");
        ctx.echo("<div class=\"wp-editor-tabs\"></div>\n");
        ctx.echo("</div>\n");
    }
    let mut toolbar = String::new();
    if this_quicktags {
        let is_post_screen = crate::screen::get_current_screen(ctx).is_some_and(|s| s.borrow().base == "post");
        let toolbar_id = if editor_id == "content" && is_post_screen { "ed_toolbar".to_string() } else { format!("qt_{id_attr}_toolbar") };
        toolbar = format!("<div id=\"{toolbar_id}\" class=\"quicktags-toolbar hide-if-no-js\"></div>");
    }
    let the_editor = to_php_string(&apply_filters(
        ctx,
        "the_editor",
        json!(format!(
            "<div id=\"wp-{id_attr}-editor-container\" class=\"wp-editor-container\">{toolbar}<textarea{editor_class}{height}{tabindex} cols=\"40\" name=\"{}\" id=\"{id_attr}\">%s</textarea></div>",
            esc_attr(ctx, &to_php_string(&set["textarea_name"]))
        )),
        &[],
    ));
    let mut content = to_php_string(&apply_filters(ctx, "the_editor_content", json!(content), &[json!("html")]));
    if has_filter(ctx, "htmledit_pre") {
        content = to_php_string(&apply_filters(ctx, "htmledit_pre", json!(content), &[]));
    }
    if content.to_ascii_lowercase().contains("textarea") {
        content = regex::Regex::new("(?i)</textarea").unwrap().replace_all(&content, "&lt;/textarea").into_owned();
    }
    ctx.echo(&sprintf(&the_editor, &[&content]));
    ctx.echo("\n</div>\n\n");
    editor_settings(ctx, editor_id, &set);
}

/// `_WP_Editors::editor_settings( $editor_id, $set )` (Quicktags part) — also hooks
/// `enqueue_scripts` (1) and `editor_js` (50) on `admin_print_footer_scripts`.
pub fn editor_settings(ctx: &Ctx, editor_id: &str, set: &Map<String, Value>) {
    let tag = if ctx.is_admin() { "admin_print_footer_scripts" } else { "wp_print_footer_scripts" };
    add_action(ctx, tag, "_WP_Editors::editor_js", 50, |ctx, _| editor_js(ctx));
    add_action(ctx, tag, "_WP_Editors::enqueue_scripts", 1, |ctx, _| enqueue_scripts(ctx, false));
    if !truthy(&set["quicktags"]) {
        return;
    }
    let mut qt = Map::new();
    qt.insert("id".into(), json!(editor_id));
    qt.insert("buttons".into(), json!(""));
    if let Value::Object(m) = &set["quicktags"] {
        for (k, v) in m {
            qt.insert(k.clone(), v.clone());
        }
    }
    if !truthy(&qt["buttons"]) {
        qt.insert("buttons".into(), json!("strong,em,link,block,del,ins,img,ul,ol,li,code,more,close"));
    }
    if truthy(&set["_content_editor_dfw"]) {
        let b = format!("{},dfw", to_php_string(&qt["buttons"]));
        qt.insert("buttons".into(), json!(b));
    }
    let qt = match apply_filters(ctx, "quicktags_settings", Value::Object(qt.clone()), &[json!(editor_id)]) {
        Value::Object(m) => m,
        _ => qt,
    };
    let buttons: Vec<String> = to_php_string(&qt["buttons"]).split(',').map(str::to_string).collect();
    let st = ctx.st::<EditorsState>();
    let mut st = st.borrow_mut();
    st.qt_settings.insert(editor_id.to_string(), qt);
    st.qt_buttons.extend(buttons);
}

/// `_WP_Editors::_parse_init( $init )`.
fn parse_init(init: &Map<String, Value>) -> String {
    let function_re = regex::Regex::new(r"^\(?function ?\(").unwrap();
    let mut options = String::new();
    for (key, value) in init {
        match value {
            Value::Bool(b) => options.push_str(&format!("{key}:{},", if *b { "true" } else { "false" })),
            Value::String(s)
                if !s.is_empty()
                    && ((s.starts_with('{') && s.ends_with('}'))
                        || (s.starts_with('[') && s.ends_with(']'))
                        || function_re.is_match(s)) =>
            {
                options.push_str(&format!("{key}:{s},"));
            }
            v => options.push_str(&format!("{key}:\"{}\",", to_php_string(v))),
        }
    }
    format!("{{{}}}", options.trim_matches(|c| c == ' ' || c == ','))
}

/// `_WP_Editors::enqueue_scripts( $default_scripts )`.
pub fn enqueue_scripts(ctx: &Ctx, default_scripts: bool) {
    let (has_qt, link, medialib) = {
        let st = ctx.st::<EditorsState>();
        let st = st.borrow();
        (st.has_quicktags, st.qt_buttons.iter().any(|b| b == "link"), st.has_medialib)
    };
    if default_scripts {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "editor");
    }
    if default_scripts || has_qt {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "quicktags");
        rf_assets::styles::wp_enqueue_style_handle(ctx, "buttons");
    }
    if default_scripts || link {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wplink");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "jquery-ui-autocomplete");
    }
    if medialib {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "thickbox");
        rf_assets::styles::wp_enqueue_style_handle(ctx, "thickbox");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "media-upload");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-embed");
    } else if default_scripts {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "media-upload");
    }
    do_action(ctx, "wp_enqueue_editor", &[json!({"tinymce": default_scripts, "quicktags": default_scripts || has_qt})]);
}

/// `_WP_Editors::editor_js()` (no TinyMCE instances: `mceInit: {}`).
pub fn editor_js(ctx: &Ctx) {
    let (qt_settings, link) = {
        let st = ctx.st::<EditorsState>();
        let st = st.borrow();
        (st.qt_settings.clone(), st.qt_buttons.iter().any(|b| b == "link"))
    };
    let qt_init = if qt_settings.is_empty() {
        "{}".to_string()
    } else {
        let parts: Vec<String> = qt_settings.iter().map(|(id, init)| format!("'{id}':{},", parse_init(init))).collect();
        format!("{{{}}}", parts.concat().trim_matches(','))
    };
    let mut r = Map::new();
    r.insert("plugins".into(), json!(""));
    r.insert("theme".into(), json!("modern"));
    r.insert("language".into(), json!(""));
    let suffix = if ctx.cfg().constant_bool("SCRIPT_DEBUG", false) { "" } else { ".min" };
    let baseurl = rf_core::links::includes_url(ctx, "js/tinymce");
    do_action(ctx, "before_wp_tiny_mce", &[json!([])]);
    ctx.echo(&format!(
        "\n\t\t<script>\n\t\ttinyMCEPreInit = {{\n\t\t\tbaseURL: \"{baseurl}\",\n\t\t\tsuffix: \"{suffix}\",\n\t\t\t\t\t\tmceInit: {{}},\n\t\t\tqtInit: {qt_init},\n\t\t\tref: {},\n\t\t\tload_ext: function(url,lang){{var sl=tinymce.ScriptLoader;sl.markDone(url+'/langs/'+lang+'.js');sl.markDone(url+'/langs/'+lang+'_dlg.js');}}\n\t\t}};\n\t\t</script>\n\t\t",
        parse_init(&r)
    ));
    do_action(ctx, "wp_tiny_mce_init", &[json!([])]);
    let ajaxurl = if ctx.is_admin() {
        String::new()
    } else {
        format!("var ajaxurl = \"{}\";", rf_core::links::admin_url_scheme(ctx, "admin-ajax.php", "relative"))
    };
    ctx.echo(&format!("\t\t<script>\n\t\t{ajaxurl}\n{EDITOR_INIT_JS}"));
    if link {
        wp_link_dialog(ctx);
    }
    do_action(ctx, "after_wp_tiny_mce", &[json!([])]);
}

const EDITOR_INIT_JS: &str = "\t\t( function() {\n\t\t\tvar initialized = [];\n\t\t\tvar initialize  = function() {\n\t\t\t\tvar init, id, inPostbox, $wrap;\n\t\t\t\tvar readyState = document.readyState;\n\n\t\t\t\tif ( readyState !== 'complete' && readyState !== 'interactive' ) {\n\t\t\t\t\treturn;\n\t\t\t\t}\n\n\t\t\t\tfor ( id in tinyMCEPreInit.mceInit ) {\n\t\t\t\t\tif ( initialized.indexOf( id ) > -1 ) {\n\t\t\t\t\t\tcontinue;\n\t\t\t\t\t}\n\n\t\t\t\t\tinit      = tinyMCEPreInit.mceInit[id];\n\t\t\t\t\t$wrap     = tinymce.$( '#wp-' + id + '-wrap' );\n\t\t\t\t\tinPostbox = $wrap.parents( '.postbox' ).length > 0;\n\n\t\t\t\t\tif (\n\t\t\t\t\t\t! init.wp_skip_init &&\n\t\t\t\t\t\t( $wrap.hasClass( 'tmce-active' ) || ! tinyMCEPreInit.qtInit.hasOwnProperty( id ) ) &&\n\t\t\t\t\t\t( readyState === 'complete' || ( ! inPostbox && readyState === 'interactive' ) )\n\t\t\t\t\t) {\n\t\t\t\t\t\ttinymce.init( init );\n\t\t\t\t\t\tinitialized.push( id );\n\n\t\t\t\t\t\tif ( ! window.wpActiveEditor ) {\n\t\t\t\t\t\t\twindow.wpActiveEditor = id;\n\t\t\t\t\t\t}\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\n\t\t\tif ( typeof tinymce !== 'undefined' ) {\n\t\t\t\tif ( tinymce.Env.ie && tinymce.Env.ie < 11 ) {\n\t\t\t\t\ttinymce.$( '.wp-editor-wrap ' ).removeClass( 'tmce-active' ).addClass( 'html-active' );\n\t\t\t\t} else {\n\t\t\t\t\tif ( document.readyState === 'complete' ) {\n\t\t\t\t\t\tinitialize();\n\t\t\t\t\t} else {\n\t\t\t\t\t\tdocument.addEventListener( 'readystatechange', initialize );\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\n\t\t\tif ( typeof quicktags !== 'undefined' ) {\n\t\t\t\tfor ( id in tinyMCEPreInit.qtInit ) {\n\t\t\t\t\tquicktags( tinyMCEPreInit.qtInit[id] );\n\n\t\t\t\t\tif ( ! window.wpActiveEditor ) {\n\t\t\t\t\t\twindow.wpActiveEditor = id;\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}());\n\t\t</script>\n\t\t";

/// `_WP_Editors::wp_link_dialog()` (printed once).
pub fn wp_link_dialog(ctx: &Ctx) {
    {
        let st = ctx.st::<EditorsState>();
        let mut st = st.borrow_mut();
        if st.link_dialog_printed {
            return;
        }
        st.link_dialog_printed = true;
    }
    ctx.echo(&format!(
        "\t\t<div id=\"wp-link-backdrop\" style=\"display: none\"></div>\n\t\t<div id=\"wp-link-wrap\" class=\"wp-core-ui\" style=\"display: none\" role=\"dialog\" aria-modal=\"true\" aria-labelledby=\"link-modal-title\">\n\t\t<form id=\"wp-link\" tabindex=\"-1\">\n\t\t{}\t\t<h1 id=\"link-modal-title\">{}</h1>\n\t\t<button type=\"button\" id=\"wp-link-close\"><span class=\"screen-reader-text\">\n\t\t\t{}\t\t</span></button>\n\t\t<div id=\"link-selector\">\n\t\t\t<div id=\"link-options\">\n\t\t\t\t<p class=\"howto\" id=\"wplink-enter-url\">{}</p>\n\t\t\t\t<div>\n\t\t\t\t\t<label><span>{}</span>\n\t\t\t\t\t<input id=\"wp-link-url\" type=\"text\" aria-describedby=\"wplink-enter-url\" /></label>\n\t\t\t\t</div>\n\t\t\t\t<div class=\"wp-link-text-field\">\n\t\t\t\t\t<label><span>{}</span>\n\t\t\t\t\t<input id=\"wp-link-text\" type=\"text\" /></label>\n\t\t\t\t</div>\n\t\t\t\t<div class=\"link-target\">\n\t\t\t\t\t<label><span></span>\n\t\t\t\t\t<input type=\"checkbox\" id=\"wp-link-target\" /> {}</label>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t\t<p class=\"howto\" id=\"wplink-link-existing-content\">{}</p>\n\t\t\t<div id=\"search-panel\">\n\t\t\t\t<div class=\"link-search-wrapper\">\n\t\t\t\t\t<label>\n\t\t\t\t\t\t<span class=\"search-label\">{}</span>\n\t\t\t\t\t\t<input type=\"search\" id=\"wp-link-search\" class=\"link-search-field\" autocomplete=\"off\" aria-describedby=\"wplink-link-existing-content\" />\n\t\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t\t</label>\n\t\t\t\t</div>\n\t\t\t\t<div id=\"search-results\" class=\"query-results\" tabindex=\"0\">\n\t\t\t\t\t<ul></ul>\n\t\t\t\t\t<div class=\"river-waiting\">\n\t\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t\t<div id=\"most-recent-results\" class=\"query-results\" tabindex=\"0\">\n\t\t\t\t\t<div class=\"query-notice\" id=\"query-notice-message\">\n\t\t\t\t\t\t<em class=\"query-notice-default\">{}</em>\n\t\t\t\t\t\t<em class=\"query-notice-hint screen-reader-text\">\n\t\t\t\t\t\t\t{}\t\t\t\t\t\t</em>\n\t\t\t\t\t</div>\n\t\t\t\t\t<ul></ul>\n\t\t\t\t\t<div class=\"river-waiting\">\n\t\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t</div>\n\t\t<div class=\"submitbox\">\n\t\t\t<div id=\"wp-link-cancel\">\n\t\t\t\t<button type=\"button\" class=\"button\">{}</button>\n\t\t\t</div>\n\t\t\t<div id=\"wp-link-update\">\n\t\t\t\t<input type=\"submit\" value=\"{}\" class=\"button button-primary\" id=\"wp-link-submit\" name=\"wp-link-submit\">\n\t\t\t</div>\n\t\t</div>\n\t\t</form>\n\t\t</div>\n\t\t",
        wp_nonce_field(ctx, "internal-linking", "_ajax_linking_nonce", false),
        __(ctx, "Insert/edit link"),
        __(ctx, "Close"),
        __(ctx, "Enter the destination URL"),
        __(ctx, "URL"),
        __(ctx, "Link Text"),
        __(ctx, "Open link in a new tab"),
        __(ctx, "Or link to existing content"),
        __(ctx, "Search"),
        __(ctx, "No search term specified. Showing recent items."),
        __(ctx, "Search or use up and down arrow keys to select an item."),
        __(ctx, "Cancel"),
        esc_attr__(ctx, "Add Link"),
    ));
}
