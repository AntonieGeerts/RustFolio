//! `core/rss` (wp-includes/blocks/rss.php) and the `fetch_feed()` slot it needs.
//!
//! `fetch_feed()` (SimplePie) belongs to another wave-3 crate (rf-feeds), so it is reached
//! through [`BlocklibQuerySlots::fetch_feed`]. The fallback is a direct
//! `wp_safe_remote_get()` (timeout 10, like `WP_SimplePie_File`) plus a small RSS 2.0 /
//! RSS 1.0 / Atom reader with SimplePie's date ordering, without the transient cache.

use crate::util::{attr, esc_attr, esc_html, esc_url, t, wrapper_with_class};
use rf_blocks::Block;
use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Value};
use std::sync::Arc;

/// One feed entry (the `SimplePie_Item` accessors the block uses).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeedItem {
    /// `get_link()` (empty = none).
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

/// A fetched feed (`SimplePie`): the block only needs the items.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Feed {
    /// `get_items()`, in SimplePie order.
    pub items: Vec<FeedItem>,
}

/// `fetch_feed( $url )`: `Err(message)` = `WP_Error` with that message.
pub type FetchFeedFn = Arc<dyn Fn(&Ctx, &str) -> Result<Feed, String> + Send + Sync>;

/// Boot registry of this crate's pluggable slots (see the crate docs, "Wiring").
#[derive(Default, Clone)]
pub struct BlocklibQuerySlots {
    /// `fetch_feed( $url )` (rf-feeds). Fallback: [`fetch_feed_fallback`].
    pub fetch_feed: Option<FetchFeedFn>,
}

/// The slots, for the integrator: `rf_blocklib_query::slots_mut(&mut b).fetch_feed = Some(..)`.
pub fn slots_mut(b: &mut AppBuilder) -> &mut BlocklibQuerySlots {
    b.registry::<BlocklibQuerySlots>()
}

/// `fetch_feed( $url )` through the slot.
pub fn fetch_feed(ctx: &Ctx, url: &str) -> Result<Feed, String> {
    match ctx.reg::<BlocklibQuerySlots>().and_then(|s| s.fetch_feed.clone()) {
        Some(f) => f(ctx, url),
        None => fetch_feed_fallback(ctx, url),
    }
}

/// `SimplePie::DEFAULT_HTTP_ACCEPT_HEADER`.
const ACCEPT: &str = "application/atom+xml, application/rss+xml, application/rdf+xml;q=0.9, application/xml;q=0.8, text/xml;q=0.8, text/html;q=0.7, unknown/unknown;q=0.1, application/unknown;q=0.1, */*;q=0.1";

/// `SimplePie\Locator::$max_checked_feeds`.
const MAX_CHECKED_FEEDS: usize = 10;

/// A fetched document (`SimplePie\File` as built by `WP_SimplePie_File`).
struct FeedFile {
    status: u16,
    content_type: String,
    body: String,
}

/// `new WP_SimplePie_File( $url )` + `SimplePie\HTTP\FileClient::request()`:
/// `Err(message)` is the `ClientException` message.
fn fetch_file(ctx: &Ctx, url: &str) -> Result<FeedFile, String> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(String::new());
    }
    let args = rf_core::http_api::HttpArgs {
        timeout: Some(10.0),
        redirection: Some(5),
        headers: vec![("Accept".into(), ACCEPT.into())],
        ..Default::default()
    };
    let resp = rf_core::http_api::wp_safe_remote_get(ctx, url, args).map_err(|e| format!("WP HTTP Error: {}", e.get_error_message()))?;
    let content_type = resp.headers.iter().rev().find(|(k, _)| k == "content-type").map(|(_, v)| v.clone()).unwrap_or_default();
    Ok(FeedFile { status: resp.code, content_type, body: String::from_utf8_lossy(&resp.body).into_owned() })
}

/// The status codes SimplePie accepts for remote documents (200, 207–299).
fn status_ok(code: u16) -> bool {
    code == 200 || (code > 206 && code < 300)
}

/// A reduced `SimplePie\Content\Type\Sniffer::get_type()`: the official type, with
/// `text/html` and unknown types sniffed for an RSS / Atom / RDF root element.
fn sniff(file: &FeedFile) -> String {
    let official = file.content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let feed_or_html = || {
        let head: String = file.body.chars().take(512).collect();
        if head.contains("<rss") {
            "application/rss+xml"
        } else if head.contains("<feed") {
            "application/atom+xml"
        } else if head.contains("<rdf:RDF") {
            "application/rdf+xml"
        } else {
            "text/html"
        }
    };
    if official.is_empty() || matches!(official.as_str(), "unknown/unknown" | "application/unknown" | "*/*") {
        return feed_or_html().to_string();
    }
    if official == "text/html" {
        return feed_or_html().to_string();
    }
    official
}

