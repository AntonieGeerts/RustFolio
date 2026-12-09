//! `get_bloginfo()` / `bloginfo()` (general-template.php) and `get_bloginfo_rss()` /
//! `bloginfo_rss()` (feed.php), with every `$show` key of WordPress 7.1.5.
//!
//! Parts that belong to later crates are pluggable through the [`BloginfoProviders`]
//! registry slot; each has a WordPress-exact default for a plain install:
//!
//! | slot | WordPress function | default |
//! |---|---|---|
//! | `get_feed_link` | `get_feed_link( $feed )` (rf-query / rf-rewrite) | [`get_feed_link_default`]: `WP_Rewrite` feed permastructs from `permalink_structure`, `feed_link` filter |
//! | `get_stylesheet_uri` | `get_stylesheet_uri()` (rf-theme) | `content_url( 'themes' )`-based port with `stylesheet`, `theme_root_uri`, `stylesheet_directory_uri`, `stylesheet_uri` filters |
//! | `get_stylesheet_directory_uri` | `get_stylesheet_directory_uri()` (rf-theme) | as above |
//! | `get_template_directory_uri` | `get_template_directory_uri()` (rf-theme) | as above with `template` / `template_directory_uri` |
//! | `determine_locale` | `determine_locale()` (rf-l10n) | `get_locale()` port (`pre_get_locale`, `WPLANG`, `locale`) + `determine_locale` filter |
//! | `is_rtl` | `is_rtl()` (rf-l10n) | `false` |
//! | `strip_tags` | `strip_tags()` (rf-formatting) | port of `php_strip_tags_ex()` |
//! | `convert_chars` | `convert_chars()` (rf-formatting) | port |
//!
//! `__( 'html_lang_attribute' )` goes through [`crate::l10n`].

use crate::hooks::{apply_filters, apply_filters_str};
use crate::options::get_option_str;
use crate::php::to_php_string;
use crate::{Ctx, Value, json};
use std::sync::Arc;

type StrFn = Arc<dyn Fn(&Ctx) -> String + Send + Sync>;
type FeedFn = Arc<dyn Fn(&Ctx, &str) -> String + Send + Sync>;
type TextFn = Arc<dyn Fn(&str) -> String + Send + Sync>;
type BoolFn = Arc<dyn Fn(&Ctx) -> bool + Send + Sync>;

/// Implementations owned by later crates (see the module docs). Fill at boot:
/// `b.registry::<rf_core::bloginfo::BloginfoProviders>().get_feed_link = Some(Arc::new(...))`.
#[derive(Default, Clone)]
pub struct BloginfoProviders {
    pub get_feed_link: Option<FeedFn>,
    pub get_stylesheet_uri: Option<StrFn>,
    pub get_stylesheet_directory_uri: Option<StrFn>,
    pub get_template_directory_uri: Option<StrFn>,
    pub determine_locale: Option<StrFn>,
    pub is_rtl: Option<BoolFn>,
    pub strip_tags: Option<TextFn>,
    pub convert_chars: Option<TextFn>,
}

fn providers(ctx: &Ctx) -> Option<&BloginfoProviders> {
    ctx.reg::<BloginfoProviders>()
}

