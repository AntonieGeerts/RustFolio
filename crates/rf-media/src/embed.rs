//! `WP_Embed` (wp-includes/class-wp-embed.php) and wp-includes/embed.php.
//!
//! The global `$wp_embed` instance is per-request state ([`EmbedState`]); handlers
//! registered at boot with [`register_embed_handler`] are copied into it on first use,
//! after the default handlers of `wp_maybe_load_embeds()` (gated by `load_default_embeds`).

use crate::bridges::{current_post_id, get_the_title, is_attachment, is_embed, is_singular};
use crate::oembed;
use crate::php;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, apply_filters_i64, apply_filters_str, has_filter, has_filter_id};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{AppBuilder, Ctx, Map, RfResult, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url, esc_url_raw, sanitize_url};
use rf_formatting::shortcodes::{ShortcodeMatch, replace_shortcodes, shortcode_parse_atts};
use rf_l10n::{__, _x};
use rf_models::Post;
use std::collections::BTreeMap;
use std::sync::Arc;

/// An embed handler callback: `( $matches, $attr, $url, $rawattr )` → HTML, or `None`
/// for `false`.
pub type EmbedHandlerFn = Arc<dyn Fn(&Ctx, &[String], &Value, &str, &Value) -> Option<String> + Send + Sync>;

/// One `WP_Embed::$handlers[ $priority ][ $id ]` entry.
#[derive(Clone)]
pub struct EmbedHandler {
    /// The PCRE pattern including delimiters and flags (e.g. `#^https?://x\.com/#i`).
    pub regex: String,
    pub callback: EmbedHandlerFn,
}

/// Boot-time `wp_embed_register_handler()` calls.
#[derive(Default, Clone)]
pub struct EmbedHandlerRegistry {
    pub handlers: Vec<(String, i64, EmbedHandler)>,
    pub unregistered: Vec<(String, i64)>,
}

/// `wp_embed_register_handler()` at boot (plugin load time).
pub fn register_embed_handler(b: &mut AppBuilder, id: &str, regex: &str, callback: EmbedHandlerFn, priority: i64) {
    b.registry::<EmbedHandlerRegistry>().handlers.push((id.to_string(), priority, EmbedHandler { regex: regex.to_string(), callback }));
}

/// `wp_embed_unregister_handler()` at boot.
pub fn unregister_embed_handler(b: &mut AppBuilder, id: &str, priority: i64) {
    b.registry::<EmbedHandlerRegistry>().unregistered.push((id.to_string(), priority));
}

/// The `$wp_embed` instance for one request.
pub struct EmbedState {
    init: bool,
    pub handlers: BTreeMap<i64, IndexMap<String, EmbedHandler>>,
    /// `WP_Embed::$post_ID`.
    pub post_id: Option<u64>,
    /// `WP_Embed::$usecache`.
    pub usecache: bool,
    /// `WP_Embed::$linkifunknown`.
    pub linkifunknown: bool,
    /// `WP_Embed::$last_attr`.
    pub last_attr: Value,
    /// `WP_Embed::$last_url`.
    pub last_url: String,
    /// `WP_Embed::$return_false_on_fail`.
    pub return_false_on_fail: bool,
}

impl Default for EmbedState {
    fn default() -> Self {
        EmbedState {
            init: false,
            handlers: BTreeMap::new(),
            post_id: None,
            usecache: true,
            linkifunknown: true,
            last_attr: json!([]),
            last_url: String::new(),
            return_false_on_fail: false,
        }
    }
}

fn ensure_init(ctx: &Ctx) {
    if ctx.st::<EmbedState>().borrow().init {
        return;
    }
    ctx.st::<EmbedState>().borrow_mut().init = true;
    wp_maybe_load_embeds(ctx);
    if let Some(reg) = ctx.reg::<EmbedHandlerRegistry>() {
        let reg = reg.clone();
        let st = ctx.st::<EmbedState>();
        let mut st = st.borrow_mut();
        for (id, prio, h) in reg.handlers {
            st.handlers.entry(prio).or_default().insert(id, h);
        }
        for (id, prio) in reg.unregistered {
            if let Some(m) = st.handlers.get_mut(&prio) {
                m.shift_remove(&id);
            }
        }
    }
}

