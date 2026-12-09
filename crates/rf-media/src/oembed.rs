//! `WP_oEmbed` (wp-includes/class-wp-oembed.php): the provider list, discovery, fetching
//! (via rf-core's `wp_safe_remote_get()`, so `WP_HTTP_BLOCK_EXTERNAL` and unsafe hosts fail as in PHP),
//! JSON/XML parsing and `data2html()` / `_strip_newlines()`.
//!
//! The per-request instance (`_wp_oembed_get_object()`) is built lazily from the default
//! providers, providers added at boot with [`wp_oembed_add_provider_early`] /
//! removed with [`wp_oembed_remove_provider_early`], and the `oembed_providers` filter.

use crate::php;
use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};

/// Default providers: match mask → (endpoint, is_regex).
pub const DEFAULT_PROVIDERS: &[(&str, &str)] = &[
    ("#https?://((m|www)\\.)?youtube\\.com/watch.*#i", "https://www.youtube.com/oembed"),
    ("#https?://((m|www)\\.)?youtube\\.com/playlist.*#i", "https://www.youtube.com/oembed"),
    ("#https?://((m|www)\\.)?youtube\\.com/shorts/*#i", "https://www.youtube.com/oembed"),
    ("#https?://((m|www)\\.)?youtube\\.com/live/*#i", "https://www.youtube.com/oembed"),
    ("#https?://youtu\\.be/.*#i", "https://www.youtube.com/oembed"),
    ("#https?://(.+\\.)?vimeo\\.com/.*#i", "https://vimeo.com/api/oembed.{format}"),
    ("#https?://(www\\.)?dailymotion\\.com/.*#i", "https://www.dailymotion.com/services/oembed"),
    ("#https?://dai\\.ly/.*#i", "https://www.dailymotion.com/services/oembed"),
    ("#https?://(www\\.)?flickr\\.com/.*#i", "https://www.flickr.com/services/oembed/"),
    ("#https?://flic\\.kr/.*#i", "https://www.flickr.com/services/oembed/"),
    ("#https?://(.+\\.)?smugmug\\.com/.*#i", "https://api.smugmug.com/services/oembed/"),
    ("#https?://(www\\.)?scribd\\.com/(doc|document)/.*#i", "https://www.scribd.com/services/oembed"),
    ("#https?://wordpress\\.tv/.*#i", "https://wordpress.tv/oembed/"),
    ("#https?://(.+\\.)?crowdsignal\\.net/.*#i", "https://api.crowdsignal.com/oembed"),
    ("#https?://(.+\\.)?polldaddy\\.com/.*#i", "https://api.crowdsignal.com/oembed"),
    ("#https?://poll\\.fm/.*#i", "https://api.crowdsignal.com/oembed"),
    ("#https?://(.+\\.)?survey\\.fm/.*#i", "https://api.crowdsignal.com/oembed"),
    ("#https?://(www\\.)?twitter\\.com/\\w{1,15}/status(es)?/.*#i", "https://publish.twitter.com/oembed"),
    ("#https?://(www\\.)?twitter\\.com/\\w{1,15}$#i", "https://publish.twitter.com/oembed"),
    ("#https?://(www\\.)?twitter\\.com/\\w{1,15}/likes$#i", "https://publish.twitter.com/oembed"),
    ("#https?://(www\\.)?twitter\\.com/\\w{1,15}/lists/.*#i", "https://publish.twitter.com/oembed"),
    ("#https?://(www\\.)?twitter\\.com/\\w{1,15}/timelines/.*#i", "https://publish.twitter.com/oembed"),
    ("#https?://(www\\.)?twitter\\.com/i/moments/.*#i", "https://publish.twitter.com/oembed"),
    ("#https?://(www\\.)?soundcloud\\.com/.*#i", "https://soundcloud.com/oembed"),
    ("#https?://(open|play)\\.spotify\\.com/.*#i", "https://embed.spotify.com/oembed/"),
    ("#https?://(www\\.)?issuu\\.com/.+/docs/.+#i", "https://issuu.com/oembed_wp"),
    ("#https?://(www\\.)?mixcloud\\.com/.*#i", "https://app.mixcloud.com/oembed/"),
    ("#https?://(www\\.|embed\\.)?ted\\.com/talks/.*#i", "https://www.ted.com/services/v1/oembed.{format}"),
    ("#https?://(www\\.)?(animoto|video214)\\.com/play/.*#i", "https://animoto.com/oembeds/create"),
    ("#https?://(.+)\\.tumblr\\.com/.*#i", "https://www.tumblr.com/oembed/1.0"),
    ("#https?://(www\\.)?kickstarter\\.com/projects/.*#i", "https://www.kickstarter.com/services/oembed"),
    ("#https?://kck\\.st/.*#i", "https://www.kickstarter.com/services/oembed"),
    ("#https?://cloudup\\.com/.*#i", "https://cloudup.com/oembed"),
    ("#https?://((legacy|www)\\.)?reverbnation\\.com/.*#i", "https://legacy.reverbnation.com/oembed"),
    ("#https?://videopress\\.com/v/.*#", "https://public-api.wordpress.com/oembed/?for={host}"),
    ("#https?://(www\\.)?reddit\\.com/r/[^/]+/comments/.*#i", "https://www.reddit.com/oembed"),
    ("#https?://(www\\.)?speakerdeck\\.com/.*#i", "https://speakerdeck.com/oembed.{format}"),
    ("#https?://([a-z0-9-]+\\.)?amazon\\.(com|com\\.mx|com\\.br|ca)/.*#i", "https://read.amazon.com/kp/api/oembed"),
    ("#https?://([a-z0-9-]+\\.)?amazon\\.(co\\.uk|de|fr|it|es|in|nl|ru)/.*#i", "https://read.amazon.co.uk/kp/api/oembed"),
    ("#https?://([a-z0-9-]+\\.)?amazon\\.(co\\.jp|com\\.au)/.*#i", "https://read.amazon.com.au/kp/api/oembed"),
    ("#https?://([a-z0-9-]+\\.)?amazon\\.cn/.*#i", "https://read.amazon.cn/kp/api/oembed"),
    ("#https?://(www\\.)?a\\.co/.*#i", "https://read.amazon.com/kp/api/oembed"),
    ("#https?://(www\\.)?amzn\\.to/.*#i", "https://read.amazon.com/kp/api/oembed"),
    ("#https?://(www\\.)?amzn\\.eu/.*#i", "https://read.amazon.co.uk/kp/api/oembed"),
    ("#https?://(www\\.)?amzn\\.in/.*#i", "https://read.amazon.in/kp/api/oembed"),
    ("#https?://(www\\.)?amzn\\.asia/.*#i", "https://read.amazon.com.au/kp/api/oembed"),
    ("#https?://(www\\.)?z\\.cn/.*#i", "https://read.amazon.cn/kp/api/oembed"),
    ("#https?://(www\\.)?tiktok\\.com/.*/video/.*#i", "https://www.tiktok.com/oembed"),
    ("#https?://(www\\.)?tiktok\\.com/@.*#i", "https://www.tiktok.com/oembed"),
    ("#https?://([a-z]{2}|www)\\.pinterest\\.com(\\.(au|mx))?/.*#i", "https://www.pinterest.com/oembed.json"),
    ("#https?://(www\\.)?wolframcloud\\.com/obj/.+#i", "https://www.wolframcloud.com/oembed"),
    ("#https?://pca\\.st/.+#i", "https://pca.st/oembed.json"),
    ("#https?://((play|www)\\.)?anghami\\.com/.*#i", "https://api.anghami.com/rest/v1/oembed.view"),
    ("#https?://bsky.app/profile/.*/post/.*#i", "https://embed.bsky.app/oembed"),
    ("#https?://(www\\.)?canva\\.com/design/.*/view.*#i", "https://canva.com/_oembed"),
];

