//! Integration points filled by crates rf-blocks cannot depend on (rf-formatting, rf-html,
//! rf-models, rf-query, rf-theme ...). Each is optional; rf-blocks falls back to a
//! documented minimal behavior when a hook point is not installed.
//!
//! Install at boot: `b.registry::<BlockHookPoints>().kses_post = Some(Arc::new(...))`.

use rf_core::{Ctx, Value};
use once_cell::sync::Lazy;
use regex::Regex;
use std::sync::Arc;

/// `fn(ctx, text) -> text` style callback.
pub type TextFn = Arc<dyn Fn(&Ctx, &str) -> String + Send + Sync>;

/// Replacement for `WP_Block::replace_html()` provided by the HTML API crate:
/// `(ctx, block_content, attribute_schema, source_value, inner_block_offsets) -> new content`.
pub type ReplaceHtmlFn = Arc<dyn Fn(&Ctx, &str, &Value, &Value, &[usize]) -> String + Send + Sync>;

/// `fn(ctx) -> String` callback (e.g. `get_stylesheet()`).
pub type CtxStringFn = Arc<dyn Fn(&Ctx) -> String + Send + Sync>;
/// `fn(ctx) -> Value` callback (e.g. the global post).
pub type CtxValueFn = Arc<dyn Fn(&Ctx) -> Value + Send + Sync>;
/// `fn(ctx, value)` callback (e.g. assigning the global post).
pub type CtxSetValueFn = Arc<dyn Fn(&Ctx, Value) + Send + Sync>;
/// `get_post( $id )`.
pub type GetPostFn = Arc<dyn Fn(&Ctx, i64) -> Value + Send + Sync>;
/// `get_post_meta( $post_id, $key, true )`.
pub type GetPostMetaFn = Arc<dyn Fn(&Ctx, i64, &str) -> String + Send + Sync>;
/// Loads a pattern file's content.
pub type LoadPatternFileFn = Arc<dyn Fn(&Ctx, &std::path::Path) -> Option<String> + Send + Sync>;

/// Optional implementations of WordPress functions living in other crates.
#[derive(Default, Clone)]
pub struct BlockHookPoints {
    /// `wp_kses_post()` (rf-formatting). Fallback: identity.
    pub kses_post: Option<TextFn>,
    /// `safecss_filter_attr()` (rf-formatting). Fallback: identity.
    pub safecss_filter_attr: Option<TextFn>,
    /// `sanitize_text_field()` (rf-formatting). Fallback: a minimal port (strip tags,
    /// collapse whitespace, trim, remove percent-encoded octets).
    pub sanitize_text_field: Option<TextFn>,
    /// `esc_url()` (rf-formatting), used for URL attributes in the bindings fallback.
    /// Fallback: [`esc_url`]'s minimal port (protocol allow-list, character filter,
    /// `&` → `&#038;`; no IPv6 bracket handling, a reduced named-entity list).
    pub esc_url: Option<TextFn>,
    /// `wp_interactivity_process_directives()` (rf-html Interactivity API SSR).
    /// Fallback: identity.
    pub interactivity_process_directives: Option<TextFn>,
    /// `wpautop()` (rf-formatting) — needed by `_restore_wpautop_hook()` to re-add the
    /// filter it removed. See [`crate::register_the_content_wpautop`].
    pub wpautop: Option<TextFn>,
    /// `WP_Block::replace_html()` using the real HTML API (rf-html). Fallback: a minimal
    /// local tag scanner.
    pub bindings_replace_html: Option<ReplaceHtmlFn>,
    /// `get_stylesheet()` (rf-theme). Fallback: `apply_filters( 'stylesheet',
    /// get_option( 'stylesheet' ) )`.
    pub get_stylesheet: Option<CtxStringFn>,
    /// `get_post()` for the current global post as a WP_Post-like value (rf-query), used
    /// as the default block hooks context. Fallback: null.
    pub current_post: Option<CtxValueFn>,
    /// Assigns the global `$post` (rf-query), the counterpart of `current_post`.
    /// `WP_Block::render()` saves the global post before a dynamic render callback and
    /// restores it afterwards (`$post = $global_post;`) when both are installed.
    pub set_current_post: Option<CtxSetValueFn>,
    /// `get_post( $id )` as a WP_Post-like value (rf-models), used by
    /// `update_ignored_hooked_blocks_postmeta()`. Fallback: null.
    pub get_post: Option<GetPostFn>,
    /// `get_post_meta( $post_id, $key, true )` as a string (rf-models), used for
    /// `_wp_ignored_hooked_blocks`. Fallback: empty string.
    pub get_post_meta: Option<GetPostMetaFn>,
    /// Load the content of a pattern file (`filePath`), e.g. execute-free rendering of a
    /// theme `patterns/*.php` file (rf-theme). Fallback: read `.html` files verbatim and
    /// `.php` files with their leading PHP header block removed.
    pub load_pattern_file: Option<LoadPatternFileFn>,
    /// The script loader's queues (`wp_styles()->queue`, `wp_scripts()->queue`,
    /// `wp_script_modules()` — rf-assets). When installed, the block asset functions
    /// ([`crate::enqueue_block_style`] …) enqueue into them right away, as
    /// `wp_enqueue_style()` does in WordPress, so block assets keep their place among the
    /// assets other code enqueues while rendering (shortcodes, embeds). Fallback: the
    /// per-request [`crate::BlockAssetsUsed`] queues only, merged by the caller.
    pub asset_queue: Option<Arc<dyn BlockAssetQueue>>,
}

