//! `WP_Widget_Text` (class-wp-widget-text.php).

use crate::util::{__, arg, checked1, esc_attr, esc_html, esc_textarea, get, isset, json_hex_tag_unescaped_slashes, not_empty, parse_args, s, sanitize_text_field, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::{apply_filters, has_filter_id};
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Value, json};
use std::rc::Rc;
use std::sync::Arc;

pub struct Text;

/// `new WP_Widget_Text()`.
pub fn new(ctx: &Ctx) -> WpWidget {
    let ops = json!({"classname": "widget_text", "description": __(ctx, "Arbitrary text."), "customize_selective_refresh": true, "show_instance_in_rest": true});
    WpWidget::new("WP_Widget_Text", "text", &__(ctx, "Text"), ops, json!({"width": 400, "height": 350}), Arc::new(Text))
}

/// `_filter_gallery_shortcode_attrs()` of the Text / Custom HTML widgets.
pub(crate) fn filter_gallery_shortcode_attrs(ctx: &Ctx, attrs: Value) -> Value {
    if !rf_query::conditionals::is_singular(ctx, &Value::Null) && !not_empty(&attrs, "id") && !not_empty(&attrs, "include") {
        let mut m = crate::util::to_map(&attrs);
        m.insert("id".into(), json!(-1));
        return Value::Object(m);
    }
    attrs
}

/// Set the global `$post` to the queried object on singular views (null elsewhere) and add
/// the gallery-attrs filter; returns the original post for [`end_post_context`].
pub(crate) fn begin_post_context(ctx: &Ctx, filter_id: &'static str) -> Option<rf_models::Post> {
    let original = rf_query::state::global_post(ctx);
    let post = if rf_query::conditionals::is_singular(ctx, &Value::Null) {
        match rf_query::conditionals::get_queried_object(ctx) {
            Some(rf_query::query::QueriedObject::Post(p)) => Some(p),
            _ => None,
        }
    } else {
        None
    };
    rf_query::state::set_global_post(ctx, post);
    rf_core::hooks::add_filter(ctx, "shortcode_atts_gallery", filter_id, 10, |ctx, v, _| filter_gallery_shortcode_attrs(ctx, v));
    original
}

/// Restore the global `$post` and remove the gallery-attrs filter.
pub(crate) fn end_post_context(ctx: &Ctx, filter_id: &str, original: Option<rf_models::Post>) {
    rf_query::state::set_global_post(ctx, original);
    rf_core::hooks::remove_filter(ctx, "shortcode_atts_gallery", filter_id, Some(10));
}

/// `WP_Widget_Text::is_legacy_instance( $instance )`.
pub fn is_legacy_instance(ctx: &Ctx, instance: &Value) -> bool {
    if isset(instance, "visual") {
        return !truthy(get(instance, "visual"));
    }
    if isset(instance, "filter") && get(instance, "filter") == &json!("content") {
        return false;
    }
    if !not_empty(instance, "text") {
        return false;
    }
    let text = s(get(instance, "text"));
    let wpautop = not_empty(instance, "filter");
    let has_line_breaks = crate::util::trim(&text).contains('\n');
    if !wpautop && has_line_breaks {
        return true;
    }
    if text.contains("<!--") {
        return true;
    }
    let _ = ctx;
    has_unsafe_markup(&text)
}