/// `SimplePie\Locator::is_feed( $file, $check_html )`.
fn is_feed(file: &FeedFile, check_html: bool) -> bool {
    let sniffed = sniff(file);
    matches!(
        sniffed.as_str(),
        "application/rss+xml" | "application/rdf+xml" | "text/rdf" | "application/atom+xml" | "text/xml" | "application/xml" | "application/x-rss+xml"
    ) || (check_html && sniffed == "text/html")
}

/// `SimplePie\Misc::absolutize_url()` for the common cases (absolute, scheme-relative,
/// root-relative and path-relative references).
fn absolutize_url(href: &str, base: &str) -> String {
    if href.contains("://") {
        return href.to_string();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("http", base));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if let Some(r) = href.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    if href.starts_with('/') {
        return format!("{scheme}://{authority}{href}");
    }
    let path = rest[authority.len()..].split(['?', '#']).next().unwrap_or("");
    let dir = match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "/",
    };
    format!("{scheme}://{authority}{dir}{href}")
}

/// The authority (`host[:port]`, lower-cased) of an absolute URL.
fn authority_of(url: &str) -> String {
    url.split_once("://").map(|(_, r)| r.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase()).unwrap_or_default()
}

/// `SimplePie\Locator` (one instance per fetch: `checked_feeds` is shared by all steps).
struct Locator<'a> {
    ctx: &'a Ctx,
    base: String,
    checked_feeds: usize,
}

impl Locator<'_> {
    /// Fetch a candidate and keep it when the status is accepted and it is a feed.
    fn try_candidate(&mut self, href: &str, check_html: bool) -> Option<FeedFile> {
        self.checked_feeds += 1;
        fetch_file(self.ctx, href).ok().filter(|f| status_ok(f.status) && is_feed(f, check_html))
    }

    /// `SimplePie\Locator::autodiscovery()`: `<link>`, then `<a>`, then `<area>` elements whose
    /// `rel` contains `feed`, or `alternate` (not `stylesheet`) with a feed or HTML type.
    fn autodiscovery(&mut self, html: &str) -> Option<FeedFile> {
        let mut done: Vec<String> = Vec::new();
        for tag in ["link", "a", "area"] {
            let mut p = rf_html::TagProcessor::new(html.to_string());
            while p.next_tag(tag) {
                if self.checked_feeds == MAX_CHECKED_FEEDS {
                    break;
                }
                let (Some(href), Some(rel)) = (p.get_attribute_str("href"), p.get_attribute_str("rel")) else { continue };
                let rel: Vec<String> = rel.to_ascii_lowercase().split_ascii_whitespace().map(String::from).collect();
                let href = absolutize_url(href.trim(), &self.base);
                let type_ok = p
                    .get_attribute_str("type")
                    .map(|t| t.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
                    .is_some_and(|t| matches!(t.as_str(), "text/html" | "application/rss+xml" | "application/atom+xml"));
                let candidate = (!done.contains(&href) && rel.iter().any(|r| r == "feed"))
                    || (rel.iter().any(|r| r == "alternate") && !rel.iter().any(|r| r == "stylesheet") && type_ok);
                if candidate && let Some(f) = self.try_candidate(&href, true) {
                    return Some(f);
                }
                done.push(href);
            }
        }
        None
    }

    /// `SimplePie\Locator::get_links()`: the `<a href>` targets on this host and elsewhere.
    fn get_links(&self, html: &str) -> (Vec<String>, Vec<String>) {
        let current = authority_of(&self.base);
        let (mut local, mut elsewhere): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        let mut p = rf_html::TagProcessor::new(html.to_string());
        while p.next_tag("a") {
            let Some(href) = p.get_attribute_str("href") else { continue };
            let href = href.trim().to_string();
            let scheme = href.split_once(':').map(|(s, _)| s).filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
            if scheme.is_some_and(|s| !matches!(s.to_ascii_lowercase().as_str(), "http" | "https" | "feed")) {
                continue;
            }
            let authority = if href.contains("://") || href.starts_with("//") { authority_of(&absolutize_url(&href, &self.base)) } else { String::new() };
            let abs = absolutize_url(&href, &self.base);
            let list = if authority.is_empty() || authority == current { &mut local } else { &mut elsewhere };
            if !list.contains(&abs) {
                list.push(abs);
            }
        }
        (local, elsewhere)
    }

    /// `SimplePie\Locator::extension()`: links ending in `.rss`, `.rdf`, `.atom` or `.xml`.
    fn extension(&mut self, links: &mut Vec<String>) -> Option<FeedFile> {
        let mut i = 0;
        while i < links.len() {
            if self.checked_feeds == MAX_CHECKED_FEEDS {
                break;
            }
            let ext = links[i].rfind('.').map(|p| links[i][p..].to_ascii_lowercase());
            if ext.is_some_and(|e| matches!(e.as_str(), ".rss" | ".rdf" | ".atom" | ".xml")) {
                let href = links.remove(i);
                if let Some(f) = self.try_candidate(&href, false) {
                    return Some(f);
                }
            } else {
                i += 1;
            }
        }
        None
    }

    /// `SimplePie\Locator::body()`: links mentioning feed, rss, rdf, atom or xml.
    fn body(&mut self, links: &mut Vec<String>) -> Option<FeedFile> {
        static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i-u)(feed|rss|rdf|atom|xml)").unwrap());
        let mut i = 0;
        while i < links.len() {
            if self.checked_feeds == MAX_CHECKED_FEEDS {
                break;
            }
            if RE.is_match(&links[i]) {
                let href = links.remove(i);
                if let Some(f) = self.try_candidate(&href, false) {
                    return Some(f);
                }
            } else {
                i += 1;
            }
        }
        None
    }

    /// `SimplePie\Locator::find()` for an HTML page (`LOCATOR_ALL`).
    fn find(&mut self, html: &str) -> Option<FeedFile> {
        if let Some(f) = self.autodiscovery(html) {
            return Some(f);
        }
        let (mut local, mut elsewhere) = self.get_links(html);
        if local.is_empty() && elsewhere.is_empty() {
            return None;
        }
        self.extension(&mut local)
            .or_else(|| self.body(&mut local))
            .or_else(|| self.extension(&mut elsewhere))
            .or_else(|| self.body(&mut elsewhere))
    }
}

