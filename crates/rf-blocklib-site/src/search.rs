//! `core/search` (wp-includes/blocks/search.php).

use crate::util::*;
use rf_blocks::Block;
use rf_blocks::php_json::php_empty;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value, json};
use rf_supports::util::wp_to_kebab_case;

fn non_empty_eq(attributes: &Map<String, Value>, key: &str, value: &str) -> bool {
    !empty(attributes, key) && attributes.get(key).and_then(Value::as_str) == Some(value)
}

/// `classnames_for_block_core_search( $attributes )`.
pub fn classnames_for_block_core_search(attributes: &Map<String, Value>) -> String {
    let mut classnames: Vec<&str> = Vec::new();
    if !empty(attributes, "buttonPosition") {
        let p = s(attributes, "buttonPosition");
        let is_str = attributes["buttonPosition"].is_string();
        if is_str && p == "button-inside" {
            classnames.push("wp-block-search__button-inside");
        }
        if is_str && p == "button-outside" {
            classnames.push("wp-block-search__button-outside");
        }
        if is_str && p == "no-button" {
            classnames.push("wp-block-search__no-button");
        }
        if is_str && p == "button-only" {
            classnames.push("wp-block-search__button-only wp-block-search__searchfield-hidden");
        }
    }
    if isset(attributes, "buttonUseIcon") && !empty(attributes, "buttonPosition") && !non_empty_eq(attributes, "buttonPosition", "no-button") {
        if truthy(attributes, "buttonUseIcon") {
            classnames.push("wp-block-search__icon-button");
        } else {
            classnames.push("wp-block-search__text-button");
        }
    }
    classnames.join(" ")
}

#[derive(Default)]
struct Styles {
    wrapper: Vec<String>,
    button: Vec<String>,
    input: Vec<String>,
    label: Vec<String>,
}

/// `apply_block_core_search_border_style()`.
fn apply_border_style(ctx: &Ctx, attributes: &Map<String, Value>, property: &str, side: Option<&str>, st: &mut Styles) {
    let is_button_inside = isset(attributes, "buttonPosition") && attributes.get("buttonPosition").and_then(Value::as_str) == Some("button-inside");
    let path: Vec<&str> = match side {
        Some(side) => vec!["style", "border", side, property],
        None => vec!["style", "border", property],
    };
    let value = match get_path(attributes, &path) {
        Some(v) if !v.is_null() => v.clone(),
        _ => return,
    };
    if php_empty(&value) {
        return;
    }
    let mut value = to_php_string(&value);
    if property == "color" && side.is_some() && value.contains("var:preset|color|") {
        let named = &value[value.rfind('|').map_or(0, |i| i + 1)..];
        value = format!("var(--wp--preset--color--{named})");
    }
    let property_suffix = match side {
        Some(side) => format!("{side}-{property}"),
        None => property.to_string(),
    };
    let decl = format!("border-{property_suffix}: {};", esc_attr(ctx, &value));
    if is_button_inside {
        st.wrapper.push(decl);
    } else {
        st.button.push(decl.clone());
        st.input.push(decl);
    }
}

fn apply_border_styles(ctx: &Ctx, attributes: &Map<String, Value>, property: &str, st: &mut Styles) {
    for side in [None, Some("top"), Some("right"), Some("bottom"), Some("left")] {
        apply_border_style(ctx, attributes, property, side, st);
    }
}

fn camel_to_kebab(key: &str) -> String {
    let mut out = String::new();
    for (i, ch) in key.chars().enumerate() {
        if i > 0 && ch.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(ch);
    }
    out.to_lowercase()
}

fn preset_radius(value: &str) -> Option<String> {
    if value.contains("var:preset|border-radius|") {
        let slug = wp_to_kebab_case(&value[value.rfind('|').map_or(0, |i| i + 1)..]);
        Some(format!("var(--wp--preset--border-radius--{slug})"))
    } else {
        None
    }
}

/// The `( input, button, wrapper, label )` style attributes of `styles_for_block_core_search()`.
pub struct SearchStyles {
    pub input: String,
    pub button: String,
    pub wrapper: String,
    pub label: String,
}