/// The DOMDocument walk of `is_legacy_instance()`: true when the markup contains an element
/// or attribute outside the safe list, or an empty non-void element.
fn has_unsafe_markup(html: &str) -> bool {
    fn safe_attrs(tag: &str) -> Option<&'static [&'static str]> {
        Some(match tag {
            "strong" | "em" | "b" | "i" | "u" | "s" | "ul" | "ol" | "li" | "hr" | "abbr" | "acronym" | "code" | "dfn" => &[],
            "a" => &["href"],
            "img" => &["src", "alt"],
            _ => return None,
        })
    }
    const SAFE_EMPTY: [&str; 3] = ["img", "hr", "iframe"];
    let Some(mut p) = rf_html::html_processor::HtmlProcessor::create_fragment(html) else {
        return true;
    };
    // Open elements: (tag, has non-whitespace text).
    let mut stack: Vec<(String, bool)> = vec![];
    let is_ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B');
    while p.next_token() {
        let ty = p.get_token_type().unwrap_or_default();
        if ty == "#tag" {
            let tag = p.get_tag().unwrap_or_default().to_lowercase();
            if p.is_tag_closer() {
                if let Some(pos) = stack.iter().rposition(|(t, _)| *t == tag) {
                    while stack.len() > pos {
                        let (t, has_text) = stack.pop().unwrap_or_default();
                        if !SAFE_EMPTY.contains(&t.as_str()) && !has_text {
                            return true;
                        }
                    }
                }
                continue;
            }
            let Some(allowed) = safe_attrs(&tag) else {
                return true;
            };
            for name in p.get_attribute_names_with_prefix("").unwrap_or_default() {
                if !allowed.contains(&name.to_lowercase().as_str()) {
                    return true;
                }
            }
            if p.expects_closer(None).unwrap_or(false) {
                stack.push((tag, false));
            } else if !SAFE_EMPTY.contains(&tag.as_str()) {
                return true;
            }
        } else if ty == "#text" && !p.get_modifiable_text().trim_matches(is_ws).is_empty() {
            for e in stack.iter_mut() {
                e.1 = true;
            }
        }
    }
    if p.get_last_error().is_some() {
        return true;
    }
    stack.iter().any(|(t, has_text)| !SAFE_EMPTY.contains(&t.as_str()) && !has_text)
}

/// `WP_Widget_Text::inject_video_max_width_style( $matches )`.
pub fn inject_video_max_width_style(html: &str) -> String {
    static H: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r#"\sheight="\d+""#).unwrap());
    static W: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r#"\swidth="\d+""#).unwrap());
    static PX: once_cell::sync::Lazy<fancy_regex::Regex> = once_cell::sync::Lazy::new(|| fancy_regex::Regex::new(r"(?<=width:)\s*\d+px(?=;?)").unwrap());
    let html = H.replace_all(html, "");
    let html = W.replace_all(&html, "");
    PX.replace_all(&html, "100%").into_owned()
}

/// `preg_replace_callback( '#<(video|iframe|object|embed)\s[^>]*>#i', inject_video_max_width_style, $text )`.
pub fn inject_video_styles(text: &str) -> String {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)<(video|iframe|object|embed)\s[^>]*>").unwrap());
    RE.replace_all(text, |c: &regex::Captures| inject_video_max_width_style(&c[0])).into_owned()
}