/// `SimplePie\Misc::fix_protocol( $url, 1 )` for the common cases: other schemes become
/// `http`, scheme-less references get `http://`.
pub fn fix_protocol(url: &str) -> String {
    let url = url.trim();
    if let Some((scheme, rest)) = url.split_once("://") {
        if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
            return url.to_string();
        }
        return format!("http://{rest}");
    }
    if url.is_empty() {
        return String::new();
    }
    format!("http://{url}")
}

/// The fallback `fetch_feed()`: SimplePie's fetch / locate / parse steps without its cache
/// and sanitizer — one `wp_safe_remote_get()` (`WP_SimplePie_File`), the status check,
/// `<link>`/`<a>`/`<area>` autodiscovery for HTML pages and [`parse_feed`], with
/// SimplePie's error messages.
pub fn fetch_feed_fallback(ctx: &Ctx, url: &str) -> Result<Feed, String> {
    let url = fix_protocol(url);
    let url = url.as_str();
    let file = fetch_file(ctx, url)?;
    if !status_ok(file.status) {
        return Err(format!("Retrieved unsupported status code \"{}\"", file.status));
    }
    let file = if is_feed(&file, false) {
        file
    } else {
        let found = if sniff(&file) == "text/html" { Locator { ctx, base: url.to_string(), checked_feeds: 0 }.find(&file.body) } else { None };
        match found {
            Some(f) => f,
            None => {
                return Err(format!(
                    "A feed could not be found at `{url}`; the status code is `{}` and content-type is `{}`",
                    file.status, file.content_type
                ));
            }
        }
    };
    if file.body.is_empty() || file.body == "0" {
        return Err(format!("A feed could not be found at `{url}`. Empty body."));
    }
    match parse_feed(&file.body) {
        Ok(feed) => Ok(feed),
        Err(FeedParseError::NotAFeed) => {
            Err(format!("A feed could not be found at `{url}`. This does not appear to be a valid RSS or Atom feed."))
        }
        Err(FeedParseError::Invalid { message, line, column }) => {
            Err(format!("{url} is invalid XML, likely due to invalid characters. XML error: {message} at line {line}, column {column}"))
        }
    }
}