/// Boot-time `wp_oembed_add_provider()` / `wp_oembed_remove_provider()` calls
/// (`WP_oEmbed::$early_providers`).
#[derive(Default, Clone)]
pub struct EarlyOEmbedProviders {
    pub add: IndexMap<String, (String, bool)>,
    pub remove: Vec<String>,
}

/// `wp_oembed_add_provider( $format, $provider, $regex )` before `plugins_loaded`.
pub fn wp_oembed_add_provider_early(b: &mut AppBuilder, format: &str, provider: &str, regex: bool) {
    b.registry::<EarlyOEmbedProviders>().add.insert(format.to_string(), (provider.to_string(), regex));
}

/// `wp_oembed_remove_provider( $format )` before `plugins_loaded`.
pub fn wp_oembed_remove_provider_early(b: &mut AppBuilder, format: &str) {
    b.registry::<EarlyOEmbedProviders>().remove.push(format.to_string());
}

/// The per-request `WP_oEmbed` instance state.
#[derive(Default)]
struct OEmbedState {
    providers: Option<IndexMap<String, (String, bool)>>,
}

fn sanitize_provider(data: &Value) -> Option<(String, bool)> {
    let a = data.as_array()?;
    let ep = a.first()?.as_str()?;
    if ep.is_empty() {
        return None;
    }
    Some((ep.to_string(), a.get(1).is_some_and(truthy)))
}