/// `styles_for_block_core_search( $attributes )`.
pub fn styles_for_block_core_search(ctx: &Ctx, attributes: &Map<String, Value>) -> SearchStyles {
    let mut st = Styles::default();
    let is_button_inside = non_empty_eq(attributes, "buttonPosition", "button-inside");
    let show_label = isset(attributes, "showLabel") && attributes["showLabel"] != Value::Bool(false);

    if !empty(attributes, "width") && !empty(attributes, "widthUnit") {
        st.wrapper.push(format!(
            "width: {}{};",
            rf_core::php::intval(&esc_attr(ctx, &to_php_string(&attributes["width"]))),
            esc_attr(ctx, &s(attributes, "widthUnit"))
        ));
    }

    apply_border_styles(ctx, attributes, "width", &mut st);
    apply_border_styles(ctx, attributes, "color", &mut st);
    apply_border_styles(ctx, attributes, "style", &mut st);

    if !empty_path(attributes, &["style", "border", "radius"]) {
        let default_padding = "4px";
        let border_radius = get_path(attributes, &["style", "border", "radius"]).cloned().unwrap_or(Value::Null);
        match &border_radius {
            Value::Object(_) | Value::Array(_) => {
                let entries: Vec<(String, Value)> = match &border_radius {
                    Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                    Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
                    _ => Vec::new(),
                };
                for (key, value) in entries {
                    let value = match &value {
                        Value::String(sv) => preset_radius(sv).map(Value::String).unwrap_or(value.clone()),
                        _ => value.clone(),
                    };
                    if value.is_null() {
                        continue;
                    }
                    let name = camel_to_kebab(&key);
                    let vs = to_php_string(&value);
                    let border_style = format!("border-{}-radius: {};", esc_attr(ctx, &name), esc_attr(ctx, &vs));
                    st.input.push(border_style.clone());
                    st.button.push(border_style);
                    if is_button_inside && (rf_core::php::value_intval(&value) != 0 || vs.contains("var(--wp--preset--border-radius--")) {
                        st.wrapper.push(format!("border-{}-radius: calc({} + {default_padding});", esc_attr(ctx, &name), esc_attr(ctx, &vs)));
                    }
                }
            }
            _ => {
                let mut br = to_php_string(&border_radius);
                let numeric = match &border_radius {
                    Value::Number(_) => true,
                    Value::String(sv) => rf_core::php::is_numeric(sv),
                    _ => false,
                };
                if numeric {
                    br.push_str("px");
                }
                if let Some(p) = preset_radius(&br) {
                    br = p;
                }
                let border_style = format!("border-radius: {};", esc_attr(ctx, &br));
                st.input.push(border_style.clone());
                st.button.push(border_style);
                if is_button_inside && rf_core::php::intval(&br) != 0 {
                    st.wrapper.push(format!("border-radius: calc({} + {default_padding});", esc_attr(ctx, &br)));
                }
            }
        }
    }

    let use_input_for_colors = non_empty_eq(attributes, "buttonPosition", "no-button");
    for (path_key, fmt_prop) in [("text", "color"), ("background", "background-color"), ("gradient", "background")] {
        if !empty_path(attributes, &["style", "color", path_key]) {
            let decl = format!("{fmt_prop}: {};", s_path(attributes, &["style", "color", path_key]));
            if use_input_for_colors {
                st.input.push(decl);
            } else {
                st.button.push(decl);
            }
        }
    }

    let typography_styles = esc_attr(ctx, &get_typography_styles_for_block_core_search(ctx, attributes));
    if !typography_styles.is_empty() && typography_styles != "0" {
        st.label.push(typography_styles.clone());
        st.button.push(typography_styles.clone());
        st.input.push(typography_styles);
    }

    if !empty_path(attributes, &["style", "typography", "textDecoration"]) {
        let decl = format!("text-decoration: {};", esc_attr(ctx, &s_path(attributes, &["style", "typography", "textDecoration"])));
        st.button.push(decl.clone());
        if show_label {
            st.label.push(decl);
        }
    }

    let out = |v: &Vec<String>| {
        if v.is_empty() {
            String::new()
        } else {
            format!(" style=\"{}\"", esc_attr(ctx, &rf_blocks::hookpoints::safecss_filter_attr(ctx, &v.join(" "))))
        }
    };
    SearchStyles { input: out(&st.input), button: out(&st.button), wrapper: out(&st.wrapper), label: out(&st.label) }
}