/// `get_bloginfo( $show, $filter )`. `filter == "display"` applies `bloginfo_url` (for
/// keys containing `url`, `directory` or `home`) or `bloginfo`; anything else is raw.
pub fn get_bloginfo(ctx: &Ctx, show: &str, filter: &str) -> String {
    let output = match show {
        "home" | "siteurl" => {
            tracing::debug!("_deprecated_argument: get_bloginfo( '{show}' ) is deprecated since 2.2.0; use 'url'.");
            crate::links::home_url(ctx, "")
        }
        "url" => crate::links::home_url(ctx, ""),
        "wpurl" => crate::links::site_url(ctx, ""),
        "description" => get_option_str(ctx, "blogdescription"),
        "rdf_url" => get_feed_link(ctx, "rdf"),
        "rss_url" => get_feed_link(ctx, "rss"),
        "rss2_url" => get_feed_link(ctx, "rss2"),
        "atom_url" => get_feed_link(ctx, "atom"),
        "comments_atom_url" => get_feed_link(ctx, "comments_atom"),
        "comments_rss2_url" => get_feed_link(ctx, "comments_rss2"),
        "pingback_url" => crate::links::site_url(ctx, "xmlrpc.php"),
        "stylesheet_url" => get_stylesheet_uri(ctx),
        "stylesheet_directory" => get_stylesheet_directory_uri(ctx),
        "template_directory" | "template_url" => get_template_directory_uri(ctx),
        "admin_email" => get_option_str(ctx, "admin_email"),
        "charset" => {
            let c = get_option_str(ctx, "blog_charset");
            if c.is_empty() { "UTF-8".to_string() } else { c }
        }
        "html_type" => get_option_str(ctx, "html_type"),
        "version" => crate::WP_VERSION.to_string(),
        "language" => {
            let t = crate::l10n::__(ctx, "html_lang_attribute", "default");
            if t == "html_lang_attribute" || t.bytes().any(|c| !(c.is_ascii_alphanumeric() || c == b'-')) {
                determine_locale(ctx).replace('_', "-")
            } else {
                t
            }
        }
        "text_direction" => {
            tracing::debug!("_deprecated_argument: get_bloginfo( 'text_direction' ) is deprecated since 2.2.0; use is_rtl().");
            if is_rtl(ctx) { "rtl".to_string() } else { "ltr".to_string() }
        }
        _ => get_option_str(ctx, "blogname"),
    };
    if filter != "display" {
        return output;
    }
    if show.contains("url") || show.contains("directory") || show.contains("home") {
        to_php_string(&apply_filters(ctx, "bloginfo_url", json!(output), &[json!(show)]))
    } else {
        to_php_string(&apply_filters(ctx, "bloginfo", json!(output), &[json!(show)]))
    }
}

/// `get_language_attributes( $doctype )` (general-template.php): `dir="rtl"` for RTL
/// locales, then `lang` (`text/html` sites or the `html` doctype) and/or `xml:lang`
/// (other `html_type`s or the `xhtml` doctype) from `get_bloginfo( 'language' )`, through
/// the `language_attributes` filter. The one implementation shared by the login, admin,
/// embed and template-canvas pages.
pub fn get_language_attributes(ctx: &Ctx, doctype: &str) -> String {
    let mut attributes: Vec<String> = Vec::new();
    if is_rtl(ctx) {
        attributes.push("dir=\"rtl\"".to_string());
    }
    let lang = get_bloginfo(ctx, "language", "raw");
    if !lang.is_empty() {
        let html_type = get_option_str(ctx, "html_type");
        // esc_attr(): _wp_specialchars() + the `attribute_escape` filter.
        let esc = apply_filters_str(ctx, "attribute_escape", crate::escape::esc_attr(&lang), &[json!(lang)]);
        if html_type == "text/html" || doctype == "html" {
            attributes.push(format!("lang=\"{esc}\""));
        }
        if html_type != "text/html" || doctype == "xhtml" {
            attributes.push(format!("xml:lang=\"{esc}\""));
        }
    }
    apply_filters_str(ctx, "language_attributes", attributes.join(" "), &[json!(doctype)])
}

/// `language_attributes( $doctype )`: echoes [`get_language_attributes`].
pub fn language_attributes(ctx: &Ctx, doctype: &str) {
    ctx.echo(&get_language_attributes(ctx, doctype));
}

/// `bloginfo( $show )`: echoes `get_bloginfo( $show, 'display' )`.
pub fn bloginfo(ctx: &Ctx, show: &str) {
    ctx.echo(&get_bloginfo(ctx, show, "display"));
}

/// `get_bloginfo_rss( $show )`: `convert_chars( strip_tags( get_bloginfo( $show ) ) )`
/// through the `get_bloginfo_rss` filter.
pub fn get_bloginfo_rss(ctx: &Ctx, show: &str) -> String {
    let info = strip_tags(ctx, &get_bloginfo(ctx, show, "raw"));
    let info = convert_chars(ctx, &info);
    apply_filters_str(ctx, "get_bloginfo_rss", info, &[json!(show)])
}

