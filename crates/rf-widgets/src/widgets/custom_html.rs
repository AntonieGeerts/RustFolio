//! `WP_Widget_Custom_HTML` (class-wp-widget-custom-html.php).

use crate::util::{__, arg, esc_attr, esc_html, esc_textarea, esc_url, get, json_hex_tag_unescaped_slashes, parse_args, s, sanitize_text_field, sprintf, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, Map, Value, json};
use std::rc::Rc;
use std::sync::Arc;

pub struct CustomHtml;

/// `new WP_Widget_Custom_HTML()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_custom_html", "description": __(ctx, "Arbitrary HTML code."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Custom_HTML", "custom_html", &__(ctx, "Custom HTML"), ops, json!({"width": 400, "height": 350}), Arc::new(CustomHtml))
}

/// `array_merge( $this->default_instance, $instance )`.
fn with_defaults(instance: &Value) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("title".into(), json!(""));
    m.insert("content".into(), json!(""));
    for (k, v) in crate::util::to_map(instance) {
        m.insert(k, v);
    }
    m
}

impl WidgetImpl for CustomHtml {
    fn register_once(&self, ctx: &Ctx, w: &Rc<WpWidget>) {
        let id_base = w.id_base.clone();
        rf_core::hooks::add_action(ctx, "admin_print_scripts-widgets.php", "WP_Widget_Custom_HTML::enqueue_admin_scripts", 10, move |ctx, _| enqueue_admin_scripts(ctx, &id_base));
        rf_core::hooks::add_action(ctx, "admin_footer-widgets.php", "WP_Widget_Custom_HTML::render_control_template_scripts", 10, |ctx, _| render_control_template_scripts(ctx));
        rf_core::hooks::add_action(ctx, "admin_head-widgets.php", "WP_Widget_Custom_HTML::add_help_text", 10, |ctx, _| add_help_text(ctx));
    }

    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let original = super::text::begin_post_context(ctx, "WP_Widget_Custom_HTML::_filter_gallery_shortcode_attrs");
        let instance_m = with_defaults(instance);
        let instance = Value::Object(instance_m.clone());
        let title = widget_title(ctx, &s(get(&instance, "title")), &instance, &w.id_base);
        let mut sim = instance_m.clone();
        sim.insert("text".into(), get(&instance, "content").clone());
        sim.insert("filter".into(), json!(false));
        sim.insert("visual".into(), json!(false));
        sim.shift_remove("content");
        let content = apply_filters(ctx, "widget_text", get(&instance, "content").clone(), &[Value::Object(sim), w.to_value()]);
        let content = s(&apply_filters(ctx, "widget_custom_html_content", content, &[instance.clone(), w.to_value()]));
        super::text::end_post_context(ctx, "WP_Widget_Custom_HTML::_filter_gallery_shortcode_attrs", original);
        static RE: once_cell::sync::Lazy<fancy_regex::Regex> = once_cell::sync::Lazy::new(|| fancy_regex::Regex::new(r#"(?<=\sclass=["'])"#).unwrap());
        let before_widget = RE.replace_all(&arg(args, "before_widget"), "widget_text ").into_owned();
        ctx.echo(&before_widget);
        if rf_core::php::truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        ctx.echo("<div class=\"textwidget custom-html-widget\">");
        ctx.echo(&content);
        ctx.echo("</div>");
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let mut instance = with_defaults(old);
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(new, "title")))));
        let content = if crate::util::current_user_can(ctx, "unfiltered_html") { get(new, "content").clone() } else { json!(rf_formatting::kses::wp_kses_post(ctx, &s(get(new, "content")))) };
        instance.insert("content".into(), content);
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"title": "", "content": ""})));
        ctx.echo(&t(
            "\t\t<input id=\"@@\" name=\"@@\" class=\"title sync-input\" type=\"hidden\" value=\"@@\" />\n\t\t<textarea id=\"@@\" name=\"@@\" class=\"content sync-input\" hidden>@@</textarea>\n\t\t",
            &[&w.get_field_id("title"), &w.get_field_name("title"), &esc_attr(ctx, &s(get(&i, "title"))), &w.get_field_id("content"), &w.get_field_name("content"), &esc_textarea(ctx, &s(get(&i, "content")))],
        ));
        Value::Null
    }
}

/// `WP_Widget_Custom_HTML::enqueue_admin_scripts()`.
pub fn enqueue_admin_scripts(ctx: &Ctx, id_base: &str) {
    let mut settings = crate::slots::wp_enqueue_code_editor(ctx, &json!({"type": "text/html", "codemirror": {"indentUnit": 2, "tabSize": 2}}));
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "custom-html-widgets");
    rf_assets::scripts::wp_add_inline_script(ctx, "custom-html-widgets", &format!("wp.customHtmlWidgets.idBases.push( {} );", json_hex_tag_unescaped_slashes(&json!(id_base))), "after");
    if !rf_core::php::truthy(&settings) {
        settings = json!({"disabled": true});
    }
    rf_assets::scripts::wp_add_inline_script(ctx, "custom-html-widgets", &format!("wp.customHtmlWidgets.init( {} );", json_hex_tag_unescaped_slashes(&settings)), "after");
    let (sg, pl) = ("There is %d error which must be fixed before you can save.", "There are %d errors which must be fixed before you can save.");
    let l10n = json!({"errorNotice": {"singular": rf_l10n::_n(ctx, sg, pl, 1, "default"), "plural": rf_l10n::_n(ctx, sg, pl, 2, "default")}});
    rf_assets::scripts::wp_add_inline_script(ctx, "custom-html-widgets", &format!("jQuery.extend( wp.customHtmlWidgets.l10n, {} );", json_hex_tag_unescaped_slashes(&l10n)), "after");
}