/// `get_typography_classes_for_block_core_search( $attributes )`.
pub fn get_typography_classes_for_block_core_search(ctx: &Ctx, attributes: &Map<String, Value>) -> String {
    let mut c = Vec::new();
    if !empty(attributes, "fontSize") {
        c.push(format!("has-{}-font-size", esc_attr(ctx, &s(attributes, "fontSize"))));
    }
    if !empty(attributes, "fontFamily") {
        c.push(format!("has-{}-font-family", esc_attr(ctx, &s(attributes, "fontFamily"))));
    }
    c.join(" ")
}

/// `get_typography_styles_for_block_core_search( $attributes )`.
pub fn get_typography_styles_for_block_core_search(ctx: &Ctx, attributes: &Map<String, Value>) -> String {
    let mut out = String::new();
    let ty = |k: &str| get_path(attributes, &["style", "typography", k]).filter(|v| !php_empty(v));
    if let Some(size) = ty("fontSize") {
        let v = rf_themejson::typography::wp_get_typography_font_size_value(ctx, &json!({"size": size}), &json!([]));
        out.push_str(&format!("font-size: {};", to_php_string(&v)));
    }
    for (k, prop) in [
        ("fontFamily", "font-family"),
        ("letterSpacing", "letter-spacing"),
        ("fontWeight", "font-weight"),
        ("fontStyle", "font-style"),
        ("lineHeight", "line-height"),
        ("textTransform", "text-transform"),
    ] {
        if let Some(v) = ty(k) {
            out.push_str(&format!("{prop}: {};", to_php_string(v)));
        }
    }
    out
}

/// `get_border_color_classes_for_block_core_search( $attributes )`.
pub fn get_border_color_classes_for_block_core_search(ctx: &Ctx, attributes: &Map<String, Value>) -> String {
    let mut c = Vec::new();
    let has_custom = !empty_path(attributes, &["style", "border", "color"]);
    let has_named = !empty(attributes, "borderColor");
    if has_custom || has_named {
        c.push("has-border-color".to_string());
    }
    if has_named {
        c.push(format!("has-{}-border-color", esc_attr(ctx, &s(attributes, "borderColor"))));
    }
    c.join(" ")
}

/// `get_color_classes_for_block_core_search( $attributes )`.
pub fn get_color_classes_for_block_core_search(attributes: &Map<String, Value>) -> String {
    let mut c = Vec::new();
    if !empty(attributes, "textColor") {
        c.push(format!("has-text-color has-{}-color", s(attributes, "textColor")));
    } else if !empty_path(attributes, &["style", "color", "text"]) {
        c.push("has-text-color".to_string());
    }
    let has_named_background_color = !empty(attributes, "backgroundColor");
    let has_named_gradient = !empty(attributes, "gradient");
    if has_named_background_color
        || !empty_path(attributes, &["style", "color", "background"])
        || has_named_gradient
        || !empty_path(attributes, &["style", "color", "gradient"])
    {
        c.push("has-background".to_string());
    }
    if has_named_background_color {
        c.push(format!("has-{}-background-color", s(attributes, "backgroundColor")));
    }
    if has_named_gradient {
        c.push(format!("has-{}-gradient-background", s(attributes, "gradient")));
    }
    c.join(" ")
}

fn non_empty_str(s: &str) -> bool {
    !s.is_empty() && s != "0"
}

