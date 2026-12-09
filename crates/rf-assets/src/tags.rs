//! `<script>` / `<style>` tag rendering with the exact semantics of WordPress 7.1.5, which
//! builds these tags with `WP_HTML_Tag_Processor` (attribute escaping, alphabetical
//! attribute order, script/style content escaping).

use crate::esc;
use crate::output::echo;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Map, Value, json};

/// Attribute map as passed to `wp_get_script_tag()` (insertion ordered; values are
/// strings, `true` (boolean attribute), `false` (omit) or `null` (= `true`)).
pub type Attrs = Map<String, Value>;

/// Build an attribute map from pairs.
pub fn attrs(pairs: &[(&str, Value)]) -> Attrs {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

/// `wp_kses_uri_attributes()` — attributes whose values `set_attribute()` escapes with `esc_url()`.
const URI_ATTRIBUTES: &[&str] = &[
    "action",
    "archive",
    "background",
    "cite",
    "classid",
    "codebase",
    "data",
    "formaction",
    "href",
    "icon",
    "longdesc",
    "manifest",
    "poster",
    "profile",
    "src",
    "usemap",
    "xmlns",
];

fn valid_attribute_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|c| "\"'>&</ =".contains(c) || (c as u32) < 0x20 || is_noncharacter(c))
}

fn is_noncharacter(c: char) -> bool {
    let u = c as u32;
    (0xFDD0..=0xFDEF).contains(&u) || (u & 0xFFFE) == 0xFFFE
}

/// `strtr()` escaping used by the HTML API for attribute values and text.
fn html_api_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Minimal model of the tag processor's pending attribute updates on a fresh tag.
struct NewTag {
    /// lower-case name → rendered attribute text (`name` or `name="value"`), `None` = removed.
    updates: Vec<(String, Option<String>, Value)>,
}

impl NewTag {
    fn new() -> Self {
        NewTag {
            updates: Vec::new(),
        }
    }

    /// `get_attribute()` — `None` (PHP null) unless an update is enqueued.
    fn get_attribute(&self, name: &str) -> Option<&Value> {
        let lname = name.to_ascii_lowercase();
        self.updates
            .iter()
            .find(|(n, t, _)| *n == lname && t.is_some())
            .map(|(_, _, v)| v)
    }

    /// `set_attribute( $name, $value )`.
    fn set_attribute(&mut self, ctx: Option<&Ctx>, name: &str, value: &Value) -> bool {
        if !valid_attribute_name(name) {
            return false;
        }
        let lname = name.to_ascii_lowercase();
        let (text, stored) = match value {
            Value::Bool(false) => {
                // remove_attribute(): nothing exists on a fresh tag; drop pending updates.
                self.updates.retain(|(n, _, _)| *n != lname);
                return false;
            }
            Value::Bool(true) => (name.to_string(), Value::Bool(true)),
            Value::Array(_) | Value::Object(_) => return false,
            other => {
                let v = rf_core::php::to_php_string(other);
                let escaped = if URI_ATTRIBUTES.contains(&lname.as_str()) {
                    match ctx {
                        Some(c) => esc::esc_url(c, &v),
                        None => esc::esc_url_pure(&v),
                    }
                } else {
                    html_api_escape(&v)
                };
                if escaped.is_empty() && !v.is_empty() {
                    return false;
                }
                (format!("{name}=\"{escaped}\""), Value::String(v))
            }
        };
        if let Some(slot) = self.updates.iter_mut().find(|(n, _, _)| *n == lname) {
            slot.1 = Some(text);
            slot.2 = stored;
        } else {
            self.updates.push((lname, Some(text), stored));
        }
        true
    }

    /// Apply attributes the way `wp_get_script_tag()` iterates them.
    fn apply(&mut self, ctx: Option<&Ctx>, attributes: &Attrs) {
        for (name, value) in attributes {
            if self.get_attribute(name).is_some() {
                continue;
            }
            let v = if value.is_null() {
                Value::Bool(true)
            } else {
                value.clone()
            };
            self.set_attribute(ctx, name, &v);
        }
    }