/// `WP_Widget_Custom_HTML::render_control_template_scripts()`.
pub fn render_control_template_scripts(ctx: &Ctx) {
    let mut out = t(
        "\t\t<script type=\"text/html\" id=\"tmpl-widget-custom-html-control-fields\">\n\t\t\t<# var elementIdPrefix = 'el' + String( Math.random() ).replace( /\\D/g, '' ) + '_' #>\n\t\t\t<p>\n\t\t\t\t<label for=\"{{ elementIdPrefix }}title\">@@</label>\n\t\t\t\t<input id=\"{{ elementIdPrefix }}title\" type=\"text\" class=\"widefat title\">\n\t\t\t</p>\n\n\t\t\t<p>\n\t\t\t\t<label for=\"{{ elementIdPrefix }}content\" id=\"{{ elementIdPrefix }}content-label\">@@</label>\n\t\t\t\t<textarea id=\"{{ elementIdPrefix }}content\" class=\"widefat code content\" rows=\"16\" cols=\"20\"></textarea>\n\t\t\t</p>\n\n\t\t\t",
        &[&esc_html(ctx, &__(ctx, "Title:")), &esc_html(ctx, &__(ctx, "Content:"))],
    );
    if !crate::util::current_user_can(ctx, "unfiltered_html") {
        out.push_str("\t\t\t\t\t\t\t\t");
        let allowed = rf_formatting::kses::wp_kses_allowed_html(ctx, "post");
        let disallowed: Vec<&str> = ["script", "iframe", "form", "input", "style"].into_iter().filter(|t| get(&allowed, t).is_null()).collect();
        if !disallowed.is_empty() {
            out.push_str(&t(
                "\t\t\t\t\t<# if ( data.codeEditorDisabled ) { #>\n\t\t\t\t\t\t<p>\n\t\t\t\t\t\t\t@@\t\t\t\t\t\t\t<code>@@</code>\n\t\t\t\t\t\t</p>\n\t\t\t\t\t<# } #>\n\t\t\t\t",
                &[&__(ctx, "Some HTML tags are not permitted, including:"), &disallowed.join("</code>, <code>")],
            ));
        }
        out.push_str("\t\t\t");
    }
    out.push_str("\n\t\t\t<div class=\"code-editor-error-container\"></div>\n\t\t</script>\n\t\t");
    ctx.echo(&out);
}

/// `WP_Widget_Custom_HTML::add_help_text()`.
pub fn add_help_text(ctx: &Ctx) {
    let Some(screen) = rf_admin::screen::get_current_screen(ctx) else {
        return;
    };
    let mut content = format!("<p>{}</p>", __(ctx, "Use the Custom HTML widget to add arbitrary HTML code to your widget areas."));
    let uid = rf_models::users::get_current_user_id(ctx);
    let sh = rf_models::users::get_user_meta(ctx, uid, "syntax_highlighting", true);
    if s(&sh) != "false" {
        content.push_str("<p>");
        content.push_str(&sprintf(
            &__(ctx, "The edit field automatically highlights code syntax. You can disable this in your <a href=\"%1$s\" %2$s>user profile%3$s</a> to work in plain text mode."),
            &[
                &esc_url(ctx, &rf_admin::links::get_edit_profile_url(ctx, uid, "admin")),
                "class=\"external-link\" target=\"_blank\"",
                &format!("<span class=\"screen-reader-text\"> {}</span>", __(ctx, "(opens in a new tab)")),
            ],
        ));
        content.push_str("</p>");
        content.push_str(&format!("<p id=\"editor-keyboard-trap-help-1\">{}</p>", __(ctx, "When using a keyboard to navigate:")));
        content.push_str("<ul>");
        content.push_str(&format!("<li id=\"editor-keyboard-trap-help-2\">{}</li>", __(ctx, "In the editing area, the Tab key enters a tab character.")));
        content.push_str(&format!("<li id=\"editor-keyboard-trap-help-3\">{}</li>", __(ctx, "To move away from this area, press the Esc key followed by the Tab key.")));
        content.push_str(&format!("<li id=\"editor-keyboard-trap-help-4\">{}</li>", __(ctx, "Screen reader users: when in forms mode, you may need to press the Esc key twice.")));
        content.push_str("</ul>");
    }
    let tab = rf_admin::screen::HelpTab::new("custom_html_widget", &__(ctx, "Custom HTML Widget"), &content);
    screen.borrow_mut().add_help_tab(ctx, tab);
}