/// `render_block_core_search( $attributes )`.
pub fn render_block_core_search(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let defaults = json!({"label": t(ctx, "Search"), "buttonText": t(ctx, "Search")});
    let attributes = as_map(&rf_core::util::wp_parse_args(attributes, &defaults));

    let input_id = rf_core::util::wp_unique_id(ctx, "wp-block-search__input-");
    let classnames = classnames_for_block_core_search(&attributes);
    let show_label = !empty(&attributes, "showLabel");
    let use_icon_button = !empty(&attributes, "buttonUseIcon");
    let show_button = !non_empty_eq(&attributes, "buttonPosition", "no-button");
    let button_position: Option<String> = if show_button { attributes.get("buttonPosition").map(to_php_string) } else { None };
    let query_params: Vec<(String, String)> = if !empty(&attributes, "query") {
        match &attributes["query"] {
            Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect(),
            Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), to_php_string(v))).collect(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let inline_styles = styles_for_block_core_search(ctx, &attributes);
    let color_classes = get_color_classes_for_block_core_search(&attributes);
    let typography_classes = get_typography_classes_for_block_core_search(ctx, &attributes);
    let is_button_inside = non_empty_eq(&attributes, "buttonPosition", "button-inside");
    let border_color_classes = get_border_color_classes_for_block_core_search(ctx, &attributes);
    let open_by_default = false;

    let label_inner_html = if empty(&attributes, "label") { t(ctx, "Search") } else { kses_post(ctx, &s(&attributes, "label")) };
    let mut label = rf_html::TagProcessor::new(format!("<label {}>{}</label>", inline_styles.label, label_inner_html));
    if label.next_tag(()) {
        label.set_attribute_ctx(ctx, "for", input_id.as_str());
        label.add_class("wp-block-search__label");
        if show_label && !empty(&attributes, "label") {
            if non_empty_str(&typography_classes) {
                label.add_class(&typography_classes);
            }
        } else {
            label.add_class("screen-reader-text");
        }
    }

    let mut input = rf_html::TagProcessor::new(format!("<input type=\"search\" name=\"s\" required {}/>", inline_styles.input));
    let mut input_classes = vec!["wp-block-search__input".to_string()];
    if !is_button_inside && non_empty_str(&border_color_classes) {
        input_classes.push(border_color_classes.clone());
    }
    if non_empty_str(&typography_classes) {
        input_classes.push(typography_classes.clone());
    }
    if !show_button && non_empty_str(&color_classes) {
        input_classes.push(color_classes.clone());
    }
    let mut is_expandable_searchfield = false;
    if input.next_tag(()) {
        input.add_class(&input_classes.join(" "));
        input.set_attribute_ctx(ctx, "id", input_id.as_str());
        input.set_attribute_ctx(ctx, "value", rf_query::general_template::get_search_query(ctx, false));
        input.set_attribute_ctx(ctx, "placeholder", s(&attributes, "placeholder"));
        is_expandable_searchfield = button_position.as_deref() == Some("button-only");
        if is_expandable_searchfield {
            rf_blocks::assets::enqueue_block_script_module(ctx, "@wordpress/block-library/search/view");
            input.set_attribute_ctx(ctx, "data-wp-bind--aria-hidden", "!context.isSearchInputVisible");
            input.set_attribute_ctx(ctx, "data-wp-bind--tabindex", "state.tabindex");
            input.set_attribute_ctx(ctx, "aria-hidden", "true");
            input.set_attribute_ctx(ctx, "tabindex", "-1");
        }
    }

    let mut query_params_markup = String::new();
    for (param, value) in &query_params {
        query_params_markup.push_str(&format!("<input type=\"hidden\" name=\"{}\" value=\"{}\" />", esc_attr(ctx, param), esc_attr(ctx, value)));
    }

    let mut button_html = String::new();
    if show_button {
        let mut button_classes = vec!["wp-block-search__button".to_string()];
        let mut button_internal_markup = String::new();
        if non_empty_str(&color_classes) {
            button_classes.push(color_classes.clone());
        }
        if non_empty_str(&typography_classes) {
            button_classes.push(typography_classes.clone());
        }
        if !is_button_inside && non_empty_str(&border_color_classes) {
            button_classes.push(border_color_classes.clone());
        }
        if !use_icon_button {
            if !empty(&attributes, "buttonText") {
                button_internal_markup = kses_post(ctx, &s(&attributes, "buttonText"));
            }
        } else {
            button_classes.push("has-icon".into());
            button_internal_markup = "<svg class=\"search-icon\" viewBox=\"0 0 24 24\" width=\"24\" height=\"24\">\n\t\t\t\t\t<path d=\"M13 5c-3.3 0-6 2.7-6 6 0 1.4.5 2.7 1.3 3.7l-3.8 3.8 1.1 1.1 3.8-3.8c1 .8 2.3 1.3 3.7 1.3 3.3 0 6-2.7 6-6S16.3 5 13 5zm0 10.5c-2.5 0-4.5-2-4.5-4.5s2-4.5 4.5-4.5 4.5 2 4.5 4.5-2 4.5-4.5 4.5z\"></path>\n\t\t\t\t</svg>".into();
        }
        button_classes.push(rf_theme::wp_theme_get_element_class_name("button"));
        let mut button = rf_html::TagProcessor::new(format!("<button type=\"submit\" {}>{}</button>", inline_styles.button, button_internal_markup));
        if button.next_tag(()) {
            button.add_class(&button_classes.join(" "));
            if attributes.get("buttonPosition").and_then(Value::as_str) == Some("button-only") {
                button.set_attribute_ctx(ctx, "data-wp-bind--aria-label", "state.ariaLabel");
                button.set_attribute_ctx(ctx, "data-wp-bind--aria-controls", "state.ariaControls");
                button.set_attribute_ctx(ctx, "data-wp-bind--aria-expanded", "context.isSearchInputVisible");
                button.set_attribute_ctx(ctx, "data-wp-bind--type", "state.type");
                button.set_attribute_ctx(ctx, "data-wp-on--click", "actions.openSearchInput");
                button.set_attribute_ctx(ctx, "aria-label", t(ctx, "Expand search field"));
                button.set_attribute_ctx(ctx, "aria-controls", format!("wp-block-search__input-{input_id}"));
                button.set_attribute_ctx(ctx, "aria-expanded", "false");
                button.set_attribute_ctx(ctx, "type", "button");
            } else {
                button.set_attribute_ctx(ctx, "aria-label", strip_all_tags(&s(&attributes, "buttonText")));
            }
        }
        button_html = button.get_updated_html();
    }

    let mut field_markup_classes = vec!["wp-block-search__inside-wrapper".to_string()];
    if is_button_inside && non_empty_str(&border_color_classes) {
        field_markup_classes.push(border_color_classes.clone());
    }
    let field_markup = format!(
        "<div class=\"{}\" {}>{}{}{}</div>",
        esc_attr(ctx, &field_markup_classes.join(" ")),
        inline_styles.wrapper,
        input.get_updated_html(),
        query_params_markup,
        button_html
    );
    let wrapper_attributes = wrapper(ctx, &[("class", &classnames)]);
    let mut form_directives = String::new();
    if is_expandable_searchfield {
        let form_context = rf_html::interactivity::wp_interactivity_data_wp_context(
            &json!({
                "isSearchInputVisible": open_by_default,
                "inputId": input_id,
                "ariaLabelExpanded": t(ctx, "Submit Search"),
                "ariaLabelCollapsed": t(ctx, "Expand search field"),
            }),
            "",
        );
        form_directives = format!(
            "\n\t\t data-wp-interactive=\"core/search\"\n\t\t {form_context}\n\t\t data-wp-class--wp-block-search__searchfield-hidden=\"!context.isSearchInputVisible\"\n\t\t data-wp-on--keydown=\"actions.handleSearchKeydown\"\n\t\t data-wp-on--focusout=\"actions.handleSearchFocusout\"\n\t\t"
        );
    }

    // `$attributes['tagName'] ?? ''` compared strictly with 'search' / ''.
    let tag_name = attributes.get("tagName").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!(""));
    let use_search_element =
        tag_name.as_str() == Some("search") || (tag_name.as_str() == Some("") && rf_theme::current_theme_supports(ctx, "html5", &[json!("search-element")]));
    let home = esc_url(ctx, &rf_core::links::home_url(ctx, "/"));
    let inner = format!("{}{}", label.get_updated_html(), field_markup);
    if use_search_element {
        format!("<search {wrapper_attributes} {form_directives}><form method=\"get\" action=\"{home}\">{inner}</form></search>")
    } else {
        format!("<form role=\"search\" method=\"get\" action=\"{home}\" {wrapper_attributes} {form_directives}>{inner}</form>")
    }
}
