//! A port of `wp-includes/kses.php`: HTML filtering (`wp_kses()` and friends),
//! attribute parsing (`wp_kses_hair()`, `wp_kses_attr_parse()`), protocol filtering
//! (`wp_kses_bad_protocol()`), entity normalization and `safecss_filter_attr()`.
//!
//! Allowed-HTML tables are `Value`s shaped exactly like WordPress' PHP arrays
//! (`{"a": {"href": true, ...}, "b": []}`) so that `wp_kses_allowed_html` filters can
//! manipulate them the same way.

use crate::entities;
use crate::escape::{esc_attr, esc_html, wp_allowed_protocols};
use crate::lazy_re;
use crate::phpfn;
use crate::preg;
use crate::util::{self, current_user_can, value_to_string_list};
use once_cell::sync::Lazy;
use rf_core::hooks::{apply_filters, apply_filters_bool, current_filter, has_filter};
use rf_core::{Ctx, Value, json};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

static KSES_DATA: Lazy<Value> =
    Lazy::new(|| serde_json::from_str(include_str!("data/kses.json")).expect("kses.json"));

/// `$allowedposttags` (after `_wp_add_global_attributes()`).
pub fn allowedposttags() -> &'static Value {
    &KSES_DATA["post"]
}
/// `$allowedtags`.
pub fn allowedtags() -> &'static Value {
    &KSES_DATA["data"]
}
static ENTITY_NAMES: Lazy<HashSet<String>> = Lazy::new(|| {
    KSES_DATA["entities"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
});
static XML_ENTITY_NAMES: Lazy<HashSet<String>> = Lazy::new(|| {
    KSES_DATA["xml"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
});

/// `$allowedentitynames`.
pub fn allowedentitynames() -> Vec<String> {
    KSES_DATA["entities"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The second argument of `wp_kses()`: a context name or an explicit allowed-HTML table.
#[derive(Debug, Clone, Copy)]
pub enum AllowedHtml<'a> {
    /// `'post'`, `'data'`, `'strip'`, `'entities'`, `'user_description'`,
    /// `'pre_user_description'`, `'pre_term_description'`, or any filter name.
    Context(&'a str),
    /// An explicit `array( 'tag' => array( 'attr' => true ) )` table.
    Html(&'a Value),
}

impl AllowedHtml<'_> {
    fn to_value(self) -> Value {
        match self {
            AllowedHtml::Context(c) => Value::String(c.to_string()),
            AllowedHtml::Html(v) => v.clone(),
        }
    }
}

/// `wp_kses_allowed_html( $context )` (filter `wp_kses_allowed_html`).
pub fn wp_kses_allowed_html(ctx: &Ctx, context: &str) -> Value {
    resolve_context(ctx, context).into_owned()
}

/// The table for `context` without any `wp_kses_allowed_html` filter (cached per context).
fn unfiltered_allowed_html(context: &str) -> &'static Value {
    static USER_DESCRIPTION: Lazy<Value> = Lazy::new(|| {
        let mut tags = allowedtags().clone();
        if let Some(Value::Object(a)) = tags.get_mut("a") {
            a.insert("rel".into(), Value::Bool(true));
            a.insert("target".into(), Value::Bool(true));
        }
        tags
    });
    static EMPTY: Lazy<Value> = Lazy::new(|| Value::Array(vec![]));
    static ENTITIES: Lazy<Value> = Lazy::new(|| json!(allowedentitynames()));
    match context {
        // $allowedposttags has neither `form` nor `input`/`select`, so the `form`
        // re-addition below never applies to the unfiltered table.
        "post" => allowedposttags(),
        "user_description" | "pre_term_description" | "pre_user_description" => &USER_DESCRIPTION,
        "strip" => &EMPTY,
        "entities" => &ENTITIES,
        _ => allowedtags(),
    }
}

/// A resolved allowed-HTML table: the static table, a request-memoised filtered table, or
/// an owned one.
pub(crate) enum Resolved<'a> {
    Borrowed(&'a Value),
    Shared(std::rc::Rc<Value>),
}

impl std::ops::Deref for Resolved<'_> {
    type Target = Value;
    fn deref(&self) -> &Value {
        match self {
            Resolved::Borrowed(v) => v,
            Resolved::Shared(v) => v,
        }
    }
}

impl Resolved<'_> {
    fn into_owned(self) -> Value {
        match self {
            Resolved::Borrowed(v) => v.clone(),
            Resolved::Shared(v) => std::rc::Rc::try_unwrap(v).unwrap_or_else(|rc| (*rc).clone()),
        }
    }
}

/// Per-request memo of the filtered `wp_kses_allowed_html` tables, by context. Used only
/// while the filter has its boot-time callbacks alone (no request-local callback and no
/// `all` hook), i.e. when every call in the request runs the same pure filter chain on the
/// same input; otherwise every call runs the filters, exactly like WordPress. (Only
/// `did_filter( 'wp_kses_allowed_html' )` can tell the difference: it counts the first call
/// per context.)
#[derive(Default)]
struct KsesAllowedMemo {
    tables: Vec<(String, std::rc::Rc<Value>)>,
}

/// `wp_kses_allowed_html( $context )` without copying the static tables when no
/// `wp_kses_allowed_html` filter is registered.
fn resolve_context<'a>(ctx: &Ctx, context: &str) -> Resolved<'a> {
    if !has_filter(ctx, "wp_kses_allowed_html") {
        return Resolved::Borrowed(unfiltered_allowed_html(context));
    }
    let memoizable = rf_core::hooks::hook_version(ctx, "wp_kses_allowed_html") == 0 && !has_filter(ctx, "all");
    if memoizable {
        let memo = ctx.st::<KsesAllowedMemo>();
        if let Some((_, t)) = memo.borrow().tables.iter().find(|(c, _)| c == context) {
            return Resolved::Shared(t.clone());
        }
    }
    let table = filtered_allowed_html(ctx, context);
    let rc = std::rc::Rc::new(table);
    if memoizable {
        ctx.st::<KsesAllowedMemo>().borrow_mut().tables.push((context.to_string(), rc.clone()));
    }
    Resolved::Shared(rc)
}

/// The filtered table, computed like WordPress (one or two `wp_kses_allowed_html` runs).
fn filtered_allowed_html(ctx: &Ctx, context: &str) -> Value {
    let filt = |tags: Value, c: &str| -> Value {
        apply_filters(ctx, "wp_kses_allowed_html", tags, &[json!(c)])
    };
    match context {
        "post" => {
            let tags = filt(allowedposttags().clone(), "post");
            let has = |t: &Value, k: &str| t.get(k).is_some_and(|v| !v.is_null());
            if !has(&tags, "form") && (has(&tags, "input") || has(&tags, "select")) {
                let mut t = allowedposttags().clone();
                if let Value::Object(m) = &mut t {
                    m.insert(
                        "form".into(),
                        json!({"action": true, "accept": true, "accept-charset": true, "enctype": true, "method": true, "name": true, "target": true}),
                    );
                }
                return filt(t, "post");
            }
            tags
        }
        _ => filt(unfiltered_allowed_html(context).clone(), context),
    }
}

/// Resolves the second argument of `wp_kses()` to a table (`wp_kses_allowed_html()` for
/// context names; explicit tables are used as given, like WordPress does).
fn resolve_allowed<'a>(ctx: &Ctx, allowed_html: AllowedHtml<'a>) -> Resolved<'a> {
    match allowed_html {
        AllowedHtml::Context(c) => resolve_context(ctx, c),
        AllowedHtml::Html(v) => Resolved::Borrowed(v),
    }
}

/// `wp_kses_allowed_html( $array )`: explicit tables go through the filter with the
/// `'explicit'` context.
pub fn wp_kses_allowed_html_explicit(ctx: &Ctx, html: &Value) -> Value {
    if has_filter(ctx, "wp_kses_allowed_html") {
        apply_filters(
            ctx,
            "wp_kses_allowed_html",
            html.clone(),
            &[json!("explicit")],
        )
    } else {
        html.clone()
    }
}