/// What `bloginfo_rss( $show )` echoes (`bloginfo_rss` filter over [`get_bloginfo_rss`]).
pub fn bloginfo_rss_string(ctx: &Ctx, show: &str) -> String {
    apply_filters_str(ctx, "bloginfo_rss", get_bloginfo_rss(ctx, show), &[json!(show)])
}

/// `bloginfo_rss( $show )`: echoes [`bloginfo_rss_string`].
pub fn bloginfo_rss(ctx: &Ctx, show: &str) {
    ctx.echo(&bloginfo_rss_string(ctx, show));
}

/// `get_feed_link( $feed )` through [`BloginfoProviders::get_feed_link`], else
/// [`get_feed_link_default`].
pub fn get_feed_link(ctx: &Ctx, feed: &str) -> String {
    match providers(ctx).and_then(|p| p.get_feed_link.clone()) {
        Some(f) => f(ctx, feed),
        None => get_feed_link_default(ctx, feed),
    }
}

/// `get_default_feed()` (filter `default_feed`; `rss` means `rss2`).
pub fn get_default_feed(ctx: &Ctx) -> String {
    let f = apply_filters_str(ctx, "default_feed", "rss2", &[]);
    if f == "rss" { "rss2".to_string() } else { f }
}

/// `get_feed_link( $feed )` for the default `WP_Rewrite` (no custom bases): pretty
/// permalinks use `[index.php/]feed/%feed%` / `[index.php/]comments/feed/%feed%`, plain
/// permalinks `?feed=`. Filters `default_feed`, `user_trailingslashit`, `feed_link`.
pub fn get_feed_link_default(ctx: &Ctx, feed: &str) -> String {
    let structure = get_option_str(ctx, "permalink_structure");
    let mut feed = feed.to_string();
    let output = if !structure.is_empty() {
        let root = if structure.trim_start_matches('/').starts_with("index.php") { "index.php/" } else { "" };
        let mut permalink = format!("{root}feed/%feed%");
        if feed.contains("comments_") {
            feed = feed.replace("comments_", "");
            permalink = format!("{root}comments/feed/%feed%");
        }
        if get_default_feed(ctx) == feed {
            feed.clear();
        }
        let permalink = permalink.replace("%feed%", &feed);
        let permalink = collapse_slashes(&format!("/{permalink}"));
        let slashed = if structure.ends_with('/') {
            crate::util::trailingslashit(&permalink)
        } else {
            crate::util::untrailingslashit(&permalink)
        };
        let slashed = apply_filters_str(ctx, "user_trailingslashit", slashed, &[json!("feed")]);
        crate::links::home_url(ctx, &slashed)
    } else {
        if feed.is_empty() {
            feed = get_default_feed(ctx);
        }
        if feed.contains("comments_") {
            feed = feed.replace("comments_", "comments-");
        }
        crate::links::home_url(ctx, &format!("?feed={feed}"))
    };
    apply_filters_str(ctx, "feed_link", output, &[json!(feed)])
}

fn collapse_slashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    out
}

/// `get_stylesheet()` (filter `stylesheet`).
pub fn get_stylesheet(ctx: &Ctx) -> String {
    apply_filters_str(ctx, "stylesheet", get_option_str(ctx, "stylesheet"), &[])
}

/// `get_template()` (filter `template`).
pub fn get_template(ctx: &Ctx) -> String {
    apply_filters_str(ctx, "template", get_option_str(ctx, "template"), &[])
}

/// `get_theme_root_uri( $stylesheet_or_template )` for the single default theme root
/// (`content_url( '/themes' )`, filter `theme_root_uri`).
pub fn get_theme_root_uri_default(ctx: &Ctx, stylesheet_or_template: &str) -> String {
    let uri = crate::links::content_url(ctx, if stylesheet_or_template.is_empty() { "themes" } else { "/themes" });
    apply_filters_str(
        ctx,
        "theme_root_uri",
        uri,
        &[json!(get_option_str(ctx, "siteurl")), json!(stylesheet_or_template)],
    )
}

fn theme_dir_uri(ctx: &Ctx, slug: &str, filter: &str) -> String {
    let enc = crate::util::rawurlencode(slug).replace("%2F", "/");
    let root = get_theme_root_uri_default(ctx, &enc);
    let dir = format!("{root}/{enc}");
    apply_filters_str(ctx, filter, dir, &[json!(enc), json!(root)])
}

