//! Pluggable integration points ([`WidgetsSlots`]) for things other wave-3 crates own,
//! each with a WordPress-plain fallback:
//!
//! * `fetch_feed` — `fetch_feed( $url )` (SimplePie, rf-feeds). Fallback: a direct
//!   `wp_safe_remote_get()` + a small RSS 2.0 / RSS 1.0 / Atom reader (no transient cache).
//!   Errors are `WP HTTP Error: …` like `WP_SimplePie_File`.
//! * `is_customize_preview` — `is_customize_preview()` / `WP_Widget::is_preview()`.
//!   Fallback: rf-theme's slot (false without a Customizer).
//! * `wp_enqueue_editor` — `wp_enqueue_editor()` (`_WP_Editors`, admin). Fallback: no-op.
//! * `wp_enqueue_code_editor` — `wp_enqueue_code_editor( $args )` (CodeMirror settings or
//!   `false`). Fallback: `false`.
//! * `customize_manager` — whether `$wp_customize instanceof WP_Customize_Manager`
//!   (Nav Menu widget form). Fallback: false.

use rf_core::{AppBuilder, Ctx};
use std::sync::Arc;

/// One feed entry (the `SimplePie_Item` accessors the RSS widget uses). Strings are what
/// SimplePie returns: text constructs and IRIs HTML-escaped, HTML constructs as HTML.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeedItem {
    /// `get_link()`.
    pub link: String,
    /// `get_title()`.
    pub title: String,
    /// `get_description()`.
    pub description: String,
    /// `get_date( 'U' )`.
    pub date: Option<i64>,
    /// `get_author()->get_name()` (`None` = no author object).
    pub author: Option<String>,
}

/// A fetched feed (the `SimplePie` accessors the RSS widget uses; strings as in
/// [`FeedItem`]). Items are in `get_items()` order (newest first, undated first).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Feed {
    /// `get_title()`.
    pub title: String,
    /// `get_description()`.
    pub description: String,
    /// `get_permalink()`.
    pub permalink: String,
    /// `get_items()`.
    pub items: Vec<FeedItem>,
}

/// `fetch_feed( $url )`: `Err(message)` = `WP_Error`.
pub type FetchFeedFn = Arc<dyn Fn(&Ctx, &str) -> Result<Feed, String> + Send + Sync>;
/// A boolean request fact.
pub type CtxBoolFn = Arc<dyn Fn(&Ctx) -> bool + Send + Sync>;

/// A request action.
pub type CtxFn = Arc<dyn Fn(&Ctx) + Send + Sync>;
/// `wp_enqueue_code_editor( $args )`.
pub type CodeEditorFn = Arc<dyn Fn(&Ctx, &rf_core::Value) -> rf_core::Value + Send + Sync>;

/// Boot registry of the widget crate's slots (all optional).
#[derive(Default, Clone)]
pub struct WidgetsSlots {
    pub fetch_feed: Option<FetchFeedFn>,
    pub is_customize_preview: Option<CtxBoolFn>,
    pub customize_manager: Option<CtxBoolFn>,
    pub wp_enqueue_editor: Option<CtxFn>,
    pub wp_enqueue_code_editor: Option<CodeEditorFn>,
}

/// `wp_enqueue_editor()`.
pub fn wp_enqueue_editor(ctx: &Ctx) {
    if let Some(f) = slots(ctx).and_then(|s| s.wp_enqueue_editor.clone()) {
        f(ctx);
    }
}

/// `wp_enqueue_code_editor( $args )` (`false` without an integration).
pub fn wp_enqueue_code_editor(ctx: &Ctx, args: &rf_core::Value) -> rf_core::Value {
    match slots(ctx).and_then(|s| s.wp_enqueue_code_editor.clone()) {
        Some(f) => f(ctx, args),
        None => rf_core::Value::Bool(false),
    }
}

/// The slots, for the integrator: `rf_widgets::slots::slots_mut(&mut b).fetch_feed = Some(..)`.
pub fn slots_mut(b: &mut AppBuilder) -> &mut WidgetsSlots {
    b.registry::<WidgetsSlots>()
}

fn slots(ctx: &Ctx) -> Option<&WidgetsSlots> {
    ctx.reg::<WidgetsSlots>()
}

/// `is_customize_preview()`.
pub fn is_customize_preview(ctx: &Ctx) -> bool {
    match slots(ctx).and_then(|s| s.is_customize_preview.clone()) {
        Some(f) => f(ctx),
        None => rf_theme::slots::is_customize_preview(ctx),
    }
}