    /// Rendered opening tag: new attributes are inserted at the same offset and sorted by
    /// their text (`sort_start_ascending()` → `strcmp`).
    fn open_tag(&self, tag: &str) -> String {
        let mut texts: Vec<String> = self
            .updates
            .iter()
            .filter_map(|(_, t, _)| t.as_ref().map(|t| format!(" {t}")))
            .collect();
        texts.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        format!("<{tag}{}>", texts.concat())
    }

    /// `get_script_content_type()`.
    fn script_content_type(&self) -> Option<&'static str> {
        let typ = self.get_attribute("type");
        let lang = self.get_attribute("language");
        match typ {
            Some(Value::Bool(true)) => return Some("javascript"),
            Some(Value::String(s)) if s.is_empty() => return Some("javascript"),
            None => match lang {
                None | Some(Value::Bool(true)) => return Some("javascript"),
                Some(Value::String(s)) if s.is_empty() => return Some("javascript"),
                _ => {}
            },
            _ => {}
        }
        let type_string = match typ {
            Some(Value::String(s)) => decode_basic_entities(s)
                .trim_matches([' ', '\t', '\x0C', '\r', '\n'])
                .to_string(),
            _ => format!(
                "text/{}",
                lang.map(rf_core::php::to_php_string).unwrap_or_default()
            ),
        }
        .to_ascii_lowercase();
        match type_string.as_str() {
            "application/ecmascript"
            | "application/javascript"
            | "application/x-ecmascript"
            | "application/x-javascript"
            | "text/ecmascript"
            | "text/javascript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
            | "text/jscript"
            | "text/livescript"
            | "text/x-ecmascript"
            | "text/x-javascript"
            | "module" => Some("javascript"),
            "importmap" | "speculationrules" | "application/json" | "text/json" => Some("json"),
            _ => None,
        }
    }
}

fn decode_basic_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// `WP_HTML_Tag_Processor::escape_javascript_script_contents()`: neutralize `<script` and
/// `</script` by replacing the first letter of the tag name with a Unicode escape.
pub fn escape_javascript_script_contents(source: &str) -> String {
    let b = source.as_bytes();
    let end = b.len();
    let mut at = 0;
    let mut was_at = 0;
    let mut escaped = String::new();
    while at < end {
        let Some(off) = source[at..].find('<') else {
            break;
        };
        let tag_at = at + off;
        let mut name_at = tag_at + 1;
        let has_slash = name_at < end && b[name_at] == b'/';
        if has_slash {
            name_at += 1;
        }
        if name_at + 6 > end || !b[name_at..name_at + 6].eq_ignore_ascii_case(b"script") {
            at = tag_at + 1;
            continue;
        }
        if name_at + 6 >= end
            || !matches!(
                b[name_at + 6],
                b' ' | b'\t' | 0x0C | b'\r' | b'\n' | b'/' | b'>'
            )
        {
            at = name_at + 6;
            continue;
        }
        escaped.push_str(&source[was_at..name_at]);
        escaped.push_str(if b[name_at] == b's' {
            "\\u0073"
        } else {
            "\\u0053"
        });
        was_at = name_at + 1;
        at = name_at + 7;
    }
    if escaped.is_empty() {
        return source.to_string();
    }
    if was_at < end {
        escaped.push_str(&source[was_at..]);
    }
    escaped
}