/// `get_stylesheet_directory_uri()` (provider or default port).
pub fn get_stylesheet_directory_uri(ctx: &Ctx) -> String {
    match providers(ctx).and_then(|p| p.get_stylesheet_directory_uri.clone()) {
        Some(f) => f(ctx),
        None => theme_dir_uri(ctx, &get_stylesheet(ctx), "stylesheet_directory_uri"),
    }
}

/// `get_template_directory_uri()` (provider or default port).
pub fn get_template_directory_uri(ctx: &Ctx) -> String {
    match providers(ctx).and_then(|p| p.get_template_directory_uri.clone()) {
        Some(f) => f(ctx),
        None => theme_dir_uri(ctx, &get_template(ctx), "template_directory_uri"),
    }
}

/// `get_stylesheet_uri()` (provider or default port; filter `stylesheet_uri`).
pub fn get_stylesheet_uri(ctx: &Ctx) -> String {
    match providers(ctx).and_then(|p| p.get_stylesheet_uri.clone()) {
        Some(f) => f(ctx),
        None => {
            let dir = get_stylesheet_directory_uri(ctx);
            apply_filters_str(ctx, "stylesheet_uri", format!("{dir}/style.css"), &[json!(dir)])
        }
    }
}

/// `get_locale()` for a single site: `pre_get_locale`, `WPLANG` constant, the `WPLANG`
/// option, `en_US`, filter `locale`.
pub fn get_locale_default(ctx: &Ctx) -> String {
    let pre = apply_filters(ctx, "pre_get_locale", Value::Null, &[]);
    if let Value::String(s) = &pre
        && !s.is_empty()
    {
        return s.clone();
    }
    let mut locale = ctx.cfg().constant("WPLANG").unwrap_or("").to_string();
    let db = crate::options::get_option(ctx, "WPLANG");
    if db != Value::Bool(false) {
        locale = to_php_string(&db);
    }
    if locale.is_empty() || locale == "0" {
        locale = "en_US".into();
    }
    apply_filters_str(ctx, "locale", locale, &[])
}

/// `determine_locale()` (provider, else [`get_locale_default`] with the
/// `pre_determine_locale` / `determine_locale` filters).
pub fn determine_locale(ctx: &Ctx) -> String {
    if let Some(f) = providers(ctx).and_then(|p| p.determine_locale.clone()) {
        return f(ctx);
    }
    let pre = apply_filters(ctx, "pre_determine_locale", Value::Null, &[]);
    if let Value::String(s) = &pre
        && !s.is_empty()
    {
        return s.clone();
    }
    let l = get_locale_default(ctx);
    apply_filters_str(ctx, "determine_locale", l, &[])
}

/// `is_rtl()` (provider, else `false`).
pub fn is_rtl(ctx: &Ctx) -> bool {
    providers(ctx).and_then(|p| p.is_rtl.clone()).is_some_and(|f| f(ctx))
}

fn strip_tags(ctx: &Ctx, s: &str) -> String {
    match providers(ctx).and_then(|p| p.strip_tags.clone()) {
        Some(f) => f(s),
        None => php_strip_tags(s),
    }
}

fn convert_chars(ctx: &Ctx, s: &str) -> String {
    match providers(ctx).and_then(|p| p.convert_chars.clone()) {
        Some(f) => f(s),
        None => convert_chars_default(s),
    }
}