/// Kind of a block asset handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockAssetKind {
    Style,
    Script,
    ScriptModule,
}

/// Access to the script loader's queues (see [`BlockHookPoints::asset_queue`]).
pub trait BlockAssetQueue: Send + Sync {
    /// Whether the handle is in the queue (`in_array( $handle, $queue, true )`).
    fn is_enqueued(&self, ctx: &Ctx, kind: BlockAssetKind, handle: &str) -> bool;
    /// `wp_enqueue_style( $handle )` / `wp_enqueue_script( $handle )` /
    /// `wp_enqueue_script_module( $id )`.
    fn enqueue(&self, ctx: &Ctx, kind: BlockAssetKind, handle: &str);
    /// `wp_dequeue_style( $handle )` / `wp_dequeue_script( $handle )` /
    /// `wp_dequeue_script_module( $id )`.
    fn dequeue(&self, ctx: &Ctx, kind: BlockAssetKind, handle: &str);
}

pub(crate) fn asset_queue(ctx: &Ctx) -> Option<&Arc<dyn BlockAssetQueue>> {
    hook_points(ctx).and_then(|h| h.asset_queue.as_ref())
}

pub(crate) fn hook_points(ctx: &Ctx) -> Option<&BlockHookPoints> {
    ctx.reg::<BlockHookPoints>()
}

/// `wp_kses_post()` via the hook point (identity fallback).
pub fn kses_post(ctx: &Ctx, s: &str) -> String {
    match hook_points(ctx).and_then(|h| h.kses_post.as_ref()) {
        Some(f) => f(ctx, s),
        None => s.to_string(),
    }
}

/// `safecss_filter_attr()` via the hook point (identity fallback).
pub fn safecss_filter_attr(ctx: &Ctx, s: &str) -> String {
    match hook_points(ctx).and_then(|h| h.safecss_filter_attr.as_ref()) {
        Some(f) => f(ctx, s),
        None => s.to_string(),
    }
}

static RE_SCRIPT_STYLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?is)<(script|style)[^>]*?>.*?</(script|style)>").expect("valid regex"));
static RE_TAGS: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]*>").expect("valid regex"));
static RE_WS: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t ]+").expect("valid regex"));
static RE_PCT: Lazy<Regex> = Lazy::new(|| Regex::new(r"%[a-fA-F0-9]{2}").expect("valid regex"));