/// `_wp_kses_allow_note_mention_span( $allowed, $context )` (filter on
/// `wp_kses_allowed_html`): lets `<span class>` through for `pre_comment_content`.
pub fn _wp_kses_allow_note_mention_span(allowed: Value, context: &str) -> Value {
    let mut allowed = match allowed {
        Value::Object(_) | Value::Array(_) => allowed,
        _ => Value::Object(Default::default()),
    };
    if context != "pre_comment_content" {
        return allowed;
    }
    if let Value::Array(list) = allowed {
        // A PHP list: integer keys.
        allowed = Value::Object(
            list.into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
        );
    }
    if let Value::Object(m) = &mut allowed {
        let span = m.entry("span".to_string()).or_insert_with(|| json!({}));
        if !span.is_object() {
            *span = json!({});
        }
        if let Value::Object(s) = span {
            s.insert("class".into(), Value::Bool(true));
        }
    }
    allowed
}

/// `_wp_kses_sanitize_note_mention_classes( $content )` (a `pre_comment_content`
/// filter): reduces the `class` of every `<span>` to the `wp-note-mention` and
/// `user-N` tokens, when `wp_filter_kses` is active on `pre_comment_content`.
pub fn _wp_kses_sanitize_note_mention_classes(ctx: &Ctx, content: &str) -> String {
    if ctx
        .hooks
        .borrow()
        .has_filter("pre_comment_content", Some("wp_filter_kses"))
        .is_none()
    {
        return content.to_string();
    }
    let keep = |t: &str| {
        t == "wp-note-mention"
            || t.strip_prefix("user-").is_some_and(|n| {
                !n.is_empty() && n.as_bytes()[0] != b'0' && n.bytes().all(|c| c.is_ascii_digit())
            })
    };
    let mut out = String::with_capacity(content.len());
    let mut last = 0;
    for tag in crate::tagscan::scan_tags(content) {
        if tag.closing || !tag.name.eq_ignore_ascii_case("span") {
            continue;
        }
        let Some(idx) = tag.attributes.iter().position(|(n, _)| n == "class") else {
            continue;
        };
        let Some(existing) = tag.attributes[idx].1.clone() else {
            continue;
        };
        // WP_HTML_Tag_Processor::class_name_updates_to_attributes_updates()
        let eb = existing.as_bytes();
        let ws: &[u8] = b" \t\x0c\r\n";
        let mut class = String::new();
        let mut seen: Vec<&str> = Vec::new();
        let mut modified = false;
        let mut at = 0;
        while at < eb.len() {
            let ws_at = at;
            let ws_len = eb[at..].iter().take_while(|c| ws.contains(c)).count();
            at += ws_len;
            let name_len = eb[at..].iter().take_while(|c| !ws.contains(c)).count();
            if name_len == 0 {
                break;
            }
            let name = &existing[at..at + name_len];
            at += name_len;
            if !keep(name) {
                modified = true;
                continue;
            }
            if seen.contains(&name) {
                continue;
            }
            seen.push(name);
            if !class.is_empty() {
                class.push_str(&existing[ws_at..ws_at + ws_len]);
            }
            class.push_str(name);
        }
        if !modified {
            continue;
        }
        let (a_start, a_end) = tag.spans[idx];
        out.push_str(&content[last..a_start]);
        last = a_end;
        if !class.is_empty() {
            // set_attribute(): replaces the first declaration only.
            out.push_str(&format!("class=\"{}\"", esc_attr(ctx, &class)));
        } else {
            // remove_attribute(): also removes every duplicate `class` declaration.
            for (_, (d_start, d_end)) in tag.duplicates.iter().filter(|(n, _)| n == "class") {
                out.push_str(&content[last..*d_start]);
                last = *d_end;
            }
        }
    }
    out.push_str(&content[last..]);
    out
}

/// `wp_kses( $content, $allowed_html, $allowed_protocols )`. An empty protocol list
/// means `wp_allowed_protocols()`.
pub fn wp_kses(
    ctx: &Ctx,
    content: &str,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
) -> String {
    let owned: Vec<String>;
    let protocols: Vec<&str> = if allowed_protocols.is_empty() {
        owned = wp_allowed_protocols(ctx);
        owned.iter().map(String::as_str).collect()
    } else {
        allowed_protocols.to_vec()
    };
    let content = wp_kses_no_null(content, false);
    let content = wp_kses_normalize_entities(&content, "html");
    let content = wp_kses_hook(ctx, &content, allowed_html, &protocols);
    let resolved = resolve_allowed(ctx, allowed_html);
    let st = KsesRun {
        allowed: &resolved,
        protocols: &protocols,
        original: allowed_html,
    };
    wp_kses_split_inner(ctx, &content, &st)
}

/// `wp_kses_hook()`: the `pre_kses` filter.
pub fn wp_kses_hook(
    ctx: &Ctx,
    content: &str,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
) -> String {
    if !has_filter(ctx, "pre_kses") {
        return content.to_string();
    }
    let v = apply_filters(
        ctx,
        "pre_kses",
        Value::String(content.to_string()),
        &[allowed_html.to_value(), json!(allowed_protocols)],
    );
    util::vstr(&v)
}

/// `wp_kses_version()`.
pub fn wp_kses_version() -> &'static str {
    "0.2.2"
}

struct KsesRun<'a> {
    allowed: &'a Value,
    protocols: &'a [&'a str],
    original: AllowedHtml<'a>,
}

/// `wp_kses_split( $content, $allowed_html, $allowed_protocols )`.
pub fn wp_kses_split(
    ctx: &Ctx,
    content: &str,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
) -> String {
    let resolved = resolve_allowed(ctx, allowed_html);
    let st = KsesRun {
        allowed: &resolved,
        protocols: allowed_protocols,
        original: allowed_html,
    };
    wp_kses_split_inner(ctx, content, &st)
}

/// Find the end of the kses token starting at `p` (a `<` or `>`), emulating
/// `wp_kses_split()`'s token regex.
fn kses_token_end(b: &[u8], p: usize) -> usize {
    let len = b.len();
    if b[p] == b'>' {
        return p + 1;
    }
    // (<!--.*?(-->|$))
    if b[p..].starts_with(b"<!--") {
        let mut i = p + 4;
        loop {
            if b[i..].starts_with(b"-->") {
                return i + 3;
            }
            if i == len || (i == len - 1 && b[i] == b'\n') {
                return i;
            }
            if b[i] == b'\n' {
                break;
            }
            i += 1;
        }
    }
    // </[^a-zA-Z][^>]*>
    if b[p..].starts_with(b"</")
        && p + 2 < len
        && !b[p + 2].is_ascii_alphabetic()
        && let Some(q) = b[p + 3..].iter().position(|&c| c == b'>')
    {
        return p + 3 + q + 1;
    }
    // <![^>]*>
    if b[p..].starts_with(b"<!")
        && let Some(q) = b[p + 2..].iter().position(|&c| c == b'>')
    {
        return p + 2 + q + 1;
    }
    // <[^>]*(>|$)
    match b[p + 1..].iter().position(|&c| c == b'>') {
        Some(q) => p + 1 + q + 1,
        None => len,
    }
}

fn wp_kses_split_inner(ctx: &Ctx, content: &str, st: &KsesRun) -> String {
    let b = content.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' || b[i] == b'>' {
            let end = kses_token_end(b, i);
            out.push_str(&content[last..i]);
            out.push_str(&wp_kses_split2_inner(ctx, &content[i..end], st));
            i = end;
            last = end;
        } else {
            i += 1;
        }
    }
    out.push_str(&content[last..]);
    out
}

/// `wp_kses_split2( $content, $allowed_html, $allowed_protocols )`: filters one token.
pub fn wp_kses_split2(
    ctx: &Ctx,
    content: &str,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
) -> String {
    let resolved = resolve_allowed(ctx, allowed_html);
    let st = KsesRun {
        allowed: &resolved,
        protocols: allowed_protocols,
        original: allowed_html,
    };
    wp_kses_split2_inner(ctx, content, &st)
}