/// `WP_oEmbed::$providers` for this request (built on first use).
pub fn providers(ctx: &Ctx) -> IndexMap<String, (String, bool)> {
    if let Some(p) = ctx.st::<OEmbedState>().borrow().providers.clone() {
        return p;
    }
    let host = rf_core::util::urlencode(&rf_core::links::home_url(ctx, ""));
    let mut list: IndexMap<String, (String, bool)> =
        DEFAULT_PROVIDERS.iter().map(|(m, e)| (m.to_string(), (e.replace("{host}", &host), true))).collect();
    if let Some(early) = ctx.reg::<EarlyOEmbedProviders>() {
        for (k, v) in &early.add {
            list.insert(k.clone(), v.clone());
        }
        for k in &early.remove {
            list.shift_remove(k);
        }
    }
    let v: Map<String, Value> = list.iter().map(|(k, (e, r))| (k.clone(), json!([e, r]))).collect();
    let filtered = apply_filters(ctx, "oembed_providers", Value::Object(v), &[]);
    let mut out = IndexMap::new();
    if let Value::Object(m) = filtered {
        for (k, d) in m {
            if k.is_empty() {
                continue;
            }
            match sanitize_provider(&d) {
                Some(p) => {
                    out.insert(k, p);
                }
                None => tracing::warn!("_doing_it_wrong: malformed oEmbed provider data at key {k}"),
            }
        }
    }
    ctx.st::<OEmbedState>().borrow_mut().providers = Some(out.clone());
    out
}

/// `wp_oembed_add_provider( $format, $provider, $regex )` after `plugins_loaded`.
pub fn wp_oembed_add_provider(ctx: &Ctx, format: &str, provider: &str, regex: bool) {
    let mut p = providers(ctx);
    p.insert(format.to_string(), (provider.to_string(), regex));
    ctx.st::<OEmbedState>().borrow_mut().providers = Some(p);
}

/// `wp_oembed_remove_provider( $format )` after `plugins_loaded`.
pub fn wp_oembed_remove_provider(ctx: &Ctx, format: &str) -> bool {
    let mut p = providers(ctx);
    let r = p.shift_remove(format).is_some();
    ctx.st::<OEmbedState>().borrow_mut().providers = Some(p);
    r
}

/// Convert a delimited PCRE pattern (`#...#i`) to a `fancy_regex::Regex`.
pub fn pcre(pattern: &str) -> Option<fancy_regex::Regex> {
    let mut chars = pattern.chars();
    let delim = chars.next()?;
    let close = match delim {
        '(' => ')',
        '{' => '}',
        '[' => ']',
        '<' => '>',
        c => c,
    };
    let end = pattern.rfind(close)?;
    if end == 0 {
        return None;
    }
    let body = &pattern[delim.len_utf8()..end];
    let flags = &pattern[end + close.len_utf8()..];
    let mut f = String::new();
    for c in flags.chars() {
        match c {
            'i' | 's' | 'm' | 'x' => f.push(c),
            'U' => f.push('U'),
            _ => {}
        }
    }
    let p = if f.is_empty() { body.to_string() } else { format!("(?{f}){body}") };
    cached_fancy_regex(&p)
}