/// `$wp_customize instanceof WP_Customize_Manager`.
pub fn customize_manager_loaded(ctx: &Ctx) -> bool {
    match slots(ctx).and_then(|s| s.customize_manager.clone()) {
        Some(f) => f(ctx),
        None => false,
    }
}

/// `fetch_feed( $url )`.
pub fn fetch_feed(ctx: &Ctx, url: &str) -> Result<Feed, String> {
    match slots(ctx).and_then(|s| s.fetch_feed.clone()) {
        Some(f) => f(ctx, url),
        None => fetch_feed_fallback(ctx, url),
    }
}

/// The fallback `fetch_feed()`: one `wp_safe_remote_get()` and [`parse_feed`].
pub fn fetch_feed_fallback(ctx: &Ctx, url: &str) -> Result<Feed, String> {
    let args = rf_core::http_api::HttpArgs { timeout: Some(10.0), ..Default::default() };
    let resp = rf_core::http_api::wp_safe_remote_get(ctx, url, args).map_err(|e| format!("WP HTTP Error: {}", e.get_error_message()))?;
    if !(200..300).contains(&resp.code) {
        return Err(format!("WP HTTP Error: {}", resp.message));
    }
    let body = String::from_utf8_lossy(&resp.body).into_owned();
    // SimplePie's message; the libxml error detail after "XML error:" is not reproduced.
    parse_feed(&body).ok_or_else(|| format!("{url} is invalid XML, likely due to invalid characters. XML error: Syntax error at line 1, column 0"))
}

/// Parse an RSS 2.0 / RSS 1.0 (RDF) / Atom document (fallback for SimplePie).
pub fn parse_feed(xml: &str) -> Option<Feed> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut feed = Feed::default();
    let mut stack: Vec<String> = Vec::new();
    let mut item: Option<FeedItem> = None;
    let mut text = String::new();
    let mut seen_root = false;
    let mut author_name = String::new();
    // Per item: whether its description is an Atom text construct (escaped by SimplePie).
    let mut atom_text_types: Vec<bool> = Vec::new();
    let mut entry_text_type = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if !seen_root && !matches!(name.as_str(), "rss" | "feed" | "RDF") {
                    return None;
                }
                seen_root = true;
                if matches!(name.as_str(), "item" | "entry") {
                    item = Some(FeedItem::default());
                }
                if item.as_ref().is_some_and(|i| i.description.is_empty()) && matches!(name.as_str(), "summary" | "content") && stack.last().is_some_and(|p| p == "entry") {
                    let ty = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == b"type").map(|a| String::from_utf8_lossy(&a.value).to_string());
                    entry_text_type = ty.as_deref().is_none_or(|t| t == "text");
                }
                if name == "link" {
                    let href = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == b"href").map(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default());
                    let rel = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == b"rel").map(|a| String::from_utf8_lossy(&a.value).to_string());
                    if let Some(href) = href
                        && rel.as_deref().is_none_or(|r| r == "alternate")
                    {
                        set_link(&mut feed, &mut item, href);
                    }
                }
                stack.push(name);
                text.clear();
            }
            Ok(Event::Empty(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                if name == "link" {
                    let href = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == b"href").map(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default());
                    let rel = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == b"rel").map(|a| String::from_utf8_lossy(&a.value).to_string());
                    if let Some(href) = href
                        && rel.as_deref().is_none_or(|r| r == "alternate")
                    {
                        set_link(&mut feed, &mut item, href);
                    }
                }
            }
            Ok(Event::Text(t)) => {
                text.push_str(&t.decode().map(|v| v.to_string()).unwrap_or_default());
            }
            Ok(Event::CData(t)) => {
                text.push_str(&String::from_utf8_lossy(&t));
            }
            Ok(Event::GeneralRef(r)) => {
                let name = String::from_utf8_lossy(&r).to_string();
                text.push_str(&rf_formatting::entities::html_entity_decode(&format!("&{name};")));
            }
            Ok(Event::End(_)) => {
                let name = stack.pop().unwrap_or_default();
                let parent = stack.last().cloned().unwrap_or_default();
                let value = text.trim().to_string();
                if let Some(it) = item.as_mut() {
                    match name.as_str() {
                        "title" if parent == "item" || parent == "entry" => it.title = value,
                        "link" if (parent == "item" || parent == "entry") && it.link.is_empty() && !value.is_empty() => it.link = value,
                        "description" | "summary" | "encoded" if it.description.is_empty() => it.description = text.clone(),
                        "content" if it.description.is_empty() => it.description = text.clone(),
                        "pubDate" | "date" | "published" | "updated" if it.date.is_none() => it.date = rf_l10n::strtotime(&value, 0),
                        "creator" | "author" if parent == "item" && it.author.is_none() => it.author = Some(value),
                        "name" if parent == "author" => author_name = value,
                        "author" if parent == "entry" => it.author = Some(std::mem::take(&mut author_name)),
                        "item" | "entry" => {
                            if let Some(done) = item.take() {
                                feed.items.push(done);
                                atom_text_types.push(name == "entry" && std::mem::take(&mut entry_text_type));
                            }
                        }
                        _ => {}
                    }
                } else {
                    match name.as_str() {
                        "title" if matches!(parent.as_str(), "channel" | "feed") => feed.title = value,
                        "link" if matches!(parent.as_str(), "channel") && feed.permalink.is_empty() => feed.permalink = value,
                        "description" | "subtitle" if matches!(parent.as_str(), "channel" | "feed") => feed.description = value,
                        _ => {}
                    }
                }
                text.clear();
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    if !seen_root {
        return None;
    }
    simplepie_finish(&mut feed, &atom_text_types);
    Some(feed)
}