/// Run `f` with the `$wp_embed` state.
pub fn with_embed<T>(ctx: &Ctx, f: impl FnOnce(&mut EmbedState) -> T) -> T {
    ensure_init(ctx);
    let st = ctx.st::<EmbedState>();
    let mut st = st.borrow_mut();
    f(&mut st)
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn get_post(ctx: &Ctx, id: u64) -> Option<Post> {
    rf_models::posts::get_post(ctx, id).ok().flatten()
}

// ---------------------------------------------------------------------------------------
// embed.php
// ---------------------------------------------------------------------------------------

/// `wp_embed_register_handler( $id, $regex, $callback, $priority )` (request time).
pub fn wp_embed_register_handler(ctx: &Ctx, id: &str, regex: &str, callback: EmbedHandlerFn, priority: i64) {
    with_embed(ctx, |s| {
        s.handlers.entry(priority).or_default().insert(id.to_string(), EmbedHandler { regex: regex.to_string(), callback });
    });
}

/// `wp_embed_unregister_handler( $id, $priority )` (request time).
pub fn wp_embed_unregister_handler(ctx: &Ctx, id: &str, priority: i64) {
    with_embed(ctx, |s| {
        if let Some(m) = s.handlers.get_mut(&priority) {
            m.shift_remove(id);
        }
    });
}

/// `wp_embed_defaults( $url )` → `array( 'width' => int, 'height' => int )` through
/// the `embed_defaults` filter.
pub fn wp_embed_defaults(ctx: &Ctx, url: &str) -> Value {
    let mut width = crate::bridges::content_width(ctx);
    if width == 0 {
        width = 500;
    }
    let height = ((width as f64 * 1.5).ceil() as i64).min(1000);
    apply_filters(ctx, "embed_defaults", json!({"width": width, "height": height}), &[json!(url)])
}

/// `wp_oembed_get( $url, $args )` — `None` for `false`.
pub fn wp_oembed_get(ctx: &Ctx, url: &str, args: &Value) -> Option<String> {
    oembed::get_html(ctx, url, args)
}

/// `wp_maybe_load_embeds()` (`plugins_loaded` @0): registers the default handlers.
pub fn wp_maybe_load_embeds(ctx: &Ctx) {
    if !truthy(&apply_filters(ctx, "load_default_embeds", json!(true), &[])) {
        return;
    }
    let audio = rf_models::attachments::wp_get_audio_extensions(ctx).join("|");
    let video = rf_models::attachments::wp_get_video_extensions(ctx).join("|");
    let st = ctx.st::<EmbedState>();
    let mut st = st.borrow_mut();
    st.handlers.entry(10).or_default().insert(
        "youtube_embed_url".into(),
        EmbedHandler { regex: r"#https?://(www\.)?youtube\.com/(?:v|embed)/([^/]+)#i".into(), callback: Arc::new(wp_embed_handler_youtube) },
    );
    st.handlers.entry(9999).or_default().insert(
        "audio".into(),
        EmbedHandler { regex: format!(r"#^https?://.+?\.({audio})$#i"), callback: Arc::new(wp_embed_handler_audio) },
    );
    st.handlers.entry(9999).or_default().insert(
        "video".into(),
        EmbedHandler { regex: format!(r"#^https?://.+?\.({video})$#i"), callback: Arc::new(wp_embed_handler_video) },
    );
}

/// `wp_embed_handler_youtube( $matches, $attr, $url, $rawattr )`.
pub fn wp_embed_handler_youtube(ctx: &Ctx, matches: &[String], attr: &Value, url: &str, rawattr: &Value) -> Option<String> {
    let id = matches.get(2).cloned().unwrap_or_default();
    let embed = autoembed(ctx, &format!("https://youtube.com/watch?v={}", rf_core::util::urlencode(&id)));
    Some(apply_filters_str(ctx, "wp_embed_handler_youtube", embed, &[attr.clone(), json!(url), rawattr.clone()]))
}

/// `wp_embed_handler_audio( $matches, $attr, $url, $rawattr )`.
pub fn wp_embed_handler_audio(ctx: &Ctx, _matches: &[String], attr: &Value, url: &str, rawattr: &Value) -> Option<String> {
    let audio = format!("[audio src=\"{}\" /]", esc_url(ctx, url));
    Some(apply_filters_str(ctx, "wp_embed_handler_audio", audio, &[attr.clone(), json!(url), rawattr.clone()]))
}

/// `wp_embed_handler_video( $matches, $attr, $url, $rawattr )`.
pub fn wp_embed_handler_video(ctx: &Ctx, _matches: &[String], attr: &Value, url: &str, rawattr: &Value) -> Option<String> {
    let mut dims = String::new();
    let w = rawattr.get("width").filter(|v| !php::empty(Some(v)));
    let h = rawattr.get("height").filter(|v| !php::empty(Some(v)));
    if let (Some(w), Some(h)) = (w, h) {
        dims.push_str(&format!("width=\"{}\" ", value_intval(w)));
        dims.push_str(&format!("height=\"{}\" ", value_intval(h)));
    }
    let video = format!("[video {dims} src=\"{}\" /]", esc_url(ctx, url));
    Some(apply_filters_str(ctx, "wp_embed_handler_video", video, &[attr.clone(), json!(url), rawattr.clone()]))
}

/// `get_oembed_endpoint_url( $permalink, $format )`.
pub fn get_oembed_endpoint_url(ctx: &Ctx, permalink: &str, format: &str) -> String {
    let mut url = rf_core::links::rest_url(ctx, "oembed/1.0/embed");
    if !permalink.is_empty() {
        let enc = rf_core::util::urlencode(permalink);
        url = rf_core::util::add_query_arg(&[("url", Some(&enc)), ("format", (format != "json").then_some(format))], &url);
    }
    apply_filters_str(ctx, "oembed_endpoint_url", url, &[json!(permalink), json!(format)])
}

/// `wp_oembed_add_discovery_links()` — echoes the `<link rel="alternate">` tags.
pub fn wp_oembed_add_discovery_links(ctx: &Ctx) {
    if rf_core::hooks::doing_filter(ctx, Some("wp_head")) {
        // has_action( 'wp_head', ..., 10 ) + remove_action( 'wp_head', ... ).
        if !rf_core::hooks::remove_filter(ctx, "wp_head", "wp_oembed_add_discovery_links", Some(10)) {
            return;
        }
    }
    let mut output = String::new();
    if is_singular(ctx)
        && let Some(post) = current_post_id(ctx).and_then(|id| get_post(ctx, id))
        && rf_models::posts::is_post_embeddable(ctx, post.id).unwrap_or(false)
    {
        let permalink = rf_models::posts::get_permalink(ctx, &post).unwrap_or_default();
        output.push_str(&format!(
            "<link rel=\"alternate\" title=\"{}\" type=\"application/json+oembed\" href=\"{}\" />\n",
            _x(ctx, "oEmbed (JSON)", "oEmbed resource link name", "default"),
            esc_url(ctx, &get_oembed_endpoint_url(ctx, &permalink, "json"))
        ));
        output.push_str(&format!(
            "<link rel=\"alternate\" title=\"{}\" type=\"text/xml+oembed\" href=\"{}\" />\n",
            _x(ctx, "oEmbed (XML)", "oEmbed resource link name", "default"),
            esc_url(ctx, &get_oembed_endpoint_url(ctx, &permalink, "xml"))
        ));
    }
    let out = apply_filters_str(ctx, "oembed_discovery_links", output, &[]);
    ctx.echo(&out);
}

/// `wp_oembed_add_host_js()` — intentionally empty since WP 5.9 (kept for back-compat).
pub fn wp_oembed_add_host_js(_ctx: &Ctx) {}

static RE_EMBEDDED_BLOCKQUOTE: Lazy<Regex> = Lazy::new(|| Regex::new(r"<blockquote\s[^>]*?wp-embedded-content").unwrap());

/// `wp_maybe_enqueue_oembed_host_js( $html )` (an `embed_oembed_html` filter).
pub fn wp_maybe_enqueue_oembed_host_js(ctx: &Ctx, html: &str) -> String {
    if has_filter_id(ctx, "wp_head", "wp_oembed_add_host_js").is_some() && RE_EMBEDDED_BLOCKQUOTE.is_match(html) {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-embed");
    }
    html.to_string()
}

/// `get_post_embed_url( $post )` — `None` for `false`.
pub fn get_post_embed_url(ctx: &Ctx, post_id: u64) -> Option<String> {
    let post = get_post(ctx, post_id)?;
    let permalink = rf_models::posts::get_permalink(ctx, &post).unwrap_or_default();
    let mut embed_url = format!("{}{}", rf_core::util::trailingslashit(&permalink), crate::bridges::user_trailingslashit(ctx, "embed", ""));
    let public = rf_models::post_types::get_post_types(ctx, &json!({"public": true}), "and");
    let public: Vec<&str> = public.iter().map(String::as_str).collect();
    let home = rf_core::links::home_url(ctx, "");
    let path = embed_url.replace(&home, "");
    let conflict = rf_models::posts::get_page_by_path(ctx, &path, &public).ok().flatten().is_some();
    if rf_core::options::get_option_str(ctx, "permalink_structure").is_empty() || conflict {
        embed_url = rf_core::util::add_query_arg(&[("embed", Some("true"))], &permalink);
    }
    let filtered = apply_filters_str(ctx, "post_embed_url", embed_url, &[post.to_value()]);
    Some(sanitize_url(ctx, &filtered, None))
}

/// `get_post_embed_html( $width, $height, $post )` — `None` for `false`.
pub fn get_post_embed_html(ctx: &Ctx, width: i64, height: i64, post_id: u64) -> Option<String> {
    let post = get_post(ctx, post_id)?;
    let mut embed_url = get_post_embed_url(ctx, post.id).unwrap_or_default();
    let secret = rf_core::util::wp_generate_password(10, false, false);
    embed_url.push_str(&format!("#?secret={secret}"));
    let title = get_the_title(ctx, post.id);
    let permalink = rf_models::posts::get_permalink(ctx, &post).unwrap_or_default();
    let mut output = format!(
        "<blockquote class=\"wp-embedded-content\" data-secret=\"{}\"><a href=\"{}\">{}</a></blockquote>",
        esc_attr(ctx, &secret),
        esc_url(ctx, &permalink),
        title
    );
    let iframe_title = php::sprintf(&__(ctx, "&#8220;%1$s&#8221; &#8212; %2$s", "default"), &[&title, &rf_core::options::get_option_str(ctx, "blogname")]);
    output.push_str(&format!(
        "<iframe sandbox=\"allow-scripts\" security=\"restricted\" src=\"{}\" width=\"{}\" height=\"{}\" title=\"{}\" data-secret=\"{}\" frameborder=\"0\" marginwidth=\"0\" marginheight=\"0\" scrolling=\"no\" class=\"wp-embedded-content\"></iframe>",
        esc_url(ctx, &embed_url),
        width.abs(),
        height.abs(),
        esc_attr(ctx, &iframe_title),
        esc_attr(ctx, &secret)
    ));
    let js_path = format!("/js/wp-embed{}.js", rf_assets::env::wp_scripts_get_suffix(ctx, ""));
    let file = format!("{}wp-includes{}", rf_models::attachments::abspath(ctx), js_path);
    let js = std::fs::read_to_string(&file).unwrap_or_default();
    let data = format!("{}\n//# sourceURL={}", js.trim(), esc_url_raw(ctx, &rf_core::links::includes_url(ctx, &js_path), None));
    output.push_str(&rf_assets::tags::wp_get_inline_script_tag(ctx, &data, Map::new()));
    Some(apply_filters_str(ctx, "embed_html", output, &[post.to_value(), json!(width), json!(height)]))
}

/// `get_oembed_response_data( $post, $width )` — `None` for `false`.
pub fn get_oembed_response_data(ctx: &Ctx, post_id: u64, width: i64) -> Option<Value> {
    let post = get_post(ctx, post_id)?;
    let width = width.abs();
    if !rf_models::posts::is_post_publicly_viewable(ctx, post.id).unwrap_or(false) {
        return None;
    }
    if !rf_models::posts::is_post_embeddable(ctx, post.id).unwrap_or(false) {
        return None;
    }
    let mm = apply_filters(ctx, "oembed_min_max_width", json!({"min": 200, "max": 600}), &[]);
    let min = mm.get("min").map(value_intval).unwrap_or(200);
    let max = mm.get("max").map(value_intval).unwrap_or(600);
    let width = width.max(min).min(max);
    let height = ((width as f64 / 16.0 * 9.0).ceil() as i64).max(200);
    let blogname = rf_core::options::get_option_str(ctx, "blogname");
    let home = rf_core::links::home_url(ctx, "");
    let mut data = json!({
        "version": "1.0",
        "provider_name": blogname,
        "provider_url": home,
        "author_name": blogname,
        "author_url": home,
        "title": get_the_title(ctx, post.id),
        "type": "link",
    });
    if let Ok(Some(author)) = rf_models::users::get_userdata(ctx, post.post_author) {
        data["author_name"] = json!(author.display_name);
        data["author_url"] = json!(crate::bridges::get_author_posts_url(ctx, author.id));
    }
    Some(apply_filters(ctx, "oembed_response_data", data, &[post.to_value(), json!(width), json!(height)]))
}

/// `get_oembed_response_data_for_url( $url, $args )` (single site) — `None` for `false`.
pub fn get_oembed_response_data_for_url(ctx: &Ctx, url: &str, args: &Value) -> Option<Value> {
    let post_id = crate::bridges::url_to_postid(ctx, url);
    let post_id = value_intval(&apply_filters(ctx, "oembed_request_post_id", json!(post_id), &[json!(url)]));
    if post_id <= 0 {
        return None;
    }
    let width = args.get("width").map(value_intval).unwrap_or(0);
    get_oembed_response_data(ctx, post_id as u64, width).filter(truthy)
}

/// `get_oembed_response_data_rich( $data, $post, $width, $height )` (an
/// `oembed_response_data` filter).
pub fn get_oembed_response_data_rich(ctx: &Ctx, mut data: Value, post_id: u64, width: i64, height: i64) -> Value {
    let Some(post) = get_post(ctx, post_id) else { return data };
    data["width"] = json!(width.abs());
    data["height"] = json!(height.abs());
    data["type"] = json!("rich");
    data["html"] = get_post_embed_html(ctx, width, height, post.id).map(Value::from).unwrap_or(Value::Bool(false));
    let mut thumbnail_id: Option<i64> = None;
    if rf_models::attachments::has_post_thumbnail(ctx, post.id).unwrap_or(false) {
        thumbnail_id = rf_models::attachments::get_post_thumbnail_id(ctx, post.id).ok().flatten();
    }
    if post.post_type == "attachment" {
        if rf_models::attachments::wp_attachment_is_image(ctx, post.id).unwrap_or(false) {
            thumbnail_id = Some(post.id as i64);
        } else if rf_models::attachments::wp_attachment_is(ctx, "video", post.id).unwrap_or(false) {
            thumbnail_id = rf_models::attachments::get_post_thumbnail_id(ctx, post.id).ok().flatten();
            data["type"] = json!("video");
        }
    }
    if let Some(tid) = thumbnail_id.filter(|t| *t > 0)
        && let Ok(Some((u, w, h, _))) = rf_models::attachments::wp_get_attachment_image_src(ctx, tid as u64, &rf_models::attachments::ImageSize::Dims(width, 0))
    {
        data["thumbnail_url"] = json!(u);
        data["thumbnail_width"] = json!(w);
        data["thumbnail_height"] = json!(h);
    }
    data
}

/// `wp_oembed_ensure_format( $format )`.
pub fn wp_oembed_ensure_format(format: &str) -> &str {
    if format == "json" || format == "xml" { format } else { "json" }
}

/// `_oembed_create_xml( $data )` — `None` for `false`. Mirrors SimpleXML's `asXML()`.
pub fn _oembed_create_xml(ctx: &Ctx, data: &Value) -> Option<String> {
    fn text(ctx: &Ctx, v: &Value) -> String {
        // addChild( $key, esc_html( $value ) ): libxml parses entity references in the
        // value and serializes the text node again.
        rf_formatting::libxml::simplexml_text(&esc_html(ctx, &to_php_string(v)), true)
    }
    fn walk(ctx: &Ctx, data: &Value, out: &mut String) -> bool {
        let entries: Vec<(String, &Value)> = match data {
            Value::Object(m) if !m.is_empty() => m.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Value::Array(a) if !a.is_empty() => a.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
            _ => return false,
        };
        for (k, v) in entries {
            let key = if rf_core::php::is_numeric(&k) { "oembed".to_string() } else { k };
            match v {
                Value::Object(_) | Value::Array(_) => {
                    let mut inner = String::new();
                    walk(ctx, v, &mut inner);
                    if inner.is_empty() {
                        out.push_str(&format!("<{key}/>"));
                    } else {
                        out.push_str(&format!("<{key}>{inner}</{key}>"));
                    }
                }
                _ => {
                    let t = text(ctx, v);
                    if t.is_empty() {
                        out.push_str(&format!("<{key}/>"));
                    } else {
                        out.push_str(&format!("<{key}>{t}</{key}>"));
                    }
                }
            }
        }
        true
    }
    let mut inner = String::new();
    if !walk(ctx, data, &mut inner) {
        return None;
    }
    Some(format!("<?xml version=\"1.0\"?>\n<oembed>{inner}</oembed>\n"))
}

static RE_IFRAME_OPEN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)<iframe([^>]*)>").unwrap());