impl WidgetImpl for Text {
    fn register_once(&self, ctx: &Ctx, w: &Rc<WpWidget>) {
        if w.is_preview(ctx) {
            rf_core::hooks::add_action(ctx, "wp_enqueue_scripts", "WP_Widget_Text::enqueue_preview_scripts", 10, |ctx, _| {
                rf_media::shortcodes::wp_playlist_scripts(ctx);
                rf_media::shortcodes::wp_playlist_scripts(ctx);
            });
        }
        let id_base = w.id_base.clone();
        rf_core::hooks::add_action(ctx, "admin_print_scripts-widgets.php", "WP_Widget_Text::enqueue_admin_scripts", 10, move |ctx, _| enqueue_admin_scripts(ctx, &id_base));
        rf_core::hooks::add_action(ctx, "admin_footer-widgets.php", "WP_Widget_Text::render_control_template_scripts", 10, |ctx, _| render_control_template_scripts(ctx));
    }

    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let title = if not_empty(instance, "title") { s(get(instance, "title")) } else { String::new() };
        let title = widget_title(ctx, &title, instance, &w.id_base);
        let mut text = if not_empty(instance, "text") { s(get(instance, "text")) } else { String::new() };
        let mut is_visual = not_empty(instance, "visual") && not_empty(instance, "filter");
        if !is_visual {
            is_visual = isset(instance, "filter") && get(instance, "filter") == &json!("content");
        }
        let mut instance = instance.clone();
        if is_visual {
            let mut m = crate::util::to_map(&instance);
            m.insert("filter".into(), json!(true));
            m.insert("visual".into(), json!(true));
            instance = Value::Object(m);
        }
        let do_shortcode_priority = has_filter_id(ctx, "widget_text", "do_shortcode");
        let suspended = if is_visual && do_shortcode_priority.is_some() { rf_core::hooks::get_callback(ctx, "widget_text", "do_shortcode") } else { None };
        if let Some((prio, _)) = &suspended {
            rf_core::hooks::remove_filter(ctx, "widget_text", "do_shortcode", Some(*prio));
        }
        let original = begin_post_context(ctx, "WP_Widget_Text::_filter_gallery_shortcode_attrs");
        text = s(&apply_filters(ctx, "widget_text", json!(text), &[instance.clone(), w.to_value()]));
        if is_visual {
            text = s(&apply_filters(ctx, "widget_text_content", json!(text), &[instance.clone(), w.to_value()]));
        } else {
            if not_empty(&instance, "filter") {
                text = rf_formatting::autop::wpautop(&text, true);
            }
            if has_filter_id(ctx, "widget_text_content", "do_shortcode").is_some() && do_shortcode_priority.is_none() {
                if not_empty(&instance, "filter") {
                    text = rf_formatting::autop::shortcode_unautop(ctx, &text);
                }
                text = rf_formatting::shortcodes::do_shortcode(ctx, &text, false);
            }
        }
        end_post_context(ctx, "WP_Widget_Text::_filter_gallery_shortcode_attrs", original);
        if let Some((prio, cb)) = suspended {
            rf_core::hooks::add_filter_arc(ctx, "widget_text", "do_shortcode", prio, cb);
        }
        ctx.echo(&arg(args, "before_widget"));
        if truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let text = inject_video_styles(&text);
        ctx.echo(&t("\t\t\t<div class=\"textwidget\">@@</div>\n\t\t", &[&text]));
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, _w: &WpWidget, new: &Value, old: &Value) -> Value {
        let new = Value::Object(parse_args(new, &json!({"title": "", "text": "", "filter": false, "visual": null})));
        let mut instance = crate::util::to_map(old);
        instance.insert("title".into(), json!(sanitize_text_field(ctx, &s(get(&new, "title")))));
        let text = if crate::util::current_user_can(ctx, "unfiltered_html") { get(&new, "text").clone() } else { json!(rf_formatting::kses::wp_kses_post(ctx, &s(get(&new, "text")))) };
        instance.insert("text".into(), text);
        instance.insert("filter".into(), json!(not_empty(&new, "filter")));
        if isset(old, "filter") && get(old, "filter") == &json!("content") {
            instance.insert("visual".into(), json!(true));
        }
        if get(&new, "filter") == &json!("content") {
            instance.insert("visual".into(), json!(true));
        }
        if isset(&new, "visual") {
            instance.insert("visual".into(), json!(not_empty(&new, "visual")));
        }
        if instance.get("visual").is_some_and(truthy) {
            instance.insert("filter".into(), json!(true));
        }
        Value::Object(instance)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let i = Value::Object(parse_args(instance, &json!({"title": "", "text": ""})));
        let mut out = String::from("\t\t");
        let id = |f: &str| w.get_field_id(f);
        let name = |f: &str| w.get_field_name(f);
        if !is_legacy_instance(ctx, &i) {
            out.push_str("\t\t\t");
            let rich = rf_models::posts::user_can_richedit(ctx);
            let default_editor = if rich { "tinymce" } else { "html" };
            if rich {
                rf_core::hooks::add_filter(ctx, "the_editor_content", "format_for_editor", 10, |ctx, v, a| {
                    let ed = a.first().map(s);
                    json!(rf_formatting::escape::format_for_editor(ctx, &s(&v), ed.as_deref()))
                });
            }
            let text = s(&apply_filters(ctx, "the_editor_content", get(&i, "text").clone(), &[json!(default_editor)]));
            if rich {
                rf_core::hooks::remove_filter(ctx, "the_editor_content", "format_for_editor", None);
            }
            static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)</textarea").unwrap());
            let escaped_text = RE.replace_all(&text, "&lt;/textarea").into_owned();
            out.push_str(&t(
                "\t\t\t<input id=\"@@\" name=\"@@\" class=\"title sync-input\" type=\"hidden\" value=\"@@\">\n\t\t\t<textarea id=\"@@\" name=\"@@\" class=\"text sync-input\" hidden>@@</textarea>\n\t\t\t<input id=\"@@\" name=\"@@\" class=\"filter sync-input\" type=\"hidden\" value=\"on\">\n\t\t\t<input id=\"@@\" name=\"@@\" class=\"visual sync-input\" type=\"hidden\" value=\"on\">\n\t\t",
                &[&id("title"), &name("title"), &esc_attr(ctx, &s(get(&i, "title"))), &id("text"), &name("text"), &escaped_text, &id("filter"), &name("filter"), &id("visual"), &name("visual")],
            ));
            ctx.echo(&out);
        } else {
            out.push_str(&t(
                "\t\t\t<input id=\"@@\" name=\"@@\" class=\"visual\" type=\"hidden\" value=\"\">\n\t\t\t<p>\n\t\t\t\t<label for=\"@@\">@@</label>\n\t\t\t\t<input class=\"widefat\" id=\"@@\" name=\"@@\" type=\"text\" value=\"@@\" />\n\t\t\t</p>\n\t\t\t",
                &[&id("visual"), &name("visual"), &id("title"), &__(ctx, "Title:"), &id("title"), &name("title"), &esc_attr(ctx, &s(get(&i, "title")))],
            ));
            ctx.echo(&out);
            let msg = if !isset(&i, "visual") {
                __(ctx, "This widget may contain code that may work better in the &#8220;Custom HTML&#8221; widget. How about trying that widget instead?")
            } else {
                __(ctx, "This widget may have contained code that may work better in the &#8220;Custom HTML&#8221; widget. If you have not yet, how about trying that widget instead?")
            };
            rf_formatting::notices::wp_admin_notice(ctx, &msg, &json!({"type": "info", "additional_classes": ["notice-alt", "inline"]}));
            ctx.echo(&t(
                "\t\t\t<p>\n\t\t\t\t<label for=\"@@\">@@</label>\n\t\t\t\t<textarea class=\"widefat\" rows=\"16\" cols=\"20\" id=\"@@\" name=\"@@\">@@</textarea>\n\t\t\t</p>\n\t\t\t<p>\n\t\t\t\t<input id=\"@@\" name=\"@@\" type=\"checkbox\"@@ />&nbsp;<label for=\"@@\">@@</label>\n\t\t\t</p>\n\t\t\t",
                &[
                    &id("text"),
                    &__(ctx, "Content:"),
                    &id("text"),
                    &name("text"),
                    &esc_textarea(ctx, &s(get(&i, "text"))),
                    &id("filter"),
                    &name("filter"),
                    &checked1(&json!(not_empty(&i, "filter"))),
                    &id("filter"),
                    &__(ctx, "Automatically add paragraphs"),
                ],
            ));
        }
        Value::Null
    }
}