/// Why [`parse_feed`] failed.
#[derive(Debug, Clone, PartialEq)]
pub enum FeedParseError {
    /// Not well-formed XML (expat-like message and the 1-based position of the error).
    Invalid { message: String, line: usize, column: usize },
    /// Well-formed XML, but not an RSS, RDF or Atom document.
    NotAFeed,
}

fn link_href(e: &quick_xml::events::BytesStart<'_>) -> Option<String> {
    let mut href = None;
    let mut rel = None;
    for a in e.attributes().flatten() {
        match a.key.local_name().as_ref() {
            b"href" => href = Some(a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default()),
            b"rel" => rel = Some(String::from_utf8_lossy(&a.value).to_string()),
            _ => {}
        }
    }
    href.filter(|_| rel.as_deref().is_none_or(|r| r == "alternate"))
}

/// Line / column (1-based line, 0-based column like expat) of byte offset `pos` in `xml`.
fn position(xml: &str, pos: usize) -> (usize, usize) {
    let before = &xml.as_bytes()[..pos.min(xml.len())];
    let line = before.iter().filter(|b| **b == b'\n').count() + 1;
    let column = before.iter().rev().take_while(|b| **b != b'\n').count();
    (line, column)
}

/// Parse an RSS 2.0 / RSS 1.0 (RDF) / Atom document. Items are ordered newest first when
/// every item has a date (SimplePie's `enable_order_by_date`).
pub fn parse_feed(xml: &str) -> Result<Feed, FeedParseError> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut feed = Feed::default();
    let mut stack: Vec<String> = Vec::new();
    let mut item: Option<FeedItem> = None;
    let mut text = String::new();
    let mut root: Option<String> = None;
    let mut author_name = String::new();
    let invalid = |reader: &quick_xml::Reader<&[u8]>, message: &str| {
        let (line, column) = position(xml, reader.error_position() as usize);
        FeedParseError::Invalid { message: message.to_string(), line, column }
    };
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                root.get_or_insert_with(|| name.clone());
                if matches!(name.as_str(), "item" | "entry") {
                    item = Some(FeedItem::default());
                }
                if name == "link"
                    && let Some(href) = link_href(&e)
                    && let Some(it) = item.as_mut()
                    && it.link.is_empty()
                {
                    it.link = href;
                }
                stack.push(name);
                text.clear();
            }
            Ok(Event::Empty(e)) => {
                root.get_or_insert_with(|| String::from_utf8_lossy(e.local_name().as_ref()).to_string());
                if e.local_name().as_ref() == b"link"
                    && let Some(href) = link_href(&e)
                    && let Some(it) = item.as_mut()
                    && it.link.is_empty()
                {
                    it.link = href;
                }
            }
            Ok(Event::Text(tx)) => text.push_str(&tx.decode().map(|v| v.to_string()).unwrap_or_default()),
            Ok(Event::CData(c)) => text.push_str(&String::from_utf8_lossy(&c)),
            Ok(Event::GeneralRef(r)) => {
                let name = String::from_utf8_lossy(&r).to_string();
                let decoded = match name.as_str() {
                    "lt" => "<".to_string(),
                    "gt" => ">".to_string(),
                    "amp" => "&".to_string(),
                    "quot" => "\"".to_string(),
                    "apos" => "'".to_string(),
                    _ => rf_formatting::entities::html_entity_decode(&format!("&{name};")),
                };
                text.push_str(&decoded);
            }
            Ok(Event::End(_)) => {
                let name = stack.pop().unwrap_or_default();
                let parent = stack.last().cloned().unwrap_or_default();
                let value = text.trim().to_string();
                if let Some(it) = item.as_mut() {
                    let in_item = parent == "item" || parent == "entry";
                    match name.as_str() {
                        "title" if in_item => it.title = value,
                        "link" if in_item && it.link.is_empty() && !value.is_empty() => it.link = value,
                        "guid" if in_item && it.link.is_empty() && value.starts_with("http") => it.link = value,
                        "description" | "summary" | "encoded" | "content" if in_item && it.description.is_empty() => {
                            it.description = value
                        }
                        "pubDate" | "date" | "published" | "updated" if in_item && it.date.is_none() => {
                            it.date = rf_l10n::timelib::strtotime(&value, 0)
                        }
                        "creator" if in_item && it.author.is_none() => it.author = Some(value),
                        "name" if parent == "author" => author_name = value,
                        "author" if parent == "entry" && it.author.is_none() => it.author = Some(std::mem::take(&mut author_name)),
                        "item" | "entry" => {
                            if let Some(done) = item.take() {
                                feed.items.push(done);
                            }
                        }
                        _ => {}
                    }
                }
                text.clear();
            }
            Ok(Event::Eof) => break,
            Err(quick_xml::Error::IllFormed(quick_xml::errors::IllFormedError::MismatchedEndTag { .. })) => {
                return Err(invalid(&reader, "Mismatched tag"));
            }
            Err(_) => return Err(invalid(&reader, "Not well-formed (invalid token)")),
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(invalid(&reader, "No closing tag"));
    }
    match root.as_deref() {
        None => return Err(invalid(&reader, "Not well-formed (invalid token)")),
        Some("rss" | "feed" | "RDF") => {}
        Some(_) => return Err(FeedParseError::NotAFeed),
    }
    if feed.items.len() > 1 && feed.items.iter().all(|i| i.date.is_some_and(|d| d != 0)) {
        feed.items.sort_by_key(|i| std::cmp::Reverse(i.date));
    }
    Ok(feed)
}