lazy_re!(RE_BOGUS_COMMENT, r"^(?:</[^a-zA-Z][^>]*>|<![a-z][^>]*>)\z");
lazy_re!(RE_DASHES, r"--+");
lazy_re!(RE_ELEMENT, r"^<\s*(/\s*)?([a-zA-Z0-9-]+)([^>]*)>?\z");

fn wp_kses_split2_inner(ctx: &Ctx, content: &str, st: &KsesRun) -> String {
    let content = wp_kses_stripslashes(content);
    if !content.starts_with('<') {
        return "&gt;".to_string();
    }
    if RE_BOGUS_COMMENT.is_match(content.as_bytes()) {
        let opener = content.as_bytes()[1] as char;
        let mut inner = content[2..content.len() - 1].to_string();
        loop {
            let prev = inner.clone();
            inner = wp_kses(ctx, &inner, st.original, st.protocols);
            if prev == inner {
                break;
            }
        }
        return format!("<{opener}{inner}>");
    }
    if content.starts_with("<!--") {
        let mut inner = phpfn::str_replace_all(&content, &["<!--", "-->"], "");
        loop {
            let n = wp_kses(ctx, &inner, st.original, st.protocols);
            if n == inner {
                break;
            }
            inner = n;
        }
        if inner.is_empty() {
            return String::new();
        }
        let mut inner = preg::replace(&RE_DASHES, &inner, "-");
        if inner.ends_with('-') {
            inner.pop();
        } else if inner.ends_with("-\n") {
            inner.remove(inner.len() - 2);
        }
        return format!("<!--{inner}-->");
    }
    let Some(caps) = RE_ELEMENT.captures(content.as_bytes()) else {
        return String::new();
    };
    let slash = phpfn::trim(&preg::group(&caps, 1)).to_string();
    let elem = preg::group(&caps, 2);
    let attrlist = preg::group(&caps, 3);
    if !is_set(st.allowed.get(elem.to_ascii_lowercase())) {
        return String::new();
    }
    if !slash.is_empty() {
        return format!("</{elem}>");
    }
    wp_kses_attr_inner(ctx, &elem, &attrlist, st.allowed, st.protocols)
}

/// PHP `isset()` on an optional value.
fn is_set(v: Option<&Value>) -> bool {
    v.is_some_and(|v| !v.is_null())
}

/// PHP `empty()`.
fn php_empty(v: Option<&Value>) -> bool {
    match v {
        None => true,
        Some(v) => !rf_core::php::truthy(v),
    }
}

/// `wp_kses_uri_attributes()` (filter `wp_kses_uri_attributes`).
pub fn wp_kses_uri_attributes(ctx: &Ctx) -> Vec<String> {
    let base: Vec<String> = [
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
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if !has_filter(ctx, "wp_kses_uri_attributes") {
        return base;
    }
    value_to_string_list(&apply_filters(
        ctx,
        "wp_kses_uri_attributes",
        util::string_list_value(&base),
        &[],
    ))
}

lazy_re!(RE_XHTML_SLASH, r"\s*/\s*\z");
lazy_re!(RE_ANGLE, r"[<>]");

/// `wp_kses_attr( $element, $attr, $allowed_html, $allowed_protocols )`.
pub fn wp_kses_attr(
    ctx: &Ctx,
    element: &str,
    attr: &str,
    allowed_html: AllowedHtml,
    allowed_protocols: &[&str],
) -> String {
    let resolved = resolve_allowed(ctx, allowed_html);
    wp_kses_attr_inner(ctx, element, attr, &resolved, allowed_protocols)
}

fn ends_with_xhtml_slash(attr: &str) -> bool {
    // '%\s*/\s*$%' — `$` also matches before a final newline
    let t = attr.trim_end_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    t.ends_with('/') || RE_XHTML_SLASH.is_match(attr.as_bytes())
}

fn wp_kses_attr_inner(
    ctx: &Ctx,
    element: &str,
    attr: &str,
    allowed: &Value,
    protocols: &[&str],
) -> String {
    let xhtml_slash = if ends_with_xhtml_slash(attr) {
        " /"
    } else {
        ""
    };
    let element_low = element.to_ascii_lowercase();
    let el = allowed.get(&element_low);
    if php_empty(el) || el == Some(&Value::Bool(true)) {
        return format!("<{element}{xhtml_slash}>");
    }
    let el = el.cloned().unwrap_or(Value::Null);
    let attrarr = wp_kses_hair(ctx, attr, protocols);
    // Required attributes.
    let mut required: Vec<String> = Vec::new();
    if let Value::Object(m) = &el {
        for (k, v) in m {
            if v.get("required") == Some(&Value::Bool(true)) {
                required.push(k.clone());
            }
        }
    }
    let stripped_tag = if xhtml_slash.is_empty() {
        format!("<{element}>")
    } else {
        String::new()
    };
    let mut attr2 = String::new();
    for a in attrarr {
        let lname = a.name.to_ascii_lowercase();
        let is_required = required.contains(&lname);
        let mut name = a.name.clone();
        let mut value = a.value.clone();
        let mut whole = a.whole.clone();
        if wp_kses_attr_check(
            ctx, &mut name, &mut value, &mut whole, a.vless, element, allowed,
        ) {
            attr2.push(' ');
            attr2.push_str(&whole);
            if is_required {
                required.retain(|r| *r != lname);
            }
        } else if is_required {
            return stripped_tag;
        }
    }
    if !required.is_empty() {
        return stripped_tag;
    }
    let attr2 = preg::replace(&RE_ANGLE, &attr2, "");
    format!("<{element}{attr2}{xhtml_slash}>")
}

/// One attribute as returned by [`wp_kses_hair`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KsesAttr {
    pub name: String,
    pub value: String,
    pub whole: String,
    /// `vless`: true when the attribute has no value (`'y'`).
    pub vless: bool,
}

/// A registry of named `value_callback` implementations for kses attribute rules
/// (`'value_callback' => 'my_function'`). `_wp_kses_allow_pdf_objects` is built in.
#[derive(Default, Clone)]
pub struct KsesValueCallbacks(pub HashMap<String, crate::util::CtxStrPredicate>);

/// `wp_kses_attr_check( &$name, &$value, &$whole, $vless, $element, $allowed_html )`.
pub fn wp_kses_attr_check(
    ctx: &Ctx,
    name: &mut String,
    value: &mut String,
    whole: &mut String,
    vless: bool,
    element: &str,
    allowed_html: &Value,
) -> bool {
    let name_low = name.to_ascii_lowercase();
    let element_low = element.to_ascii_lowercase();
    let fail = |name: &mut String, value: &mut String, whole: &mut String| {
        name.clear();
        value.clear();
        whole.clear();
        false
    };
    let Some(allowed_attr) = allowed_html.get(&element_low).filter(|v| !v.is_null()) else {
        return fail(name, value, whole);
    };
    let mut allowed_attr: Cow<Value> = Cow::Borrowed(allowed_attr);
    let rule = allowed_attr.get(&name_low).cloned();
    if !is_set(rule.as_ref()) || rule == Some(Value::String(String::new())) {
        let data_ok = name_low.starts_with("data-")
            && !php_empty(allowed_attr.get("data-*"))
            && name_low[5..]
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
            && name_low.len() > 5;
        if data_ok {
            let d = allowed_attr
                .get("data-*")
                .cloned()
                .unwrap_or(Value::Bool(true));
            if let Value::Object(m) = allowed_attr.to_mut() {
                m.insert(name_low.clone(), d);
            } else {
                allowed_attr = Cow::Owned(json!({ name_low.clone(): d }));
            }
        } else {
            return fail(name, value, whole);
        }
    }
    if name_low.starts_with("data-wp-bind--")
        && _wp_kses_directive_binds_value_restricted_attribute(&name_low, &allowed_attr)
    {
        return fail(name, value, whole);
    }
    if name_low == "style" {
        let decoded = entities::decode_attribute(value);
        let new_value = safecss_filter_attr(ctx, &decoded);
        if new_value.is_empty() || new_value == "0" {
            return fail(name, value, whole);
        }
        if new_value != decoded {
            let encoded = esc_attr(ctx, &new_value);
            if !value.is_empty() {
                *whole = whole.replace(value.as_str(), &encoded);
            }
            *value = encoded;
        }
    }
    if let Some(Value::Object(checks)) = allowed_attr.get(&name_low) {
        for (k, v) in checks {
            if !wp_kses_check_attr_val(ctx, value, vless, k, v) {
                return fail(name, value, whole);
            }
        }
    } else if let Some(Value::Array(checks)) = allowed_attr.get(&name_low) {
        for (i, v) in checks.iter().enumerate() {
            if !wp_kses_check_attr_val(ctx, value, vless, &i.to_string(), v) {
                return fail(name, value, whole);
            }
        }
    }
    true
}