/// `sanitize_text_field()` via the hook point, with a minimal fallback port.
pub fn sanitize_text_field(ctx: &Ctx, s: &str) -> String {
    if let Some(f) = hook_points(ctx).and_then(|h| h.sanitize_text_field.as_ref()) {
        return f(ctx, s);
    }
    let mut filtered = s.to_string();
    if filtered.contains('<') {
        // wp_strip_all_tags() approximation: drop script/style contents and all tags.
        filtered = RE_SCRIPT_STYLE.replace_all(&filtered, "").into_owned();
        filtered = RE_TAGS.replace_all(&filtered, "").into_owned();
    }
    filtered = RE_WS.replace_all(&filtered, " ").into_owned();
    filtered = filtered.trim().to_string();
    while RE_PCT.is_match(&filtered) {
        filtered = RE_PCT.replace_all(&filtered, "").into_owned();
    }
    filtered.trim().to_string()
}

/// `wp_allowed_protocols()` defaults.
const ALLOWED_PROTOCOLS: &[&str] = &[
    "http", "https", "ftp", "ftps", "mailto", "news", "irc", "irc6", "ircs", "gopher", "nntp", "feed", "telnet", "mms", "rtsp", "sms", "svn", "tel", "fax", "xmpp", "webcal", "urn",
];

/// Named entities kept by the fallback `wp_kses_normalize_entities()` (subset of
/// `$allowedentitynames`).
const KEPT_ENTITIES: &[&str] = &["amp", "lt", "gt", "quot", "apos", "nbsp", "copy", "reg", "hellip", "mdash", "ndash", "lsquo", "rsquo", "ldquo", "rdquo", "laquo", "raquo"];

static RE_NAMED: Lazy<Regex> = Lazy::new(|| Regex::new(r"&amp;([A-Za-z]{2,8}[0-9]{0,2});").expect("valid regex"));
static RE_DEC: Lazy<Regex> = Lazy::new(|| Regex::new(r"&amp;#(0*[0-9]{1,7});").expect("valid regex"));
static RE_HEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"&amp;#[Xx](0*[0-9A-Fa-f]{1,6});").expect("valid regex"));
static RE_PHP_FILE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z0-9-]+?\.php").expect("valid regex"));

fn valid_unicode(i: u32) -> bool {
    i == 0x9 || i == 0xa || i == 0xd || (0x20..=0xd7ff).contains(&i) || (0xe000..=0xfffd).contains(&i) || (0x10000..=0x10ffff).contains(&i)
}

/// Minimal `wp_kses_normalize_entities()` (HTML context).
fn kses_normalize_entities(s: &str) -> String {
    let s = s.replace('&', "&amp;");
    let s = RE_NAMED.replace_all(&s, |c: &regex::Captures| if KEPT_ENTITIES.contains(&&c[1]) { format!("&{};", &c[1]) } else { format!("&amp;{};", &c[1]) });
    let s = RE_DEC.replace_all(&s, |c: &regex::Captures| {
        let n: u32 = c[1].parse().unwrap_or(u32::MAX);
        if valid_unicode(n) { format!("&#{:0>3};", c[1].trim_start_matches('0')) } else { format!("&amp;#{};", &c[1]) }
    });
    RE_HEX
        .replace_all(&s, |c: &regex::Captures| {
            let n = u32::from_str_radix(&c[1], 16).unwrap_or(u32::MAX);
            if valid_unicode(n) { format!("&#x{};", c[1].trim_start_matches('0')) } else { format!("&amp;#x{};", &c[1]) }
        })
        .into_owned()
}

/// Minimal `wp_kses_bad_protocol()`: the scheme before the first `:` must be allowed.
fn kses_bad_protocol(url: &str) -> String {
    let mut content = url.to_string();
    for _ in 0..6 {
        let original = content.clone();
        if let Some((scheme, rest)) = content.split_once(':')
            && !scheme.contains("/?") {
                let scheme: String = scheme.chars().filter(|c| !c.is_whitespace() && *c != '\0').collect::<String>().to_lowercase();
                let protocol = if ALLOWED_PROTOCOLS.contains(&scheme.as_str()) { format!("{scheme}:") } else { String::new() };
                content = format!("{protocol}{}", rest.trim());
            }
        if content == original {
            break;
        }
    }
    content
}