/// `WP_Widget_Text::enqueue_admin_scripts()`.
pub fn enqueue_admin_scripts(ctx: &Ctx, id_base: &str) {
    crate::slots::wp_enqueue_editor(ctx);
    let _ = rf_media::js::wp_enqueue_media(ctx, None);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "text-widgets");
    let push = format!("wp.textWidgets.idBases.push( {} );", json_hex_tag_unescaped_slashes(&json!(id_base)));
    rf_assets::scripts::wp_add_inline_script(ctx, "text-widgets", &push, "after");
    rf_assets::scripts::wp_add_inline_script(ctx, "text-widgets", "wp.textWidgets.init();", "after");
}

/// `WP_Widget_Text::render_control_template_scripts()`.
pub fn render_control_template_scripts(ctx: &Ctx) {
    let uid = rf_models::users::get_current_user_id(ctx);
    let dismissed_raw = s(&rf_models::users::get_user_meta(ctx, uid, "dismissed_wp_pointers", true));
    let dismissed: Vec<&str> = dismissed_raw.split(',').collect();
    let mut out = t(
        "\t\t<script type=\"text/html\" id=\"tmpl-widget-text-control-fields\">\n\t\t\t<# var elementIdPrefix = 'el' + String( Math.random() ).replace( /\\D/g, '' ) + '_' #>\n\t\t\t<p>\n\t\t\t\t<label for=\"{{ elementIdPrefix }}title\">@@</label>\n\t\t\t\t<input id=\"{{ elementIdPrefix }}title\" type=\"text\" class=\"widefat title\">\n\t\t\t</p>\n\n\t\t\t",
        &[&esc_html(ctx, &__(ctx, "Title:"))],
    );
    const POINTER_END: &str = "\t\t\t\t\t\t<div class=\"wp-pointer-buttons\">\n\t\t\t\t\t\t\t<a class=\"close\" href=\"#\">@@</a>\n\t\t\t\t\t\t</div>\n\t\t\t\t\t</div>\n\t\t\t\t\t<div class=\"wp-pointer-arrow\">\n\t\t\t\t\t\t<div class=\"wp-pointer-arrow-inner\"></div>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\t\t\t";
    if !dismissed.contains(&"text_widget_custom_html") {
        out.push_str(&t(
            "\t\t\t\t<div hidden class=\"wp-pointer custom-html-widget-pointer wp-pointer-top\">\n\t\t\t\t\t<div class=\"wp-pointer-content\">\n\t\t\t\t\t\t<h3>@@</h3>\n\t\t\t\t\t\t",
            &[&__(ctx, "New Custom HTML Widget")],
        ));
        let p = if crate::slots::is_customize_preview(ctx) {
            __(ctx, "Did you know there is a &#8220;Custom HTML&#8221; widget now? You can find it by pressing the &#8220;<a class=\"add-widget\" href=\"#\">Add a Widget</a>&#8221; button and searching for &#8220;HTML&#8221;. Check it out to add some custom code to your site!")
        } else {
            __(ctx, "Did you know there is a &#8220;Custom HTML&#8221; widget now? You can find it by scanning the list of available widgets on this screen. Check it out to add some custom code to your site!")
        };
        out.push_str(&t("\t\t\t\t\t\t\t<p>@@</p>\n\t\t\t\t\t\t", &[&p]));
        out.push_str(&t(POINTER_END, &[&__(ctx, "Dismiss")]));
    }
    out.push_str("\n\t\t\t");
    if !dismissed.contains(&"text_widget_paste_html") {
        out.push_str(&t(
            "\t\t\t\t<div hidden class=\"wp-pointer paste-html-pointer wp-pointer-top\">\n\t\t\t\t\t<div class=\"wp-pointer-content\">\n\t\t\t\t\t\t<h3>@@</h3>\n\t\t\t\t\t\t<p>@@</p>\n",
            &[
                &__(ctx, "Did you just paste HTML?"),
                &__(ctx, "Hey there, looks like you just pasted HTML into the &#8220;Visual&#8221; tab of the Text widget. You may want to paste your code into the &#8220;Code&#8221; tab instead. Alternately, try out the new &#8220;Custom HTML&#8221; widget!"),
            ],
        ));
        out.push_str(&t(POINTER_END, &[&__(ctx, "Dismiss")]));
    }
    out.push_str(&t(
        "\n\t\t\t<p>\n\t\t\t\t<label for=\"{{ elementIdPrefix }}text\" class=\"screen-reader-text\">@@</label>\n\t\t\t\t<textarea id=\"{{ elementIdPrefix }}text\" class=\"widefat text wp-editor-area\" style=\"height: 200px\" rows=\"16\" cols=\"20\"></textarea>\n\t\t\t</p>\n\t\t</script>\n\t\t",
        &[&esc_html(ctx, &__(ctx, "Content:"))],
    ));
    ctx.echo(&out);
}