/// `render_block_core_rss( $attributes )`.
pub fn render_block_core_rss(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let feed_url = to_php_string(attr(attributes, &["feedURL"]).unwrap_or(&Value::Null));
    let unslashed = rf_core::util::untrailingslashit(&feed_url);
    if unslashed == rf_core::links::site_url(ctx, "") || unslashed == rf_core::links::home_url(ctx, "") {
        return format!(
            "<div class=\"components-placeholder\"><div class=\"notice notice-error\">{}</div></div>",
            t(ctx, "Adding an RSS feed to this site’s homepage is not supported, as it could lead to a loop that slows down your site. Try using another block, like the <strong>Latest Posts</strong> block, to list posts from the site.")
        );
    }
    let rss = match fetch_feed(ctx, &feed_url) {
        Ok(f) => f,
        Err(msg) => {
            return format!(
                "<div class=\"components-placeholder\"><div class=\"notice notice-error\"><strong>{}</strong> {}</div></div>",
                t(ctx, "RSS Error:"),
                esc_html(ctx, &msg)
            );
        }
    };
    if rss.items.is_empty() {
        return format!(
            "<div class=\"components-placeholder\"><div class=\"notice notice-error\">{}</div></div>",
            t(ctx, "An error has occurred, which probably means the feed is down. Try again later.")
        );
    }
    let flag = |k: &str| attr(attributes, &[k]).is_some_and(truthy);
    // `get_items( 0, $max )`: 0 = all.
    let max = attr(attributes, &["itemsToShow"]).map(rf_core::php::value_intval).unwrap_or(0);
    let take = if max <= 0 { rss.items.len() } else { max as usize };
    let open_in_new_tab = flag("openInNewTab");
    let rel = match attr(attributes, &["rel"]).filter(|v| truthy(v)) {
        Some(r) => crate::util::php_trim(&to_php_string(r)).to_string(),
        None => String::new(),
    };
    let mut link_attributes = String::new();
    if open_in_new_tab {
        link_attributes.push_str(" target=\"_blank\"");
    }
    if !rel.is_empty() {
        link_attributes.push_str(&format!(" rel=\"{}\"", esc_attr(ctx, &rel)));
    }
    let mut list_items = String::new();
    for item in rss.items.iter().take(take) {
        let mut title = esc_html(
            ctx,
            crate::util::php_trim(&rf_formatting::phpfn::strip_tags(&rf_formatting::entities::html_entity_decode(&item.title))),
        );
        if title.is_empty() || title == "0" {
            title = t(ctx, "(no title)");
        }
        let link = esc_url(ctx, &item.link);
        if !link.is_empty() {
            title = format!("<a href='{link}'{link_attributes}>{title}</a>");
        }
        let title = format!("<div class='wp-block-rss__item-title'>{title}</div>");

        let mut date_markup = String::new();
        if flag("displayDate")
            && let Some(ts) = item.date.filter(|d| *d != 0)
        {
            let gmt_offset = rf_core::php::floatval(&rf_core::options::get_option_str(ctx, "gmt_offset"));
            let ts = ts + (gmt_offset * 3600.0) as i64;
            let date_format = rf_core::options::get_option_str(ctx, "date_format");
            date_markup = format!(
                "<time datetime=\"{}\" class=\"wp-block-rss__item-publish-date\">{}</time> ",
                esc_attr(ctx, &rf_l10n::date::date_i18n(ctx, "c", Some(ts), false)),
                esc_html(ctx, &rf_l10n::date::date_i18n(ctx, &date_format, Some(ts), false))
            );
        }

        let mut author = String::new();
        if flag("displayAuthor")
            && let Some(name) = item.author.as_ref().filter(|n| !n.is_empty() && n.as_str() != "0")
        {
            author = format!(
                "<span class=\"wp-block-rss__item-author\">{}</span>",
                rf_core::util::sprintf(&t(ctx, "by %s"), &[&esc_html(
                    ctx,
                    &rf_formatting::phpfn::strip_tags(name)
                )])
            );
        }

        let mut excerpt = String::new();
        if flag("displayExcerpt") && !item.description.is_empty() && item.description != "0" {
            let decoded = rf_formatting::entities::html_entity_decode(&item.description);
            let len = attr(attributes, &["excerptLength"]).map(rf_core::php::value_intval).unwrap_or(55);
            let mut e = esc_attr(ctx, &rf_formatting::text::wp_trim_words(ctx, &decoded, len, Some(" [&hellip;]")));
            if let Some(stripped) = e.strip_suffix("[...]") {
                e = format!("{stripped}[&hellip;]");
            }
            excerpt = format!("<div class=\"wp-block-rss__item-excerpt\">{}</div>", esc_html(ctx, &e));
        }
        list_items.push_str(&format!("<li class='wp-block-rss__item'>{title}{date_markup}{author}{excerpt}</li>"));
    }

    let mut classnames: Vec<String> = Vec::new();
    let is_grid = attr(attributes, &["blockLayout"]).is_some_and(|v| v.as_str() == Some("grid"));
    if is_grid {
        classnames.push("is-grid".into());
    }
    if let Some(cols) = attr(attributes, &["columns"])
        && is_grid
    {
        classnames.push(format!("columns-{}", to_php_string(cols)));
    }
    if flag("displayDate") {
        classnames.push("has-dates".into());
    }
    if flag("displayAuthor") {
        classnames.push("has-authors".into());
    }
    if flag("displayExcerpt") {
        classnames.push("has-excerpts".into());
    }
    let wrapper_attributes = wrapper_with_class(ctx, &classnames.join(" "));
    format!("<ul {wrapper_attributes}>{list_items}</ul>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss2_and_orders_by_date() {
        let xml = r#"<?xml version="1.0"?><rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/"><channel><title>T</title>
<item><title>Old &amp; gold</title><link>http://e.x/1</link><pubDate>Mon, 01 Jan 2024 10:00:00 +0000</pubDate><dc:creator>Ann</dc:creator><description><![CDATA[<p>Hello world</p>]]></description></item>
<item><title>New</title><link>http://e.x/2</link><pubDate>Tue, 02 Jan 2024 10:00:00 +0000</pubDate></item>
</channel></rss>"#;
        let f = parse_feed(xml).expect("feed");
        assert_eq!(f.items.len(), 2);
        assert_eq!(f.items[0].title, "New");
        assert_eq!(f.items[1].title, "Old & gold");
        assert_eq!(f.items[1].author.as_deref(), Some("Ann"));
        assert_eq!(f.items[1].description, "<p>Hello world</p>");
        assert_eq!(f.items[1].date, Some(1704103200));
    }

    #[test]
    fn parses_atom() {
        let xml = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>A</title><entry><title>E1</title><link rel="alternate" href="http://e.x/a"/><author><name>Bob</name></author><updated>2024-01-01T00:00:00Z</updated><summary>S</summary></entry></feed>"#;
        let f = parse_feed(xml).expect("feed");
        assert_eq!(f.items[0].link, "http://e.x/a");
        assert_eq!(f.items[0].author.as_deref(), Some("Bob"));
        assert_eq!(f.items[0].description, "S");
    }

    #[test]
    fn rejects_non_xml() {
        assert!(matches!(parse_feed(""), Err(FeedParseError::Invalid { .. })));
        assert_eq!(parse_feed("<?xml version=\"1.0\"?><foo><bar/></foo>"), Err(FeedParseError::NotAFeed));
        assert!(matches!(parse_feed("<rss><channel><item><title>x</item></rss>"), Err(FeedParseError::Invalid { ref message, .. }) if message == "Mismatched tag"));
        assert_eq!(absolutize_url("/feed/", "http://e.x/a/b?c"), "http://e.x/feed/");
        assert_eq!(absolutize_url("rss.xml", "http://e.x/a/b?c"), "http://e.x/a/rss.xml");
        assert_eq!(absolutize_url("//cdn.x/f", "https://e.x/"), "https://cdn.x/f");
    }
}