fn str_ireplace(subject: &str, search: &str, replace: &str) -> String {
    if search.is_empty() {
        return subject.to_string();
    }
    let lower = subject.to_ascii_lowercase();
    let needle = search.to_ascii_lowercase();
    let mut out = String::with_capacity(subject.len());
    let mut last = 0;
    for (i, _) in lower.match_indices(&needle) {
        if i < last {
            continue;
        }
        out.push_str(&subject[last..i]);
        out.push_str(replace);
        last = i + needle.len();
    }
    out.push_str(&subject[last..]);
    out
}

/// `wp_filter_oembed_iframe_title_attribute( $result, $data, $url )` (`oembed_dataparse` @5).
pub fn wp_filter_oembed_iframe_title_attribute(ctx: &Ctx, result: Value, data: &Value, url: &str) -> Value {
    let ty = data.get("type").map(to_php_string).unwrap_or_default();
    if result == Value::Bool(false) || !(ty == "rich" || ty == "video") {
        return result;
    }
    let mut res = to_php_string(&result);
    let mut title = data.get("title").filter(|v| !php::empty(Some(v))).map(to_php_string).unwrap_or_default();
    let mut attrs: Option<IndexMap<String, rf_formatting::kses::KsesAttr>> = None;
    let m0 = RE_IFRAME_OPEN.captures(&res).map(|c| (c[0].to_string(), c[1].to_string()));
    if let Some((_, inner)) = &m0 {
        let protocols = rf_formatting::escape::wp_allowed_protocols(ctx);
        let protocols: Vec<&str> = protocols.iter().map(String::as_str).collect();
        let mut map: IndexMap<String, rf_formatting::kses::KsesAttr> = IndexMap::new();
        for a in rf_formatting::kses::wp_kses_hair(ctx, inner, &protocols) {
            map.entry(a.name.clone()).or_insert(a);
        }
        let keys: Vec<String> = map.keys().cloned().collect();
        for k in keys {
            let lower = k.to_lowercase();
            if lower == k {
                continue;
            }
            if !map.contains_key(&lower)
                && let Some(item) = map.shift_remove(&k)
            {
                map.insert(lower, item);
            }
        }
        attrs = Some(map);
    }
    if let Some(t) = attrs.as_ref().and_then(|a| a.get("title")).filter(|t| !t.value.is_empty() && t.value != "0") {
        title = t.value.clone();
    }
    let title = apply_filters_str(ctx, "oembed_iframe_title_attribute", title, &[json!(res), data.clone(), json!(url)]);
    if title.is_empty() {
        return json!(res);
    }
    if let (Some(mut a), Some((whole, _))) = (attrs, m0)
        && a.shift_remove("title").is_some()
    {
        let attr_string = a.values().map(|x| x.whole.as_str()).collect::<Vec<_>>().join(" ");
        res = res.replace(&whole, &format!("<iframe {}>", attr_string.trim()));
    }
    json!(str_ireplace(&res, "<iframe ", &format!("<iframe title=\"{}\" ", esc_attr(ctx, &title))))
}