/// `fancy_regex::Regex::new( $pattern )` compiled once per process (provider masks are
/// matched for every URL `get_provider()` sees). At most 1,024 patterns are cached.
pub(crate) fn cached_fancy_regex(pattern: &str) -> Option<fancy_regex::Regex> {
    static CACHE: once_cell::sync::Lazy<std::sync::Mutex<std::collections::HashMap<String, Option<fancy_regex::Regex>>>> =
        once_cell::sync::Lazy::new(Default::default);
    if let Some(re) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(pattern) {
        return re.clone();
    }
    let re = fancy_regex::Regex::new(pattern).ok();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() < 1024 {
        cache.insert(pattern.to_string(), re.clone());
    }
    re
}

/// `WP_oEmbed::get_provider( $url, $args )` — `None` for `false`.
pub fn get_provider(ctx: &Ctx, url: &str, discover: bool) -> Option<String> {
    for (mask, (endpoint, is_regex)) in providers(ctx) {
        let mask = if is_regex {
            mask
        } else {
            static HTTP: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^#http\\://").unwrap());
            let quoted = rf_formatting::shortcodes::preg_quote(&mask.replace('*', "___wildcard___"), Some('#'));
            let m = format!("#{}#i", quoted.replace("___wildcard___", "(.+)"));
            HTTP.replace(&m, r"#https?\://").into_owned()
        };
        if pcre(&mask).is_some_and(|r| r.is_match(url).unwrap_or(false)) {
            return Some(endpoint.replace("{format}", "json"));
        }
    }
    if discover {
        return self::discover(ctx, url);
    }
    None
}

/// A `wp_safe_remote_get()` response: (status code, body).
pub type HttpResponse = (u16, Vec<u8>);

/// `wp_safe_remote_get( $url, $args )` through rf-core's HTTP API (`pre_http_request`,
/// `WP_HTTP_BLOCK_EXTERNAL`, `wp_http_validate_url()`, default 5 s timeout). `None` is a
/// `WP_Error`.
pub fn wp_safe_remote_get(ctx: &Ctx, url: &str, limit: Option<usize>) -> Option<HttpResponse> {
    let args = rf_core::http_api::HttpArgs { limit_response_size: limit, ..Default::default() };
    let resp = rf_core::http_api::wp_safe_remote_get(ctx, url, args).ok()?;
    Some((resp.code, resp.body))
}

/// `WP_oEmbed::discover( $url )`.
pub fn discover(ctx: &Ctx, url: &str) -> Option<String> {
    let args = apply_filters(ctx, "oembed_remote_get_args", json!({"limit_response_size": 153600}), &[json!(url)]);
    let limit = args.get("limit_response_size").map(value_intval).filter(|l| *l > 0).map(|l| l as usize);
    let (_, body) = wp_safe_remote_get(ctx, url, limit)?;
    let mut html = String::from_utf8_lossy(&body).into_owned();
    if html.is_empty() {
        return None;
    }
    let linktypes = apply_filters(
        ctx,
        "oembed_linktypes",
        json!({"application/json+oembed": "json", "text/xml+oembed": "xml", "application/xml+oembed": "xml"}),
        &[],
    );
    let linktypes: IndexMap<String, String> = linktypes.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect()).unwrap_or_default();
    let lower = html.to_lowercase();
    if let Some(end) = lower.find("</head>").filter(|e| *e > 0) {
        html.truncate(end);
    }
    let lower = html.to_lowercase();
    let tagfound = linktypes.keys().any(|lt| lower.find(&lt.to_lowercase()).is_some_and(|p| p > 0));
    let mut found: IndexMap<String, String> = IndexMap::new();
    if tagfound {
        static LINK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)<link([^<>]+?)/?>").unwrap());
        for c in LINK.captures_iter(&html) {
            let atts = rf_formatting::shortcodes::shortcode_parse_atts(&c[1]);
            if let (Some(t), Some(href)) = (atts.get("type"), atts.get("href"))
                && let Some(fmt) = linktypes.get(t).filter(|f| !f.is_empty())
                && !href.is_empty()
            {
                found.insert(fmt.clone(), crate::php::htmlspecialchars_decode(href));
                if fmt == "json" {
                    break;
                }
            }
        }
    }
    found.get("json").or_else(|| found.get("xml")).filter(|s| !s.is_empty()).cloned()
}