/// `convert_chars( $content )`: `preg_replace( '/&([^#])(?![a-z1-4]{1,8};)/i', '&#038;$1', $content )`.
pub fn convert_chars_default(content: &str) -> String {
    if !content.contains('&') {
        return content.to_string();
    }
    let b = content.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len() + 8);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'&' && i + 1 < b.len() && b[i + 1] != b'#' {
            let la = i + 2;
            let mut run = 0;
            while la + run < b.len() && run < 9 && (b[la + run].is_ascii_alphabetic() || (b'1'..=b'4').contains(&b[la + run])) {
                run += 1;
            }
            let entity = (1..=8).contains(&run) && b.get(la + run) == Some(&b';');
            if !entity {
                out.extend_from_slice(b"&#038;");
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn is_c_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn to_string(b: Vec<u8>) -> String {
    match String::from_utf8(b) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

/// PHP `strip_tags( $s )` without allowed tags (port of `php_strip_tags_ex()`).
pub fn php_strip_tags(s: &str) -> String {
    let buf = s.as_bytes();
    let end = buf.len();
    let at = |i: usize| -> u8 { if i < end { buf[i] } else { 0 } };
    let mut out: Vec<u8> = Vec::with_capacity(end);
    let mut p = 0usize;
    let mut depth: i32 = 0;
    let mut in_q: u8 = 0;
    let mut state = 0u8;
    let mut lc: u8 = 0;
    let mut br: i32 = 0;
    let mut is_xml = false;

    while p < end {
        let c = buf[p];
        match state {
            0 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_c_space(at(p + 1)) {
                        out.push(c);
                    } else {
                        lc = b'<';
                        state = 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        out.push(c);
                    }
                }
                _ => out.push(c),
            },
            1 => match c {
                0 => {}
                b'<' => {
                    if in_q != 0 {
                    } else if is_c_space(at(p + 1)) {
                        // reg_char_1: nothing (no allowed tags)
                    } else {
                        depth += 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        lc = b'>';
                        if is_xml && p >= 1 && buf[p - 1] == b'-' {
                            // stay in state 1
                        } else {
                            in_q = 0;
                            state = 0;
                            is_xml = false;
                        }
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'!' => {
                    if p >= 1 && buf[p - 1] == b'<' {
                        state = 3;
                        lc = c;
                    }
                }
                b'?' if p >= 1 && buf[p - 1] == b'<' => {
                    br = 0;
                    state = 2;
                }
                _ => {}
            },
            2 => match c {
                b'(' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b'(';
                        br += 1;
                    }
                }
                b')' => {
                    if lc != b'"' && lc != b'\'' {
                        lc = b')';
                        br -= 1;
                    }
                }
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else if br == 0 && p >= 1 && lc != b'"' && buf[p - 1] == b'?' {
                        in_q = 0;
                        state = 0;
                    }
                }
                b'"' | b'\'' => {
                    if p >= 1 && buf[p - 1] != b'\\' {
                        if lc == c {
                            lc = 0;
                        } else if lc != b'\\' {
                            lc = c;
                        }
                    }
                    if p != 0 && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'l' | b'L'
                    if p > 4
                        && (buf[p - 1] == b'm' || buf[p - 1] == b'M')
                        && (buf[p - 2] == b'x' || buf[p - 2] == b'X')
                        && buf[p - 3] == b'?'
                        && buf[p - 4] == b'<' =>
                {
                    state = 1;
                    is_xml = true;
                }
                _ => {}
            },
            3 => match c {
                b'>' => {
                    if depth > 0 {
                        depth -= 1;
                    } else if in_q != 0 {
                    } else {
                        in_q = 0;
                        state = 0;
                    }
                }
                b'"' | b'\'' => {
                    if p != 0 && buf[p - 1] != b'\\' && (in_q == 0 || c == in_q) {
                        in_q = if in_q != 0 { 0 } else { c };
                    }
                }
                b'-' => {
                    if p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'!' {
                        state = 4;
                    }
                }
                b'E' | b'e'
                    if p > 6
                        && buf[p - 1].eq_ignore_ascii_case(&b'p')
                        && buf[p - 2].eq_ignore_ascii_case(&b'y')
                        && buf[p - 3].eq_ignore_ascii_case(&b't')
                        && buf[p - 4].eq_ignore_ascii_case(&b'c')
                        && buf[p - 5].eq_ignore_ascii_case(&b'o')
                        && buf[p - 6].eq_ignore_ascii_case(&b'd') =>
                {
                    state = 1;
                }
                _ => {}
            },
            _ => {
                // state 4: inside <!-- -->
                if c == b'>' && in_q == 0 && p >= 2 && buf[p - 1] == b'-' && buf[p - 2] == b'-' {
                    in_q = 0;
                    state = 0;
                }
            }
        }
        p += 1;
    }
    let _ = (lc, br);
    to_string(out)
}