/// `esc_url( $url )` via the hook point, with a minimal fallback port (see
/// [`BlockHookPoints::esc_url`]).
pub fn esc_url(ctx: &Ctx, url: &str) -> String {
    if let Some(f) = hook_points(ctx).and_then(|h| h.esc_url.as_ref()) {
        return f(ctx, url);
    }
    if url.is_empty() {
        return String::new();
    }
    let mut u = url.trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0B']).replace(' ', "%20");
    // `preg_replace( '|[^a-z0-9-~+_.?#=!&;,/:%@$\|*\'()\[\]\x80-\xff]|i', '', $url )`:
    // a byte filter that keeps every non-ASCII byte, so UTF-8 stays intact.
    u.retain(|c| !c.is_ascii() || c.is_ascii_alphanumeric() || "-~+_.?#=!&;,/:%@$|*'()[]".contains(c));
    if u.is_empty() {
        return u;
    }
    if !u.to_ascii_lowercase().starts_with("mailto:") {
        loop {
            let next = u.replace("%0d", "").replace("%0a", "").replace("%0D", "").replace("%0A", "");
            if next == u {
                break;
            }
            u = next;
        }
    }
    u = u.replace(";//", "://");
    if !u.contains(':') && !u.starts_with(['/', '#', '?']) && !RE_PHP_FILE.is_match(&u) {
        u = format!("http://{u}");
    }
    u = kses_normalize_entities(&u).replace("&amp;", "&#038;").replace('\'', "&#039;");
    let good = if u.starts_with('/') {
        u.clone()
    } else {
        let g = kses_bad_protocol(&u);
        if g.to_lowercase() != u.to_lowercase() {
            return String::new();
        }
        g
    };
    rf_core::hooks::apply_filters_str(ctx, "clean_url", good, &[Value::String(url.to_string()), Value::String("display".into())])
}

/// `get_stylesheet()` via the hook point or the `stylesheet` option.
pub fn get_stylesheet(ctx: &Ctx) -> String {
    if let Some(f) = hook_points(ctx).and_then(|h| h.get_stylesheet.as_ref()) {
        return f(ctx);
    }
    let opt = if ctx.app.has_db() { rf_core::options::get_option_str(ctx, "stylesheet") } else { String::new() };
    rf_core::hooks::apply_filters_str(ctx, "stylesheet", opt, &[])
}

/// Runs `f` and then restores the global `$post` to its value before the call, like
/// `WP_Block::render()` does around render callbacks. A no-op wrapper unless both
/// `current_post` and `set_current_post` are installed.
pub fn preserving_global_post<T>(ctx: &Ctx, f: impl FnOnce() -> T) -> T {
    let Some(hp) = hook_points(ctx) else { return f() };
    let (Some(get), Some(set)) = (hp.current_post.clone(), hp.set_current_post.clone()) else { return f() };
    let global_post = get(ctx);
    let r = f();
    set(ctx, global_post);
    r
}

/// `get_post()` (the global post) via the hook point, as a value; null fallback.
pub fn current_post(ctx: &Ctx) -> Value {
    match hook_points(ctx).and_then(|h| h.current_post.as_ref()) {
        Some(f) => f(ctx),
        None => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_url_fallback() {
        let ctx = Ctx::cli(rf_core::testing::offline_app());
        // Expected values from wp-php `esc_url()`.
        assert_eq!(esc_url(&ctx, "https://e.com/a b.jpg?x=1&y=\"2\""), "https://e.com/a%20b.jpg?x=1&#038;y=2");
        assert_eq!(esc_url(&ctx, "javascript:alert(1)"), "");
        assert_eq!(esc_url(&ctx, "example.com/x?a=1&amp;b='c'"), "http://example.com/x?a=1&#038;b=&#039;c&#039;");
        assert_eq!(esc_url(&ctx, "/rel/päth#frag"), "/rel/päth#frag");
        assert_eq!(esc_url(&ctx, "HTTPS://E.com/%0d%0Ax"), "https://E.com/x");
        assert_eq!(esc_url(&ctx, "mailto:a@b.c"), "mailto:a@b.c");
        assert_eq!(esc_url(&ctx, "index.php?p=1"), "index.php?p=1");
    }
}