/// `htmlspecialchars( $s, ENT_COMPAT, 'UTF-8' )`.
fn htmlspecialchars(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// SimplePie's `CONSTRUCT_MAYBE_HTML`: HTML when the text contains an entity or a closing
/// tag, else text (escaped).
fn maybe_html(s: &str) -> String {
    static RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"&(#(x[0-9a-fA-F]+|[0-9]+)|[a-zA-Z0-9]+)|</[A-Za-z][^\t\n\x0B\x0C\r />]*[^>]*>").expect("valid regex"));
    if RE.is_match(s) { s.to_string() } else { htmlspecialchars(s) }
}

/// What SimplePie's accessors return: text constructs HTML-escaped, IRIs escaped, items
/// ordered by date (newest first, undated items first: `SimplePie::sort_items`).
fn simplepie_finish(feed: &mut Feed, atom_text: &[bool]) {
    feed.title = maybe_html(&feed.title);
    feed.description = maybe_html(&feed.description);
    feed.permalink = htmlspecialchars(&feed.permalink);
    for (i, it) in feed.items.iter_mut().enumerate() {
        it.title = maybe_html(&it.title);
        it.link = htmlspecialchars(&it.link);
        it.author = it.author.as_deref().map(htmlspecialchars);
        if atom_text.get(i).copied().unwrap_or(false) {
            it.description = htmlspecialchars(&it.description);
        }
    }
    feed.items.sort_by(|a, b| match (a.date.filter(|d| *d != 0), b.date.filter(|d| *d != 0)) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

fn set_link(feed: &mut Feed, item: &mut Option<FeedItem>, href: String) {
    match item {
        Some(it) => {
            if it.link.is_empty() {
                it.link = href;
            }
        }
        None => {
            if feed.permalink.is_empty() {
                feed.permalink = href;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rss2_like_simplepie() {
        let xml = "<rss version=\"2.0\"><channel><title>A &amp; B</title><link>https://x.test/?a=1&amp;b=2</link><item><title>Old</title><pubDate>Mon, 02 Mar 2026 10:00:00 +0000</pubDate></item><item><title>New &lt;3</title><pubDate>Tue, 03 Mar 2026 10:00:00 +0000</pubDate></item><item><title>Undated</title></item></channel></rss>";
        let f = parse_feed(xml).expect("feed");
        assert_eq!(f.title, "A &amp; B");
        assert_eq!(f.permalink, "https://x.test/?a=1&amp;b=2");
        let titles: Vec<&str> = f.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["Undated", "New &lt;3", "Old"]);
    }

    #[test]
    fn rejects_non_feeds() {
        assert!(parse_feed("<html><body>x</body></html>").is_none());
        assert!(parse_feed("not xml at all").is_none());
    }

    #[test]
    fn maybe_html_detection() {
        assert_eq!(maybe_html("a & b"), "a &amp; b");
        assert_eq!(maybe_html("a &amp; b"), "a &amp; b");
        assert_eq!(maybe_html("<b>x</b>"), "<b>x</b>");
        assert_eq!(maybe_html("1 < 2"), "1 &lt; 2");
    }
}