static RE_BQ_IFRAME: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?ms)(<blockquote>.*?</blockquote>)?.*(<iframe.*?></iframe>)").unwrap());
static RE_SRC: Lazy<fancy_regex::Regex> = Lazy::new(|| fancy_regex::Regex::new(r#" src=(['"])(.*?)\1"#).unwrap());

/// `wp_filter_oembed_result( $result, $data, $url )` (`oembed_dataparse` @10).
pub fn wp_filter_oembed_result(ctx: &Ctx, result: Value, data: &Value, url: &str) -> Value {
    let ty = data.get("type").map(to_php_string).unwrap_or_default();
    if result == Value::Bool(false) || !(ty == "rich" || ty == "video") {
        return result;
    }
    if oembed::get_provider(ctx, url, false).is_some() {
        return result;
    }
    let mut allowed = json!({
        "a": {"href": true},
        "blockquote": {},
        "iframe": {"src": true, "width": true, "height": true, "frameborder": true, "marginwidth": true, "marginheight": true, "scrolling": true, "title": true}
    });
    let protocols = rf_formatting::escape::wp_allowed_protocols(ctx);
    let protocols: Vec<&str> = protocols.iter().map(String::as_str).collect();
    let html = rf_formatting::kses::wp_kses(ctx, &to_php_string(&result), rf_formatting::kses::AllowedHtml::Html(&allowed), &protocols);
    let Some(c) = RE_BQ_IFRAME.captures(&html) else { return Value::Bool(false) };
    let c1 = c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default();
    let c2 = c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default();
    if c2.is_empty() {
        return Value::Bool(false);
    }
    let mut html = format!("{c1}{c2}");
    if let Ok(Some(r)) = RE_SRC.captures(&html) {
        let r0 = r[0].to_string();
        let q = r[1].to_string();
        let src = r[2].to_string();
        let secret = rf_core::util::wp_generate_password(10, false, false);
        let u = esc_url(ctx, &format!("{src}#?secret={secret}"));
        html = html.replace(&r0, &format!(" src={q}{u}{q} data-secret={q}{secret}{q}"));
        html = html.replace("<blockquote", &format!("<blockquote data-secret=\"{secret}\""));
    }
    allowed["blockquote"] = json!({"data-secret": true});
    allowed["iframe"]["data-secret"] = json!(true);
    let mut html = rf_formatting::kses::wp_kses(ctx, &html, rf_formatting::kses::AllowedHtml::Html(&allowed), &protocols);
    if !c1.is_empty() {
        html = html.replace("<iframe", "<iframe style=\"position: absolute; visibility: hidden;\"");
        html = html.replace("<blockquote", "<blockquote class=\"wp-embedded-content\"");
    }
    json!(str_ireplace(&html, "<iframe", "<iframe class=\"wp-embedded-content\" sandbox=\"allow-scripts\" security=\"restricted\""))
}

/// `wp_filter_pre_oembed_result( $result, $url, $args )` (`pre_oembed_result` @10).
pub fn wp_filter_pre_oembed_result(ctx: &Ctx, result: Value, url: &str, args: &Value) -> Value {
    if let Some(data) = get_oembed_response_data_for_url(ctx, url, args) {
        return oembed::data2html(ctx, &data, url).map(Value::from).unwrap_or(Value::Bool(false));
    }
    result
}

/// `wp_embed_excerpt_more( $more_string )` (`excerpt_more` @20).
pub fn wp_embed_excerpt_more(ctx: &Ctx, more: &str) -> String {
    if !is_embed(ctx) {
        return more.to_string();
    }
    let post = current_post_id(ctx).and_then(|id| get_post(ctx, id));
    let permalink = post.as_ref().and_then(|p| rf_models::posts::get_permalink(ctx, p).ok()).unwrap_or_default();
    let title = post.as_ref().map(|p| get_the_title(ctx, p.id)).unwrap_or_default();
    let link = format!(
        "<a href=\"{}\" class=\"wp-embed-more\" target=\"_top\">{}</a>",
        esc_url(ctx, &permalink),
        php::sprintf(&__(ctx, "Continue reading %s", "default"), &[&format!("<span class=\"screen-reader-text\">{title}</span>")])
    );
    format!(" &hellip; {link}")
}

/// `wp_embed_excerpt_attachment( $content )` (`the_excerpt_embed`).
pub fn wp_embed_excerpt_attachment(ctx: &Ctx, content: &str) -> RfResult<String> {
    if is_attachment(ctx) {
        return crate::shortcodes::prepend_attachment(ctx, "");
    }
    Ok(content.to_string())
}

/// `_oembed_filter_feed_content( $content )` (`the_content_feed`).
pub fn _oembed_filter_feed_content(content: &str) -> String {
    let mut p = rf_html::TagProcessor::new(content);
    while p.next_tag("IFRAME") {
        if p.has_class("wp-embedded-content") == Some(true) {
            p.remove_attribute("style");
        }
    }
    p.get_updated_html()
}

// ---------------------------------------------------------------------------------------
// class-wp-embed.php
// ---------------------------------------------------------------------------------------

static RE_SC_NAMES: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[([^<>&/\[\]\x00-\x20=]+)").unwrap());

/// `WP_Embed::run_shortcode( $content )`: `do_shortcode()` with only `[embed]` registered.
pub fn run_shortcode(ctx: &Ctx, content: &str) -> String {
    if !content.contains('[') {
        return content.to_string();
    }
    if !RE_SC_NAMES.captures_iter(content).any(|c| &c[1] == "embed") {
        return content.to_string();
    }
    let tagnames = vec!["embed".to_string()];
    let filter_added = has_filter_id(ctx, "wp_get_attachment_image_context", "_filter_do_shortcode_context").is_none();
    if filter_added {
        rf_core::hooks::add_filter(ctx, "wp_get_attachment_image_context", "_filter_do_shortcode_context", 10, |_, _, _| json!("do_shortcode"));
    }
    let c = rf_formatting::shortcodes::do_shortcodes_in_html_tags(ctx, content, true, &tagnames);
    let (c, _) = replace_shortcodes(&c, &tagnames, |m| embed_shortcode_tag(ctx, m));
    let c = rf_formatting::shortcodes::unescape_invalid_shortcodes(&c);
    if filter_added {
        rf_core::hooks::remove_filter(ctx, "wp_get_attachment_image_context", "_filter_do_shortcode_context", None);
    }
    c
}

/// `do_shortcode_tag()` for the `[embed]` callback `WP_Embed::shortcode()`.
fn embed_shortcode_tag(ctx: &Ctx, m: &ShortcodeMatch) -> String {
    if m.open_escape == "[" && m.close_escape == "]" {
        return m.full[1..m.full.len() - 1].to_string();
    }
    let attr = shortcode_parse_atts(&m.attrs);
    let attr_v = if attr.is_empty() { json!("") } else { attr.to_value() };
    if has_filter(ctx, "pre_do_shortcode_tag") {
        let r = apply_filters(ctx, "pre_do_shortcode_tag", Value::Bool(false), &[json!(m.tag), attr_v.clone(), m.to_value()]);
        if r != Value::Bool(false) {
            return to_php_string(&r);
        }
    }
    let url = m.content.clone().unwrap_or_default();
    let out = shortcode(ctx, &attr_v, &url).unwrap_or_default();
    let output = format!("{}{}{}", m.open_escape, out, m.close_escape);
    apply_filters_str(ctx, "do_shortcode_tag", output, &[json!(m.tag), attr_v, m.to_value()])
}

/// `WP_Embed::maybe_run_ajax_cache()` (`edit_form_advanced` / `edit_page_form`).
pub fn maybe_run_ajax_cache(ctx: &Ctx) {
    let Some(post) = current_post_id(ctx) else { return };
    if php::empty(ctx.req.get.get("message")) {
        return;
    }
    let ajax = rf_core::links::admin_url_scheme(ctx, "admin-ajax.php", "relative");
    ctx.echo(&format!(
        "<script>\n\tjQuery( function($) {{\n\t\t$.get(\"{}?action=oembed-cache&post={post}\");\n\t}} );\n</script>\n\t\t",
        esc_url(ctx, &ajax)
    ));
}

/// `WP_Embed::get_embed_handler_html( $attr, $url )` — `None` for `false`.
pub fn get_embed_handler_html(ctx: &Ctx, rawattr: &Value, url: &str) -> Option<String> {
    let attr = rf_core::util::wp_parse_args(rawattr, &wp_embed_defaults(ctx, url));
    let handlers = with_embed(ctx, |s| s.handlers.clone());
    for (_, hs) in handlers {
        for (_, h) in hs {
            let Some(re) = oembed::pcre(&h.regex) else { continue };
            let Ok(Some(c)) = re.captures(url) else { continue };
            let last = (0..c.len()).rev().find(|i| c.get(*i).is_some()).unwrap_or(0);
            let matches: Vec<String> = (0..=last).map(|i| c.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()).collect();
            if let Some(ret) = (h.callback)(ctx, &matches, &attr, url, rawattr) {
                return Some(apply_filters_str(ctx, "embed_handler_html", ret, &[json!(url), attr.clone()]));
            }
        }
    }
    None
}

/// `WP_Embed::find_oembed_post_id( $cache_key )`.
pub fn find_oembed_post_id(ctx: &Ctx, cache_key: &str) -> Option<u64> {
    let db = ctx.db();
    let sql = format!(
        "SELECT ID FROM {} WHERE post_name = ? AND post_type = 'oembed_cache' AND post_status = 'publish' ORDER BY post_date DESC LIMIT 1",
        db.t("posts")
    );
    let rows = db.get_results(&sql, rf_core::db::params(&[cache_key.to_string()])).ok()?;
    rows.first().map(|r| r.u64("ID")).filter(|id| *id > 0)
}

/// `WP_Embed::shortcode( $attr, $url )` — `None` for `false` (only with
/// `return_false_on_fail`).
pub fn shortcode(ctx: &Ctx, attr: &Value, url: &str) -> Option<String> {
    let post_id_global = current_post_id(ctx);
    let mut url = url.to_string();
    if url.is_empty()
        && let Some(src) = attr.get("src").filter(|v| !php::empty(Some(v)))
    {
        url = to_php_string(src);
    }
    with_embed(ctx, |s| s.last_url = url.clone());
    if url.is_empty() {
        with_embed(ctx, |s| s.last_attr = attr.clone());
        return Some(String::new());
    }
    let rawattr = attr.clone();
    let mut attr = rf_core::util::wp_parse_args(attr, &wp_embed_defaults(ctx, &url));
    with_embed(ctx, |s| s.last_attr = attr.clone());
    let url = url.replace("&amp;", "&");
    if let Some(h) = get_embed_handler_html(ctx, &rawattr, &url) {
        return Some(h);
    }
    let (inst_post, usecache) = with_embed(ctx, |s| (s.post_id, s.usecache));
    let post_id = inst_post.filter(|i| *i > 0).or(post_id_global.filter(|i| *i > 0));
    let post_id_v = post_id.map(Value::from).unwrap_or(Value::Null);
    let key_suffix = rf_core::util::md5_hex(format!("{url}{}", rf_core::php::serialize(&attr)).as_bytes());
    let cachekey = format!("_oembed_{key_suffix}");
    let cachekey_time = format!("_oembed_time_{key_suffix}");
    let ttl = apply_filters_i64(ctx, "oembed_ttl", 86400, &[json!(url), attr.clone(), post_id_v.clone()]);
    let mut cache = String::new();
    let mut cache_time: i64 = 0;
    let cached_post_id = find_oembed_post_id(ctx, &key_suffix);
    if let Some(pid) = post_id {
        cache = rf_models::meta::get_post_meta(ctx, pid, &cachekey, true).map(|v| to_php_string(&v)).unwrap_or_default();
        let t = rf_models::meta::get_post_meta(ctx, pid, &cachekey_time, true).unwrap_or(Value::Null);
        cache_time = if truthy(&t) { value_intval(&t) } else { 0 };
    } else if let Some(cid) = cached_post_id
        && let Some(cp) = get_post(ctx, cid)
    {
        cache = cp.post_content.clone();
        cache_time = rf_l10n::strtotime(&cp.post_modified_gmt, now()).unwrap_or(0);
    }
    let cached_recently = (now() - cache_time) < ttl;
    if usecache || cached_recently {
        if cache == "{{unknown}}" {
            return maybe_make_link(ctx, &url);
        }
        if !php::empty(Some(&json!(cache))) {
            return Some(apply_filters_str(ctx, "embed_oembed_html", cache, &[json!(url), attr, post_id_v]));
        }
    }
    let discover = apply_filters(ctx, "embed_oembed_discover", json!(true), &[]);
    if let Value::Object(m) = &mut attr {
        m.insert("discover".into(), discover);
    }
    let html = wp_oembed_get(ctx, &url, &attr).filter(|h| !php::empty(Some(&json!(h))));
    if let Some(pid) = post_id {
        if let Some(h) = &html {
            let _ = rf_models::meta::update_post_meta(ctx, pid, &cachekey, json!(h), &Value::Null);
            let _ = rf_models::meta::update_post_meta(ctx, pid, &cachekey_time, json!(now()), &Value::Null);
        } else if php::empty(Some(&json!(cache))) {
            let _ = rf_models::meta::update_post_meta(ctx, pid, &cachekey, json!("{{unknown}}"), &Value::Null);
        }
    } else {
        let has_kses = has_filter_id(ctx, "content_save_pre", "wp_filter_post_kses").is_some();
        if has_kses {
            rf_formatting::kses::kses_remove_filters(ctx);
        }
        let insert = |content: &str| {
            let _ = rf_models::posts::wp_insert_post(
                ctx,
                &json!({"post_name": key_suffix, "post_status": "publish", "post_type": "oembed_cache", "post_content": content}),
                true,
            );
        };
        if let Some(h) = &html {
            if let Some(cid) = cached_post_id {
                let _ = rf_models::posts::wp_update_post(ctx, &json!({"ID": cid, "post_content": h}), true);
            } else {
                insert(h);
            }
        } else if php::empty(Some(&json!(cache))) {
            insert("{{unknown}}");
        }
        if has_kses {
            rf_formatting::kses::kses_init_filters(ctx);
        }
    }
    if let Some(h) = html {
        return Some(apply_filters_str(ctx, "embed_oembed_html", h, &[json!(url), attr, post_id_v]));
    }
    maybe_make_link(ctx, &url)
}

/// `WP_Embed::delete_oembed_caches( $post_id )`.
pub fn delete_oembed_caches(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let Some(keys) = rf_models::meta::get_post_custom_keys(ctx, post_id)? else { return Ok(()) };
    for k in keys {
        if k.starts_with("_oembed_") {
            rf_models::meta::delete_post_meta(ctx, post_id, &k, &Value::String(String::new()))?;
        }
    }
    Ok(())
}

/// `WP_Embed::cache_oembed( $post_id )`.
pub fn cache_oembed(ctx: &Ctx, post_id: u64) {
    let Some(post) = get_post(ctx, post_id) else { return };
    let types = rf_models::post_types::get_post_types(ctx, &json!({"show_ui": true}), "and");
    let types_v: Map<String, Value> = types.iter().map(|t| (t.clone(), json!(t))).collect();
    let filtered = apply_filters(ctx, "embed_cache_oembed_types", Value::Object(types_v), &[]);
    let allowed: Vec<String> = match &filtered {
        Value::Object(m) => m.values().map(to_php_string).collect(),
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        _ => Vec::new(),
    };
    if !allowed.contains(&post.post_type) {
        return;
    }
    if !post.post_content.is_empty() {
        with_embed(ctx, |s| {
            s.post_id = Some(post.id);
            s.usecache = false;
        });
        let content = run_shortcode(ctx, &post.post_content);
        autoembed(ctx, &content);
        with_embed(ctx, |s| s.usecache = true);
    }
}

static RE_AUTO_HAS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(^|[ \t\n\x0B\x0C\r]|>)https?://").unwrap());
static RE_AUTO_LINE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?im)^([ \t\n\x0B\x0C\r]*)(https?://[^ \t\n\x0B\x0C\r<>"]+)([ \t\n\x0B\x0C\r]*)$"#).unwrap());
static RE_AUTO_P: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?i)(<p(?: [^>]*)?>[ \t\n\x0B\x0C\r]*)(https?://[^ \t\n\x0B\x0C\r<>"]+)([ \t\n\x0B\x0C\r]*</p>)"#).unwrap()
});

/// `WP_Embed::autoembed( $content )`.
pub fn autoembed(ctx: &Ctx, content: &str) -> String {
    let mut content = rf_formatting::autop::wp_replace_in_html_tags(content, &[("\n", "<!-- wp-line-break -->")]);
    if RE_AUTO_HAS.is_match(&content) {
        content = RE_AUTO_LINE.replace_all(&content, |c: &regex::Captures| autoembed_callback(ctx, c)).into_owned();
        content = RE_AUTO_P.replace_all(&content, |c: &regex::Captures| autoembed_callback(ctx, c)).into_owned();
    }
    content.replace("<!-- wp-line-break -->", "\n")
}

/// `WP_Embed::autoembed_callback( $matches )`.
fn autoembed_callback(ctx: &Ctx, c: &regex::Captures) -> String {
    let old = with_embed(ctx, |s| std::mem::replace(&mut s.linkifunknown, false));
    let ret = shortcode(ctx, &json!([]), &c[2]).unwrap_or_default();
    with_embed(ctx, |s| s.linkifunknown = old);
    format!("{}{}{}", &c[1], ret, &c[3])
}

/// `WP_Embed::maybe_make_link( $url )` — `None` for `false`.
pub fn maybe_make_link(ctx: &Ctx, url: &str) -> Option<String> {
    let (rf, linkify) = with_embed(ctx, |s| (s.return_false_on_fail, s.linkifunknown));
    if rf {
        return None;
    }
    let output = if linkify { format!("<a href=\"{}\">{}</a>", esc_url(ctx, url), esc_html(ctx, url)) } else { url.to_string() };
    let v = apply_filters(ctx, "embed_maybe_make_link", json!(output), &[json!(url)]);
    match v {
        Value::Bool(false) => None,
        other => Some(to_php_string(&other)),
    }
}

/// Install the embed hooks (`WP_Embed::__construct()` and the embed.php defaults).
pub(crate) fn register(b: &mut AppBuilder) {
    rf_formatting::shortcodes::register_shortcode(b, "embed", |_, _, _, _| String::new());
    for tag in ["the_content", "widget_text_content", "widget_block_content"] {
        b.hooks.add_filter(tag, "WP_Embed::run_shortcode", 8, |ctx, v, _| json!(run_shortcode(ctx, &to_php_string(&v))));
        b.hooks.add_filter(tag, "WP_Embed::autoembed", 8, |ctx, v, _| json!(autoembed(ctx, &to_php_string(&v))));
    }
    for tag in ["edit_form_advanced", "edit_page_form"] {
        b.hooks.add_action(tag, "WP_Embed::maybe_run_ajax_cache", 10, |ctx, _| maybe_run_ajax_cache(ctx));
    }
    b.hooks.add_filter("the_content_feed", "_oembed_filter_feed_content", 10, |_, v, _| json!(_oembed_filter_feed_content(&to_php_string(&v))));
    b.hooks.add_filter("pre_option_embed_autourls", "__return_true", 10, |_, _, _| json!(true));
    b.hooks.add_action("wp_head", "wp_oembed_add_discovery_links", 4, |ctx, _| wp_oembed_add_discovery_links(ctx));
    b.hooks.add_action("wp_head", "wp_oembed_add_discovery_links", 10, |ctx, _| wp_oembed_add_discovery_links(ctx));
    b.hooks.add_action("wp_head", "wp_oembed_add_host_js", 10, |ctx, _| wp_oembed_add_host_js(ctx));
    b.hooks.add_filter("embed_oembed_html", "wp_maybe_enqueue_oembed_host_js", 10, |ctx, v, _| {
        json!(wp_maybe_enqueue_oembed_host_js(ctx, &to_php_string(&v)))
    });
    b.hooks.add_filter("excerpt_more", "wp_embed_excerpt_more", 20, |ctx, v, _| json!(wp_embed_excerpt_more(ctx, &to_php_string(&v))));
    b.hooks.add_filter("the_excerpt_embed", "wp_embed_excerpt_attachment", 10, |ctx, v, _| {
        let s = to_php_string(&v);
        json!(wp_embed_excerpt_attachment(ctx, &s).unwrap_or(s))
    });
    b.hooks.add_filter("oembed_dataparse", "wp_filter_oembed_iframe_title_attribute", 5, |ctx, v, a| {
        let data = a.first().cloned().unwrap_or(Value::Null);
        let url = a.get(1).map(to_php_string).unwrap_or_default();
        wp_filter_oembed_iframe_title_attribute(ctx, v, &data, &url)
    });
    b.hooks.add_filter("oembed_dataparse", "wp_filter_oembed_result", 10, |ctx, v, a| {
        let data = a.first().cloned().unwrap_or(Value::Null);
        let url = a.get(1).map(to_php_string).unwrap_or_default();
        wp_filter_oembed_result(ctx, v, &data, &url)
    });
    // WP_oEmbed::__construct() adds _strip_newlines once the object exists (after the
    // default-filters.php callbacks of the same priority).
    b.hooks.add_filter("oembed_dataparse", "WP_oEmbed::_strip_newlines", 10, |_, v, _| match v {
        Value::String(s) => json!(oembed::_strip_newlines(&s)),
        other => other,
    });
    b.hooks.add_filter("oembed_response_data", "get_oembed_response_data_rich", 10, |ctx, v, a| {
        let post_id = a.first().and_then(|p| p.get("ID")).map(value_intval).unwrap_or(0).max(0) as u64;
        let w = a.get(1).map(value_intval).unwrap_or(0);
        let h = a.get(2).map(value_intval).unwrap_or(0);
        get_oembed_response_data_rich(ctx, v, post_id, w, h)
    });
    b.hooks.add_filter("pre_oembed_result", "wp_filter_pre_oembed_result", 10, |ctx, v, a| {
        let url = a.first().map(to_php_string).unwrap_or_default();
        let args = a.get(1).cloned().unwrap_or(Value::Null);
        wp_filter_pre_oembed_result(ctx, v, &url, &args)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ireplace() {
        assert_eq!(str_ireplace("<IFRAME a><iframe b>", "<iframe ", "<iframe t "), "<iframe t a><iframe t b>");
    }
}