/// `WP_oEmbed::fetch( $provider, $url, $args )` — the oEmbed data object or `None`.
pub fn fetch(ctx: &Ctx, provider: &str, url: &str, args: &Value) -> Option<Value> {
    let args = rf_core::util::wp_parse_args(args, &crate::embed::wp_embed_defaults(ctx, url));
    let mut p = rf_core::util::add_query_arg(&[("maxwidth", Some(&value_intval(&args["width"]).to_string()))], provider);
    p = rf_core::util::add_query_arg(&[("maxheight", Some(&value_intval(&args["height"]).to_string()))], &p);
    p = rf_core::util::add_query_arg(&[("url", Some(&rf_core::util::urlencode(url)))], &p);
    p = rf_core::util::add_query_arg(&[("dnt", Some("1"))], &p);
    let p = to_php_string(&apply_filters(ctx, "oembed_fetch_url", json!(p), &[json!(url), args.clone()]));
    for format in ["json", "xml"] {
        let with = rf_core::util::add_query_arg(&[("format", Some(format))], &p);
        let _args = apply_filters(ctx, "oembed_remote_get_args", json!([]), &[json!(with)]);
        let resp = wp_safe_remote_get(ctx, &with, None);
        if resp.as_ref().is_some_and(|(s, _)| *s == 501) {
            continue;
        }
        let body = resp.map(|(_, b)| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        if body.is_empty() {
            return None;
        }
        return if format == "json" { parse_json(&body) } else { parse_xml(&body) };
    }
    None
}

fn parse_json(body: &str) -> Option<Value> {
    serde_json::from_str::<Value>(body.trim()).ok().filter(|v| v.is_object())
}

fn parse_xml(body: &str) -> Option<Value> {
    if body.contains("<!DOCTYPE") {
        return None;
    }
    let mut rd = quick_xml::Reader::from_str(body);
    let mut out = Map::new();
    let mut depth = 0;
    let mut cur: Option<String> = None;
    let mut text = String::new();
    loop {
        match rd.read_event() {
            Ok(quick_xml::events::Event::Start(e)) => {
                depth += 1;
                if depth == 2 {
                    cur = Some(String::from_utf8_lossy(e.name().as_ref()).into_owned());
                    text.clear();
                }
            }
            Ok(quick_xml::events::Event::Empty(e)) => {
                if depth == 1 {
                    out.insert(String::from_utf8_lossy(e.name().as_ref()).into_owned(), json!(""));
                }
            }
            Ok(quick_xml::events::Event::Text(t)) => {
                if depth >= 2 {
                    text.push_str(&String::from_utf8_lossy(t.as_ref()));
                }
            }
            Ok(quick_xml::events::Event::CData(t)) => {
                if depth >= 2 {
                    text.push_str(&String::from_utf8_lossy(t.as_ref()));
                }
            }
            Ok(quick_xml::events::Event::End(_)) => {
                if depth == 2
                    && let Some(k) = cur.take()
                {
                    let v = crate::php::htmlspecialchars_decode(&text);
                    out.insert(k, json!(v));
                }
                depth -= 1;
            }
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    Some(Value::Object(out))
}

/// `WP_oEmbed::get_data( $url, $args )`.
pub fn get_data(ctx: &Ctx, url: &str, args: &Value) -> Option<Value> {
    let args = rf_core::util::wp_parse_args(args, &json!({}));
    let discover = args.get("discover").is_none_or(truthy);
    let provider = get_provider(ctx, url, discover)?;
    fetch(ctx, &provider, url, &args)
}

/// `WP_oEmbed::get_html( $url, $args )` — `None` for `false`.
pub fn get_html(ctx: &Ctx, url: &str, args: &Value) -> Option<String> {
    let pre = apply_filters(ctx, "pre_oembed_result", Value::Null, &[json!(url), args.clone()]);
    if !pre.is_null() {
        return truthy(&pre).then(|| to_php_string(&pre)).or_else(|| (pre == json!("")).then(String::new));
    }
    let data = get_data(ctx, url, args)?;
    let html = data2html(ctx, &data, url);
    let v = apply_filters(ctx, "oembed_result", html.map(Value::from).unwrap_or(Value::Bool(false)), &[json!(url), args.clone()]);
    match v {
        Value::Bool(false) | Value::Null => None,
        other => Some(to_php_string(&other)),
    }
}

/// `WP_oEmbed::data2html( $data, $url )` (runs `oembed_dataparse`).
pub fn data2html(ctx: &Ctx, data: &Value, url: &str) -> Option<String> {
    let ty = data.get("type").filter(|v| truthy(v)).map(to_php_string)?;
    let nonempty = |k: &str| data.get(k).filter(|v| truthy(v));
    let ret: Option<String> = match ty.as_str() {
        "photo" => {
            match (nonempty("url"), nonempty("width"), nonempty("height")) {
                (Some(Value::String(u)), Some(w), Some(h)) if php::is_numeric(w) && php::is_numeric(h) => {
                    let title = nonempty("title").and_then(Value::as_str).unwrap_or("");
                    Some(format!(
                        "<a href=\"{}\"><img src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\" /></a>",
                        esc_url(ctx, url),
                        esc_url(ctx, u),
                        esc_attr(ctx, title),
                        esc_attr(ctx, &to_php_string(w)),
                        esc_attr(ctx, &to_php_string(h))
                    ))
                }
                _ => None,
            }
        }
        "video" | "rich" => nonempty("html").and_then(Value::as_str).map(str::to_string),
        "link" => nonempty("title").and_then(Value::as_str).map(|t| format!("<a href=\"{}\">{}</a>", esc_url(ctx, url), esc_html(ctx, t))),
        _ => None,
    };
    let v = apply_filters(ctx, "oembed_dataparse", ret.map(Value::from).unwrap_or(Value::Bool(false)), &[data.clone(), json!(url)]);
    match v {
        Value::Bool(false) | Value::Null => None,
        other => Some(to_php_string(&other)),
    }
}

/// `WP_oEmbed::_strip_newlines( $html, $data, $url )` (an `oembed_dataparse` filter).
pub fn _strip_newlines(html: &str) -> String {
    if !html.contains('\n') {
        return html.to_string();
    }
    let search = ["\t", "\n", "\r", " "];
    let replace = ["__TAB__", "__NL__", "__CR__", "__SPACE__"];
    let mut tokenized = html.to_string();
    for (s, r) in search.iter().zip(replace.iter()) {
        tokenized = tokenized.replace(s, r);
    }
    let untokenize = |s: &str| {
        let mut o = s.to_string();
        for (s, r) in search.iter().zip(replace.iter()) {
            o = o.replace(r, s);
        }
        o
    };
    static PRE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)(<pre[^>]*>.+?</pre>)").unwrap());
    let mut html = html.to_string();
    let mut found: Vec<(String, String)> = Vec::new();
    for (i, m) in PRE.find_iter(&tokenized).enumerate() {
        let tag_html = untokenize(m.as_str());
        let token = format!("__PRE__{i}");
        html = html.replace(&tag_html, &token);
        found.push((token, tag_html));
    }
    let stripped = untokenize(&html).replace("\r\n", "").replace('\n', "");
    let mut out = stripped;
    for (t, p) in &found {
        out = out.replace(t.as_str(), p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pcre_conv() {
        let r = pcre("#https?://((m|www)\\.)?youtube\\.com/watch.*#i").unwrap();
        assert!(r.is_match("https://WWW.youtube.com/watch?v=x").unwrap());
        assert!(!r.is_match("https://vimeo.com/1").unwrap());
        assert_eq!(_strip_newlines("<p>a\nb</p><pre>x\ny</pre>"), "<p>ab</p><pre>x\ny</pre>");
    }
}