/// `wp_kses_hair( $attr, $allowed_protocols )`: parses an attribute list (through the
/// HTML API's tokenizer rules) into normalized `name="value"` pieces.
pub fn wp_kses_hair(ctx: &Ctx, attr: &str, allowed_protocols: &[&str]) -> Vec<KsesAttr> {
    let parsed = crate::tagscan::parse_attribute_string(attr);
    if parsed.is_empty() {
        return Vec::new();
    }
    let uris = wp_kses_uri_attributes(ctx);
    let mut out = Vec::with_capacity(parsed.len());
    for (name, value) in parsed {
        match value {
            None => out.push(KsesAttr {
                whole: name.clone(),
                name,
                value: String::new(),
                vless: true,
            }),
            Some(v) => {
                let v = if uris.contains(&name) {
                    wp_kses_bad_protocol(&v, allowed_protocols)
                } else {
                    v
                };
                let recoded = phpfn::strtr(
                    &v,
                    &[
                        ("&", "&amp;"),
                        ("<", "&lt;"),
                        (">", "&gt;"),
                        ("'", "&apos;"),
                        ("\"", "&quot;"),
                    ],
                );
                out.push(KsesAttr {
                    whole: format!("{name}=\"{recoded}\""),
                    name,
                    value: recoded,
                    vless: false,
                });
            }
        }
    }
    out
}

lazy_re!(
    RE_ATTR_PARSE,
    r"^(<\s*)(/\s*)?([a-zA-Z0-9]+\s*)([^>]*)(>?)\z"
);
lazy_re!(RE_XHTML_SLASH_CAP, r"\s*/\s*\z");

/// `wp_kses_attr_parse( $element )`: splits an element into front matter, raw
/// attributes and back matter. `None` = `false`.
pub fn wp_kses_attr_parse(element: &str) -> Option<Vec<String>> {
    let caps = RE_ATTR_PARSE.captures(element.as_bytes())?;
    let begin = preg::group(&caps, 1);
    let slash = preg::group(&caps, 2);
    let elname = preg::group(&caps, 3);
    let mut attr = preg::group(&caps, 4);
    let end = preg::group(&caps, 5);
    if !slash.is_empty() {
        return None;
    }
    let xhtml_slash = match RE_XHTML_SLASH_CAP.find(attr.as_bytes()) {
        Some(m) => {
            let s = attr[m.start()..].to_string();
            attr.truncate(m.start());
            s
        }
        None => String::new(),
    };
    let mut arr = wp_kses_hair_parse(&attr)?;
    arr.insert(0, format!("{begin}{slash}{elname}"));
    arr.push(format!("{xhtml_slash}{end}"));
    Some(arr)
}

const HAIR_RE: &str = r#"(?:[_a-zA-Z][-_a-zA-Z0-9:.]*|\[\[?[^\[\]]+\]\]?)(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"']+(?:\s|\z))|(?:\s|\z))\s*"#;
static RE_HAIR_VALIDATE: Lazy<regex::bytes::Regex> =
    Lazy::new(|| preg::re(&format!("^(?:{HAIR_RE})+\\z")));
static RE_HAIR_EXTRACT: Lazy<regex::bytes::Regex> = Lazy::new(|| preg::re(HAIR_RE));

/// `wp_kses_hair_parse( $attr )`: splits raw attributes without normalizing them.
pub fn wp_kses_hair_parse(attr: &str) -> Option<Vec<String>> {
    if attr.is_empty() {
        return Some(Vec::new());
    }
    if RE_HAIR_VALIDATE.is_match(attr.as_bytes()) {
        Some(
            RE_HAIR_EXTRACT
                .find_iter(attr.as_bytes())
                .map(|m| preg::to_string(m.as_bytes().to_vec()))
                .collect(),
        )
    } else {
        None
    }
}

/// `wp_kses_check_attr_val( $value, $vless, $checkname, $checkvalue )`.
pub fn wp_kses_check_attr_val(
    ctx: &Ctx,
    value: &str,
    vless: bool,
    checkname: &str,
    checkvalue: &Value,
) -> bool {
    lazy_re!(RE_INT, r"^\s{0,6}[0-9]{1,6}\s{0,6}\z");
    let num = |v: &Value| rf_core::php::value_intval(v);
    match checkname.to_ascii_lowercase().as_str() {
        "maxlen" => value.len() as i64 <= num(checkvalue),
        "minlen" => value.len() as i64 >= num(checkvalue),
        "maxval" => {
            RE_INT.is_match(value.as_bytes()) && rf_core::php::intval(value) <= num(checkvalue)
        }
        "minval" => {
            RE_INT.is_match(value.as_bytes()) && rf_core::php::intval(value) >= num(checkvalue)
        }
        "valueless" => util::vstr(checkvalue).to_ascii_lowercase() == if vless { "y" } else { "n" },
        "values" => {
            let lv = value.to_ascii_lowercase();
            value_to_string_list(checkvalue).contains(&lv)
        }
        "value_callback" => {
            let name = util::vstr(checkvalue);
            if name == "_wp_kses_allow_pdf_objects" {
                return _wp_kses_allow_pdf_objects(ctx, value);
            }
            match ctx
                .reg::<KsesValueCallbacks>()
                .and_then(|r| r.0.get(&name).cloned())
            {
                Some(cb) => cb(ctx, value),
                None => false,
            }
        }
        _ => true,
    }
}

/// `wp_kses_bad_protocol( $content, $allowed_protocols )`: removes disallowed URL
/// protocols.
pub fn wp_kses_bad_protocol(content: &str, allowed_protocols: &[&str]) -> String {
    let content = wp_kses_no_null(content, true);
    if (content.starts_with("https://") && allowed_protocols.contains(&"https"))
        || (content.starts_with("http://") && allowed_protocols.contains(&"http"))
    {
        return content;
    }
    let mut content = content;
    let mut iterations = 0;
    let mut original;
    loop {
        original = content.clone();
        content = wp_kses_bad_protocol_once(&content, allowed_protocols, 1);
        iterations += 1;
        if original == content || iterations >= 6 {
            break;
        }
    }
    if original != content {
        return String::new();
    }
    content
}

lazy_re!(RE_NO_NULL, r"[\x00-\x08\x0B\x0C\x0E-\x1F]");
lazy_re!(RE_SLASH_ZERO, r"\\+0+");

/// `wp_kses_no_null( $content, $options )`. `remove_slash_zero` = `slash_zero => remove`
/// (the default when no options are given).
pub fn wp_kses_no_null(content: &str, remove_slash_zero: bool) -> String {
    let mut c = preg::replace(&RE_NO_NULL, content, "");
    if remove_slash_zero {
        c = preg::replace(&RE_SLASH_ZERO, &c, "");
    }
    c
}

/// `wp_kses_stripslashes( $content )`: `\"` → `"`.
pub fn wp_kses_stripslashes(content: &str) -> String {
    content.replace("\\\"", "\"")
}

/// `wp_kses_array_lc( $inarray )`: lower-cases tag and attribute names.
pub fn wp_kses_array_lc(inarray: &Value) -> Value {
    let mut out = serde_json::Map::new();
    if let Value::Object(m) = inarray {
        for (k, v) in m {
            let mut inner = serde_json::Map::new();
            if let Value::Object(m2) = v {
                for (k2, v2) in m2 {
                    inner.insert(k2.to_ascii_lowercase(), v2.clone());
                }
            }
            out.insert(k.to_ascii_lowercase(), Value::Object(inner));
        }
    }
    Value::Object(out)
}