/// `wp_get_script_tag( $attributes )` (applies `wp_script_attributes`).
pub fn wp_get_script_tag(ctx: &Ctx, attributes: Attrs) -> String {
    let attributes = if has_filter(ctx, "wp_script_attributes") {
        match apply_filters(ctx, "wp_script_attributes", Value::Object(attributes), &[]) {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    } else {
        attributes
    };
    let mut t = NewTag::new();
    t.apply(Some(ctx), &attributes);
    format!("{}</script>\n", t.open_tag("script"))
}

/// `wp_print_script_tag( $attributes )`.
pub fn wp_print_script_tag(ctx: &Ctx, attributes: Attrs) {
    echo(ctx, &wp_get_script_tag(ctx, attributes));
}

/// `wp_get_inline_script_tag( $data, $attributes )` (applies `wp_inline_script_attributes`).
/// Returns `""` when the content cannot be safely embedded.
pub fn wp_get_inline_script_tag(ctx: &Ctx, data: &str, attributes: Attrs) -> String {
    let data = format!("\n{}\n", data.trim_matches(['\n', '\r', ' ']));
    let attributes = if has_filter(ctx, "wp_inline_script_attributes") {
        match apply_filters(
            ctx,
            "wp_inline_script_attributes",
            Value::Object(attributes),
            &[json!(data)],
        ) {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    } else {
        attributes
    };
    let mut t = NewTag::new();
    t.apply(Some(ctx), &attributes);
    let content = match t.script_content_type() {
        Some(_) => escape_javascript_script_contents(&data),
        None => {
            let l = data.to_ascii_lowercase();
            if l.contains("<script") || l.contains("</script") {
                return String::new();
            }
            data
        }
    };
    format!("{}{content}</script>\n", t.open_tag("script"))
}

/// `wp_print_inline_script_tag( $data, $attributes )`.
pub fn wp_print_inline_script_tag(ctx: &Ctx, data: &str, attributes: Attrs) {
    echo(ctx, &wp_get_inline_script_tag(ctx, data, attributes));
}

/// `set_modifiable_text()` escaping for STYLE: `</style` → `\3c\2fstyle` (case preserved).
pub fn escape_style_contents(css: &str) -> String {
    let b = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut i = 0;
    let mut last = 0;
    while i + 7 <= b.len() {
        if b[i] == b'<' && b[i + 1] == b'/' && b[i + 2..i + 7].eq_ignore_ascii_case(b"style") {
            out.push_str(&css[last..i]);
            out.push_str("\\3c\\2f");
            out.push_str(&css[i + 2..i + 7]);
            i += 7;
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&css[last..]);
    out
}

/// A `<style>` element built like `new WP_HTML_Tag_Processor('<style></style>')` with an
/// optional `id` and modifiable text (no trailing newline).
pub fn style_tag(id: Option<&str>, text: &str) -> String {
    let mut t = NewTag::new();
    if let Some(id) = id {
        t.set_attribute(None, "id", &json!(id));
    }
    format!(
        "{}{}</style>",
        t.open_tag("style"),
        escape_style_contents(text)
    )
}

/// `wp_sanitize_script_attributes( $attributes )` (deprecated in 7.0, kept for plugins).
pub fn wp_sanitize_script_attributes(attributes: &Attrs) -> String {
    let mut s = String::new();
    for (name, value) in attributes {
        match value {
            Value::Bool(true) => {
                s.push(' ');
                s.push_str(&esc::esc_attr(name));
            }
            Value::Bool(false) => {}
            v => s.push_str(&format!(
                " {}=\"{}\"",
                esc::esc_attr(name),
                esc::esc_attr(&rf_core::php::to_php_string(v))
            )),
        }
    }
    s
}

/// `wp_remove_surrounding_empty_script_tags( $contents )`.
pub fn wp_remove_surrounding_empty_script_tags(contents: &str) -> String {
    let c = contents.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
    let (op, cl) = ("<SCRIPT>", "</SCRIPT>");
    if c.len() > op.len() + cl.len()
        && c.is_char_boundary(op.len())
        && c.is_char_boundary(c.len() - cl.len())
        && c[..op.len()].eq_ignore_ascii_case(op)
        && c[c.len() - cl.len()..].eq_ignore_ascii_case(cl)
    {
        return c[op.len()..c.len() - cl.len()].to_string();
    }
    let msg = "Expected string to start with script tag (without attributes) and end with script tag, with optional whitespace.";
    format!(
        "console.error({})",
        rf_core::util::wp_json_encode(&json!(format!(
            "Function wp_remove_surrounding_empty_script_tags() used incorrectly in PHP. {msg}"
        )))
    )
}

/// `wp_js_dataset_name( $html_attribute_name )`: `data-wp-bind--class` → `wpBind-Class`.
pub fn wp_js_dataset_name(name: &str) -> Option<String> {
    let b = name.as_bytes();
    if b.len() < 5 || !b[..5].eq_ignore_ascii_case(b"data-") {
        return None;
    }
    let end = b.len();
    if b[5..].iter().any(|c| b"=/> \t\x0C\r\n".contains(c)) {
        return None;
    }
    let mut custom = String::new();
    let mut at = 5;
    let mut was_at = at;
    while at < end {
        let Some(off) = name[at..].find('-') else {
            break;
        };
        let dash = at + off;
        if dash == end - 1 {
            break;
        }
        let c = b[dash + 1];
        if c.is_ascii_alphabetic() {
            custom.push_str(&name[was_at..dash].to_lowercase());
            custom.push(c.to_ascii_uppercase() as char);
            at = dash + 2;
            was_at = at;
            continue;
        }
        at = dash + 1;
    }
    Some(if custom.is_empty() {
        name[5..].to_lowercase()
    } else {
        format!("{custom}{}", name[was_at..].to_lowercase())
    })
}

/// `wp_html_custom_data_attribute_name( $js_dataset_name )`: `wpBind-Class` → `data-wp-bind--class`.
pub fn wp_html_custom_data_attribute_name(js: &str) -> Option<String> {
    if js.is_empty() {
        return Some("data-".into());
    }
    if js.bytes().any(|c| b"=/> \t\x0C\r\n".contains(&c)) {
        return None;
    }
    let mut out = String::from("data-");
    let mut was_at = 0;
    for (i, c) in js.char_indices() {
        if c.is_ascii_uppercase() {
            out.push_str(&js[was_at..i].to_lowercase());
            out.push('-');
            out.push(c.to_ascii_lowercase());
            was_at = i + 1;
        }
    }
    if was_at < js.len() {
        out.push_str(&js[was_at..].to_lowercase());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_escaping() {
        assert_eq!(
            escape_javascript_script_contents("var a=\"</SCRIPT >\";"),
            "var a=\"</\\u0053CRIPT >\";"
        );
        assert_eq!(
            escape_javascript_script_contents("a <!--<script>"),
            "a <!--<\\u0073cript>"
        );
        assert_eq!(escape_javascript_script_contents("<scripts>"), "<scripts>");
        assert_eq!(escape_javascript_script_contents("x</script"), "x</script");
    }

    #[test]
    fn style_escaping() {
        assert_eq!(
            style_tag(Some("a-inline-css"), "\nb{}</STYLE>\n"),
            "<style id=\"a-inline-css\">\nb{}\\3c\\2fSTYLE>\n</style>"
        );
    }

    #[test]
    fn dataset() {
        assert_eq!(
            wp_js_dataset_name("data-wp-bind--class").as_deref(),
            Some("wpBind-Class")
        );
        assert_eq!(wp_js_dataset_name("data-foo").as_deref(), Some("foo"));
        assert_eq!(wp_js_dataset_name("foo"), None);
        assert_eq!(
            wp_html_custom_data_attribute_name("wpBind-Class").as_deref(),
            Some("data-wp-bind--class")
        );
        assert_eq!(
            wp_html_custom_data_attribute_name("").as_deref(),
            Some("data-")
        );
    }

    #[test]
    fn surrounding() {
        assert_eq!(
            wp_remove_surrounding_empty_script_tags(" <script>a()</script> "),
            "a()"
        );
    }
}