lazy_re!(RE_HTML_ERROR, r#"^("[^"]*("|\z)|'[^']*('|\z)|\S)*\s*"#);

/// `wp_kses_html_error( $attr )`.
pub fn wp_kses_html_error(attr: &str) -> String {
    preg::replace(&RE_HTML_ERROR, attr, "")
}

lazy_re!(RE_COLON_SPLIT, r"(?i):|&#0*58;|&#x0*3a;|&colon;");

/// Adds the missing `;` to `&#58` / `&#x3a` colon references
/// (`'/(&#0*58(?![;0-9])|&#x0*3a(?![;a-f0-9]))/i'` → `'$1;'`).
fn fix_colon_entities(content: &str) -> String {
    let b = content.as_bytes();
    let mut out = String::with_capacity(content.len() + 4);
    let mut last = 0;
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'&' && b[i + 1] == b'#' {
            let mut j = i + 2;
            let hex = matches!(b.get(j), Some(b'x') | Some(b'X'));
            if hex {
                j += 1;
            }
            while j < b.len() && b[j] == b'0' {
                j += 1;
            }
            let (ok, end) = if hex {
                let m = b.len() >= j + 2 && b[j] == b'3' && (b[j + 1] == b'a' || b[j + 1] == b'A');
                let next_ok = !b.get(j + 2).is_some_and(|c| {
                    *c == b';'
                        || c.is_ascii_digit()
                        || (b'a'..=b'f').contains(&c.to_ascii_lowercase())
                });
                (m && next_ok, j + 2)
            } else {
                let m = b.len() >= j + 2 && b[j] == b'5' && b[j + 1] == b'8';
                let next_ok = !b
                    .get(j + 2)
                    .is_some_and(|c| *c == b';' || c.is_ascii_digit());
                (m && next_ok, j + 2)
            };
            if ok {
                out.push_str(&content[last..end]);
                out.push(';');
                last = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&content[last..]);
    out
}

/// `wp_kses_bad_protocol_once( $content, $allowed_protocols, $count )`.
pub fn wp_kses_bad_protocol_once(content: &str, allowed_protocols: &[&str], count: u32) -> String {
    let content = fix_colon_entities(content);
    let parts = preg::split(&RE_COLON_SPLIT, &content, 2, false, false);
    if parts.len() == 2 && !parts[0].contains("/?") {
        let rest = phpfn::trim(&parts[1]).to_string();
        let protocol = wp_kses_bad_protocol_once2(&parts[0], allowed_protocols);
        let mut rest = rest;
        if protocol == "feed:" {
            if count > 2 {
                return String::new();
            }
            rest = wp_kses_bad_protocol_once(&rest, allowed_protocols, count + 1);
            if rest.is_empty() || rest == "0" {
                return rest;
            }
        }
        return format!("{protocol}{rest}");
    }
    content
}

/// `wp_kses_bad_protocol_once2( $scheme, $allowed_protocols )`.
pub fn wp_kses_bad_protocol_once2(scheme: &str, allowed_protocols: &[&str]) -> String {
    let scheme = wp_kses_decode_entities_bytes(scheme);
    let scheme: Vec<u8> = scheme
        .into_iter()
        .filter(|&c| !phpfn::is_pcre_space(c))
        .collect();
    let scheme = preg::to_string(scheme);
    let scheme = wp_kses_no_null(&scheme, true).to_ascii_lowercase();
    if allowed_protocols
        .iter()
        .any(|p| p.to_ascii_lowercase() == scheme)
    {
        format!("{scheme}:")
    } else {
        String::new()
    }
}

lazy_re!(RE_NORM_DEC, r"&amp;#(0*[1-9][0-9]{0,6});");
lazy_re!(RE_NORM_HEX, r"&amp;#[Xx](0*[1-9A-Fa-f][0-9A-Fa-f]{0,5});");
lazy_re!(RE_NORM_NAMED, r"&amp;([A-Za-z]{2,8}[0-9]{0,2});");

/// `wp_kses_normalize_entities( $content, $context )` (`'html'` or `'xml'`).
pub fn wp_kses_normalize_entities(content: &str, context: &str) -> String {
    if !content.contains('&') {
        return content.to_string();
    }
    let content = content.replace('&', "&amp;");
    let content = preg::replace_callback(&RE_NORM_DEC, &content, |c| {
        wp_kses_normalize_entities2(&preg::group(c, 1)).into_bytes()
    });
    let content = preg::replace_callback(&RE_NORM_HEX, &content, |c| {
        wp_kses_normalize_entities3(&preg::group(c, 1)).into_bytes()
    });
    if context == "xml" {
        preg::replace_callback(&RE_NORM_NAMED, &content, |c| {
            wp_kses_xml_named_entities(&preg::group(c, 1)).into_bytes()
        })
    } else {
        preg::replace_callback(&RE_NORM_NAMED, &content, |c| {
            wp_kses_named_entities(&preg::group(c, 1)).into_bytes()
        })
    }
}

/// `wp_kses_named_entities()` callback.
pub fn wp_kses_named_entities(i: &str) -> String {
    if i.is_empty() {
        return String::new();
    }
    if ENTITY_NAMES.contains(i) {
        format!("&{i};")
    } else {
        format!("&amp;{i};")
    }
}

/// `wp_kses_xml_named_entities()` callback.
pub fn wp_kses_xml_named_entities(i: &str) -> String {
    if i.is_empty() {
        return String::new();
    }
    if XML_ENTITY_NAMES.contains(i) {
        format!("&{i};")
    } else if ENTITY_NAMES.contains(i) {
        entities::decode_named_html5(i)
            .map(str::to_string)
            .unwrap_or_else(|| format!("&{i};"))
    } else {
        format!("&amp;{i};")
    }
}

/// `wp_kses_normalize_entities2()` callback (decimal).
pub fn wp_kses_normalize_entities2(i: &str) -> String {
    if i.is_empty() {
        return String::new();
    }
    let n: i64 = i.parse().unwrap_or(0);
    if valid_unicode(n) {
        format!(
            "&#{};",
            phpfn::str_pad_left(i.trim_start_matches('0'), 3, '0')
        )
    } else {
        format!("&amp;#{i};")
    }
}

/// `wp_kses_normalize_entities3()` callback (hexadecimal).
pub fn wp_kses_normalize_entities3(hex: &str) -> String {
    if hex.is_empty() {
        return String::new();
    }
    let n = i64::from_str_radix(hex, 16).unwrap_or(-1);
    if !valid_unicode(n) {
        format!("&amp;#x{hex};")
    } else {
        format!("&#x{};", hex.trim_start_matches('0'))
    }
}

/// `valid_unicode( $i )`.
pub fn valid_unicode(i: i64) -> bool {
    i == 0x9
        || i == 0xA
        || i == 0xD
        || (0x20..=0xD7FF).contains(&i)
        || (0xE000..=0xFFFD).contains(&i)
        || (0x10000..=0x10FFFF).contains(&i)
}

/// `wp_kses_decode_entities( $content )` on bytes (PHP `chr()` wraps modulo 256).
pub fn wp_kses_decode_entities_bytes(content: &str) -> Vec<u8> {
    let b = content.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    // pass 1: &#([0-9]+);
    while i < b.len() {
        if b[i] == b'&' && b.get(i + 1) == Some(&b'#') {
            let ds = i + 2;
            let mut j = ds;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > ds && b.get(j) == Some(&b';') {
                let n = content[ds..j].parse::<u128>().unwrap_or(u128::MAX);
                // PHP chr( (int) "..." ): integer overflow saturates, then % 256
                let n = if n > i64::MAX as u128 {
                    i64::MAX as u128
                } else {
                    n
                };
                out.push((n % 256) as u8);
                i = j + 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    // pass 2: &#[Xx]([0-9A-Fa-f]+);
    let b = out;
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'&'
            && b.get(i + 1) == Some(&b'#')
            && matches!(b.get(i + 2), Some(b'x') | Some(b'X'))
        {
            let ds = i + 3;
            let mut j = ds;
            while j < b.len() && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j > ds && b.get(j) == Some(&b';') {
                let s = std::str::from_utf8(&b[ds..j]).unwrap_or("0");
                // hexdec() → float for large values; chr() takes it modulo 256
                let n = if s.len() > 15 {
                    0
                } else {
                    u64::from_str_radix(s, 16).unwrap_or(0)
                };
                out.push((n % 256) as u8);
                i = j + 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// `wp_kses_decode_entities( $content )`.
pub fn wp_kses_decode_entities(content: &str) -> String {
    preg::to_string(wp_kses_decode_entities_bytes(content))
}

/// `wp_filter_kses( $data )`: kses with the current filter as context (the
/// slashing of the PHP version is a no-op in RustFolio).
pub fn wp_filter_kses(ctx: &Ctx, data: &str) -> String {
    let ctxname = current_filter(ctx).unwrap_or_default();
    wp_kses(ctx, data, AllowedHtml::Context(&ctxname), &[])
}

/// `wp_kses_data( $data )`: kses with the current filter as context.
pub fn wp_kses_data(ctx: &Ctx, data: &str) -> String {
    let ctxname = current_filter(ctx).unwrap_or_default();
    wp_kses(ctx, data, AllowedHtml::Context(&ctxname), &[])
}

/// `wp_filter_post_kses( $data )`.
pub fn wp_filter_post_kses(ctx: &Ctx, data: &str) -> String {
    wp_kses(ctx, data, AllowedHtml::Context("post"), &[])
}

/// `wp_kses_post( $data )`.
pub fn wp_kses_post(ctx: &Ctx, data: &str) -> String {
    wp_kses(ctx, data, AllowedHtml::Context("post"), &[])
}

/// `wp_kses_post_deep( $data )`: `wp_kses_post()` on every string in a value.
pub fn wp_kses_post_deep(ctx: &Ctx, data: &Value) -> Value {
    crate::text::map_deep(data, &mut |v| match v {
        Value::String(s) => Value::String(wp_kses_post(ctx, s)),
        other => other.clone(),
    })
}

/// `wp_filter_nohtml_kses( $data )`.
pub fn wp_filter_nohtml_kses(ctx: &Ctx, data: &str) -> String {
    wp_kses(ctx, data, AllowedHtml::Context("strip"), &[])
}

/// `wp_kses_one_attr( $attr, $element )`: filters one attribute string.
pub fn wp_kses_one_attr(ctx: &Ctx, attr: &str, element: &str) -> String {
    let uris = wp_kses_uri_attributes(ctx);
    let allowed_html = resolve_context(ctx, "post");
    let protocols_owned = wp_allowed_protocols(ctx);
    let protocols: Vec<&str> = protocols_owned.iter().map(String::as_str).collect();
    let attr = wp_kses_no_null(attr, false);
    let b = attr.as_bytes();
    let lead_len = b.iter().take_while(|&&c| phpfn::is_pcre_space(c)).count();
    let trail_len = b
        .iter()
        .rev()
        .take_while(|&&c| phpfn::is_pcre_space(c))
        .count();
    let lead = attr[..lead_len].to_string();
    let trail = attr[attr.len() - trail_len..].to_string();
    // substr( $attr, strlen( $lead ), -strlen( $trail ) )
    let mut attr = if lead_len + trail_len >= attr.len() {
        String::new()
    } else {
        attr[lead_len..attr.len() - trail_len].to_string()
    };
    lazy_re!(RE_EQ, r"\s*=\s*");
    let split = preg::split(&RE_EQ, &attr, 2, false, false);
    let mut name = split[0].clone();
    let (mut value, vless);
    if split.len() == 2 {
        let mut v = split[1].clone();
        let quote = v.chars().next();
        let q = match quote {
            Some(q @ ('"' | '\'')) => {
                if !v.ends_with(q) {
                    return String::new();
                }
                v = if v.len() >= 2 {
                    v[1..v.len() - 1].to_string()
                } else {
                    String::new()
                };
                q
            }
            _ => '"',
        };
        v = esc_attr(ctx, &v);
        if uris.contains(&name.to_ascii_lowercase()) {
            v = wp_kses_bad_protocol(&v, &protocols);
        }
        attr = format!("{name}={q}{v}{q}");
        value = v;
        vless = false;
    } else {
        value = String::new();
        vless = true;
    }
    wp_kses_attr_check(
        ctx,
        &mut name,
        &mut value,
        &mut attr,
        vless,
        element,
        &allowed_html,
    );
    format!("{lead}{attr}{trail}")
}

/// `wp_kses_html` hooks: `kses_init_filters()` — adds kses to the title, comment and
/// post save filters.
pub fn kses_init_filters(ctx: &Ctx) {
    let mut h = ctx.hooks.borrow_mut();
    h.add_filter("title_save_pre", "wp_filter_kses", 10, |c, v, _| {
        Value::String(wp_filter_kses(c, &util::vstr(&v)))
    });
    drop(h);
    let unfiltered = current_user_can(ctx, "unfiltered_html");
    let mut h = ctx.hooks.borrow_mut();
    if unfiltered {
        h.add_filter(
            "pre_comment_content",
            "wp_filter_post_kses",
            10,
            |c, v, _| Value::String(wp_filter_post_kses(c, &util::vstr(&v))),
        );
    } else {
        h.add_filter("pre_comment_content", "wp_filter_kses", 10, |c, v, _| {
            Value::String(wp_filter_kses(c, &util::vstr(&v)))
        });
    }
    for tag in [
        "content_save_pre",
        "excerpt_save_pre",
        "content_filtered_save_pre",
    ] {
        h.add_filter(tag, "wp_filter_post_kses", 10, |c, v, _| {
            Value::String(wp_filter_post_kses(c, &util::vstr(&v)))
        });
    }
    // wp_filter_global_styles_post (priority 9) belongs to rf-themejson
    // (WP_Theme_JSON::remove_insecure_properties) and is installed there.
}

/// `kses_remove_filters()`.
pub fn kses_remove_filters(ctx: &Ctx) {
    let mut h = ctx.hooks.borrow_mut();
    h.remove_filter("title_save_pre", "wp_filter_kses", None);
    h.remove_filter("pre_comment_content", "wp_filter_post_kses", None);
    h.remove_filter("pre_comment_content", "wp_filter_kses", None);
    h.remove_filter("content_save_pre", "wp_filter_global_styles_post", Some(9));
    h.remove_filter(
        "content_filtered_save_pre",
        "wp_filter_global_styles_post",
        Some(9),
    );
    h.remove_filter("content_save_pre", "wp_filter_post_kses", None);
    h.remove_filter("excerpt_save_pre", "wp_filter_post_kses", None);
    h.remove_filter("content_filtered_save_pre", "wp_filter_post_kses", None);
}

/// `kses_init()`: (re)installs the kses filters unless the user has `unfiltered_html`.
pub fn kses_init(ctx: &Ctx) {
    kses_remove_filters(ctx);
    if !current_user_can(ctx, "unfiltered_html") {
        kses_init_filters(ctx);
    }
}

/// The default `safe_style_css` list.
pub const SAFE_STYLE_CSS: &[&str] = &[
    "background",
    "background-color",
    "background-image",
    "background-position",
    "background-repeat",
    "background-size",
    "background-attachment",
    "background-blend-mode",
    "border",
    "border-radius",
    "border-width",
    "border-color",
    "border-style",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-style",
    "border-bottom-width",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-top",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-style",
    "border-top-width",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-spacing",
    "border-collapse",
    "caption-side",
    "columns",
    "column-count",
    "column-fill",
    "column-gap",
    "column-rule",
    "column-span",
    "column-width",
    "display",
    "color",
    "filter",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "letter-spacing",
    "line-height",
    "text-align",
    "text-decoration",
    "text-indent",
    "text-transform",
    "white-space",
    "height",
    "min-height",
    "max-height",
    "width",
    "min-width",
    "max-width",
    "margin",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "margin-top",
    "margin-block-start",
    "margin-block-end",
    "margin-inline-start",
    "margin-inline-end",
    "padding",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "padding-top",
    "padding-block-start",
    "padding-block-end",
    "padding-inline-start",
    "padding-inline-end",
    "flex",
    "flex-basis",
    "flex-direction",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "gap",
    "column-gap",
    "row-gap",
    "grid-template-columns",
    "grid-auto-columns",
    "grid-column-start",
    "grid-column-end",
    "grid-column",
    "grid-column-gap",
    "grid-template-rows",
    "grid-auto-rows",
    "grid-row-start",
    "grid-row-end",
    "grid-row",
    "grid-row-gap",
    "grid-gap",
    "justify-content",
    "justify-items",
    "justify-self",
    "align-content",
    "align-items",
    "align-self",
    "clear",
    "cursor",
    "direction",
    "float",
    "list-style-type",
    "object-fit",
    "object-position",
    "opacity",
    "overflow",
    "vertical-align",
    "writing-mode",
    "position",
    "top",
    "right",
    "bottom",
    "left",
    "z-index",
    "box-shadow",
    "aspect-ratio",
    "container-type",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "color-interpolation",
    "color-interpolation-filters",
    "paint-order",
    "stop-color",
    "stop-opacity",
    "flood-color",
    "flood-opacity",
    "lighting-color",
    "marker",
    "marker-end",
    "marker-mid",
    "marker-start",
    "clip-path",
    "clip-rule",
    "mask",
    "mask-type",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x",
    "y",
    "d",
    "alignment-baseline",
    "baseline-shift",
    "dominant-baseline",
    "glyph-orientation-horizontal",
    "glyph-orientation-vertical",
    "text-anchor",
    "unicode-bidi",
    "word-spacing",
    "font-size-adjust",
    "font-stretch",
    "color-rendering",
    "image-rendering",
    "shape-rendering",
    "text-rendering",
    "vector-effect",
    "transform",
    "transform-origin",
    "pointer-events",
    "visibility",
    "--*",
];

const CSS_URL_DATA_TYPES: &[&str] = &[
    "background",
    "background-image",
    "cursor",
    "filter",
    "list-style",
    "list-style-image",
    "clip-path",
    "fill",
    "marker",
    "marker-end",
    "marker-mid",
    "marker-start",
    "mask",
    "stroke",
];
const CSS_GRADIENT_DATA_TYPES: &[&str] = &["background", "background-image"];

const CSS_FUNCTIONS: &[&str] = &[
    "var",
    "calc",
    "min",
    "max",
    "minmax",
    "clamp",
    "repeat",
    "matrix",
    "matrix3d",
    "perspective",
    "rotate",
    "rotate3d",
    "rotateX",
    "rotateY",
    "rotateZ",
    "scale",
    "scale3d",
    "scaleX",
    "scaleY",
    "scaleZ",
    "skew",
    "skewX",
    "skewY",
    "translate",
    "translate3d",
    "translateX",
    "translateY",
    "translateZ",
    "circle",
    "ellipse",
    "inset",
    "path",
    "polygon",
    "rect",
    "shape",
    "xywh",
];

/// Removes `\b(?:var|calc|...)(\((?:[^()]|(?1))*\))` (balanced, recursive) matches.
fn strip_css_functions(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut i = 0;
    'scan: while i < b.len() {
        if phpfn::is_word(b[i]) && (i == 0 || !phpfn::is_word(b[i - 1])) {
            for name in CSS_FUNCTIONS {
                let n = name.as_bytes();
                if b[i..].starts_with(n) && b.get(i + n.len()) == Some(&b'(') {
                    // balanced parentheses
                    let mut depth = 0usize;
                    let mut j = i + n.len();
                    let mut end = None;
                    while j < b.len() {
                        match b[j] {
                            b'(' => depth += 1,
                            b')' => {
                                depth -= 1;
                                if depth == 0 {
                                    end = Some(j + 1);
                                    break;
                                }
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    if let Some(end) = end {
                        out.push_str(&s[last..i]);
                        last = end;
                        i = end;
                        continue 'scan;
                    }
                }
            }
        }
        i += 1;
    }
    out.push_str(&s[last..]);
    out
}

/// `preg_match( '/^url\(\s*([\'\"]?)(.*)(\g1)\s*\)$/', $url_match )` → group 2.
fn css_url_piece(url_match: &str) -> Option<String> {
    let inner = url_match.strip_prefix("url(")?.strip_suffix(')')?;
    let ib = inner.as_bytes();
    let lead = ib.iter().take_while(|&&c| phpfn::is_pcre_space(c)).count();
    let rest = &inner[lead..];
    if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let body = &rest[1..];
        // last q followed only by whitespace
        let bb = body.as_bytes();
        let mut k = bb.len();
        while k > 0 && phpfn::is_pcre_space(bb[k - 1]) {
            k -= 1;
        }
        // try positions from the right: `.*` greedy → rightmost q such that only spaces follow
        let mut pos = None;
        let mut j = bb.len();
        while j > 0 {
            j -= 1;
            if bb[j] == q as u8 && bb[j + 1..].iter().all(|&c| phpfn::is_pcre_space(c)) {
                pos = Some(j);
                break;
            }
        }
        let _ = k;
        if let Some(p) = pos {
            return Some(body[..p].to_string());
        }
    }
    Some(rest.to_string())
}

lazy_re!(RE_CSS_URL, r"url\([^)]+\)");
lazy_re!(
    RE_CSS_GRADIENT,
    r"(?:repeating-)?(?:linear|radial|conic)-gradient\((?:[^()]|\([^()]*\))*\)"
);
lazy_re!(RE_CSS_VAR_NAME, r"^--[a-zA-Z0-9-_]+\z");
lazy_re!(RE_CSS_BAD, r"[\\(&=}]|/\*");

/// `safecss_filter_attr( $css )`: keeps only safe CSS declarations
/// (filters `safe_style_css` and `safecss_filter_attr_allow_css`).
pub fn safecss_filter_attr(ctx: &Ctx, css: &str) -> String {
    let css = wp_kses_no_null(css, true);
    let css = css.replace(['\n', '\r', '\t'], "");
    let protocols_owned = wp_allowed_protocols(ctx);
    let protocols: Vec<&str> = protocols_owned.iter().map(String::as_str).collect();
    let trimmed = phpfn::trim(&css).to_string();
    let css_array: Vec<&str> = trimmed.split(';').collect();
    let mut allowed_attr: Vec<String> = if has_filter(ctx, "safe_style_css") {
        value_to_string_list(&apply_filters(
            ctx,
            "safe_style_css",
            util::string_list_value(SAFE_STYLE_CSS),
            &[],
        ))
    } else {
        SAFE_STYLE_CSS.iter().map(|s| s.to_string()).collect()
    };
    if allowed_attr.is_empty() {
        return css;
    }
    let allows_vars = allowed_attr.iter().any(|a| a == "--*");
    let mut out = String::new();
    for css_item in css_array {
        if css_item.is_empty() {
            continue;
        }
        let css_item = phpfn::trim(css_item).to_string();
        let mut css_test_string = css_item.clone();
        let mut found = false;
        let mut url_attr = false;
        let mut gradient_attr = false;
        let mut parts: Vec<String> = Vec::new();
        if !css_item.contains(':') {
            found = true;
        } else {
            parts = css_item.splitn(2, ':').map(str::to_string).collect();
            let selector = phpfn::trim(&parts[0]).to_string();
            let mut is_custom_var = false;
            if allows_vars && RE_CSS_VAR_NAME.is_match(selector.as_bytes()) {
                allowed_attr.push(selector.clone());
                is_custom_var = true;
            }
            if allowed_attr.contains(&selector) {
                found = true;
                url_attr = CSS_URL_DATA_TYPES.contains(&selector.as_str());
                gradient_attr = CSS_GRADIENT_DATA_TYPES.contains(&selector.as_str());
            }
            if is_custom_var {
                let v = phpfn::trim(&parts[1]).to_string();
                url_attr = v.starts_with("url(");
                gradient_attr = v.contains("-gradient(");
            }
        }
        if found && url_attr {
            let value = parts.get(1).cloned().unwrap_or_default();
            for m in RE_CSS_URL.find_iter(value.as_bytes()) {
                let url_match = preg::to_string(m.as_bytes().to_vec());
                let piece = css_url_piece(&url_match).unwrap_or_default();
                if piece.is_empty() || piece == "0" {
                    found = false;
                    break;
                }
                let url = phpfn::trim(&piece).to_string();
                if url.is_empty() || url == "0" || wp_kses_bad_protocol(&url, &protocols) != url {
                    found = false;
                    break;
                }
                css_test_string = css_test_string.replace(&url_match, "");
            }
        }
        if found && gradient_attr {
            let matches: Vec<String> = RE_CSS_GRADIENT
                .find_iter(css_test_string.as_bytes())
                .map(|m| preg::to_string(m.as_bytes().to_vec()))
                .collect();
            for g in matches {
                css_test_string = css_test_string.replace(&g, "");
            }
        }
        if found {
            css_test_string = strip_css_functions(&css_test_string);
            let mut allow_css = !RE_CSS_BAD.is_match(css_test_string.as_bytes());
            if has_filter(ctx, "safecss_filter_attr_allow_css") {
                allow_css = apply_filters_bool(
                    ctx,
                    "safecss_filter_attr_allow_css",
                    allow_css,
                    &[json!(css_test_string)],
                );
            }
            if allow_css {
                if !out.is_empty() {
                    out.push(';');
                }
                out.push_str(&css_item);
            }
        }
    }
    out
}

/// `_wp_add_global_attributes( $value )`.
pub fn _wp_add_global_attributes(value: Value) -> Value {
    let global = json!({
        "aria-controls": true, "aria-current": true, "aria-describedby": true, "aria-details": true,
        "aria-expanded": true, "aria-hidden": true, "aria-label": true, "aria-labelledby": true,
        "aria-live": true, "class": true, "data-*": true, "dir": true, "hidden": true, "id": true,
        "lang": true, "style": true, "tabindex": true, "title": true, "role": true, "xml:lang": true
    });
    let value = if value == Value::Bool(true) {
        Value::Object(Default::default())
    } else {
        value
    };
    match value {
        Value::Object(mut m) => {
            if let Value::Object(g) = global {
                for (k, v) in g {
                    m.insert(k, v);
                }
            }
            Value::Object(m)
        }
        Value::Array(a) if a.is_empty() => global,
        other => other,
    }
}

/// `_wp_kses_allow_pdf_objects( $url )`: only same-host uploaded PDFs are allowed in
/// `<object data>`.
pub fn _wp_kses_allow_pdf_objects(ctx: &Ctx, url: &str) -> bool {
    if url.contains('?') || url.contains('#') {
        return false;
    }
    if !url.ends_with(".pdf") {
        return false;
    }
    // wp_upload_dir()['url']: `upload_url_path` option or content_url( 'uploads' ).
    let upload_url_path = util::opt_str(ctx, "upload_url_path");
    let upload_url = if !upload_url_path.is_empty() {
        upload_url_path
    } else {
        rf_core::links::content_url(ctx, "uploads")
    };
    let parsed = crate::url::wp_parse_url(&upload_url).unwrap_or_default();
    let host = parsed.host.unwrap_or_default();
    let port = parsed.port.map(|p| format!(":{p}")).unwrap_or_default();
    url.starts_with(&format!("http://{host}{port}/"))
        || url.starts_with(&format!("https://{host}{port}/"))
}

/// `_wp_kses_restricts_attribute_values( $allowed_attributes )`.
pub fn _wp_kses_restricts_attribute_values(allowed_attributes: &Value) -> bool {
    let Value::Object(m) = allowed_attributes else {
        return false;
    };
    for rules in m.values() {
        match rules {
            Value::Object(r) => {
                for k in r.keys() {
                    let k = k.to_ascii_lowercase();
                    if k != "required" && k != "valueless" {
                        return true;
                    }
                }
            }
            Value::Array(r) => {
                // numeric keys are never 'required'/'valueless'
                if !r.is_empty() {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// `_wp_kses_directive_binds_value_restricted_attribute( $directive_name, $allowed_attributes )`.
pub fn _wp_kses_directive_binds_value_restricted_attribute(
    directive_name: &str,
    allowed_attributes: &Value,
) -> bool {
    let Some(bound) = directive_name.strip_prefix("data-wp-bind--") else {
        return false;
    };
    if !_wp_kses_restricts_attribute_values(allowed_attributes) {
        return false;
    }
    let mut names = vec![bound.to_string()];
    if let Some(i) = bound.find("---") {
        names.push(bound[..i].to_string());
    }
    for attribute_name in names {
        let rules = if let Some(r) = allowed_attributes
            .get(&attribute_name)
            .filter(|v| !v.is_null())
        {
            r.clone()
        } else if attribute_name.starts_with("data-")
            && attribute_name.len() > 5
            && attribute_name[5..]
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
            && is_set(allowed_attributes.get("data-*"))
        {
            allowed_attributes["data-*"].clone()
        } else {
            return true;
        };
        if !rf_core::php::truthy(&rules) || rules.is_array() || rules.is_object() {
            return true;
        }
    }
    false
}

/// `wp_pre_kses_less_than( $content )` (a `pre_kses` filter): escapes `<` that do not
/// start a complete tag.
pub fn wp_pre_kses_less_than(ctx: &Ctx, content: &str) -> String {
    // '%<[^>]*?((?=<)|>|$)%' — lazily up to the next `<` (not consumed), a `>`, or the end.
    let b = content.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let end;
        loop {
            if j >= b.len() {
                end = j;
                break;
            }
            if b[j] == b'<' {
                end = j;
                break;
            }
            if b[j] == b'>' {
                end = j + 1;
                break;
            }
            if j == b.len() - 1 && b[j] == b'\n' {
                // `$` before a final newline
                end = j;
                break;
            }
            j += 1;
        }
        let m = &content[i..end];
        out.push_str(&content[last..i]);
        if m.contains('>') {
            out.push_str(m);
        } else {
            out.push_str(&esc_html(ctx, m));
        }
        last = end;
        i = end;
    }
    out.push_str(&content[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize() {
        assert_eq!(
            wp_kses_normalize_entities("&amp; &foo; &#0065; &#x0041; &#0; &hellip; &AMP;", "html"),
            "&amp; &amp;foo; &#065; &#x41; &amp;#0; &hellip; &amp;AMP;"
        );
        assert_eq!(
            wp_kses_normalize_entities("&nbsp;&apos;&hellip;", "xml"),
            "\u{a0}&apos;…"
        );
    }
    #[test]
    fn bad_protocol() {
        let p = ["http", "https", "mailto"];
        assert_eq!(wp_kses_bad_protocol("javascript:alert(1)", &p), "alert(1)");
        assert_eq!(
            wp_kses_bad_protocol("java&#58script:alert(1)", &p),
            "alert(1)"
        );
        assert_eq!(wp_kses_bad_protocol("http://x", &p), "http://x");
        assert_eq!(wp_kses_bad_protocol("MAILTO:x@y", &p), "mailto:x@y");
        // oracle: wp_kses_bad_protocol("/a?b:c") === "c"; "/?b:c" is kept
        assert_eq!(wp_kses_bad_protocol("/a?b:c", &p), "c");
        assert_eq!(wp_kses_bad_protocol("/?b:c", &p), "/?b:c");
        assert_eq!(wp_kses_bad_protocol("x:y:z", &p), "z");
    }
    #[test]
    fn hair_parse() {
        assert_eq!(
            wp_kses_hair_parse(r#"a="b" c='d' e=f g"#),
            Some(vec![
                r#"a="b" "#.to_string(),
                "c='d' ".into(),
                "e=f ".into(),
                "g".into()
            ])
        );
        assert_eq!(wp_kses_hair_parse(r#"a="b"#), None);
        assert_eq!(
            wp_kses_attr_parse(r#"<a href="[x]" title='y' />"#),
            Some(vec![
                "<a ".to_string(),
                r#"href="[x]" "#.to_string(),
                "title='y'".to_string(),
                " />".to_string()
            ])
        );
    }
}
