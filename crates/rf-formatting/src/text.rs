//! Text utilities from `wp-includes/formatting.php`: tag stripping and balancing,
//! `make_clickable()`, link `rel` helpers, word trimming/excerpts, `wp_sprintf()`,
//! `human_time_diff()`, slashing helpers and the `*_deep()` mappers.

use crate::escape::{esc_attr, esc_url, wp_allowed_protocols};
use crate::kses::wp_kses_hair;
use crate::lazy_re;
use crate::phpfn;
use crate::preg;
use crate::url::wp_is_internal_link;
use crate::util::{self, __, _n, _x, vstr};
use rf_core::hooks::{apply_filters, apply_filters_i64, apply_filters_str, current_filter};
use rf_core::{Ctx, Value, json};

// --- deep mapping & slashes ----------------------------------------------------------------

/// `map_deep( $value, $callback )`: applies `$callback` to every scalar in a nested
/// array/object value.
pub fn map_deep(value: &Value, f: &mut dyn FnMut(&Value) -> Value) -> Value {
    match value {
        Value::Array(a) => Value::Array(a.iter().map(|v| map_deep(v, f)).collect()),
        Value::Object(m) => {
            Value::Object(m.iter().map(|(k, v)| (k.clone(), map_deep(v, f))).collect())
        }
        other => f(other),
    }
}

/// `stripslashes_deep( $value )`: `stripslashes()` on every string.
pub fn stripslashes_deep(value: &Value) -> Value {
    map_deep(value, &mut |v| match v {
        Value::String(s) => Value::String(phpfn::stripslashes(s)),
        other => other.clone(),
    })
}

/// `stripslashes_from_strings_only( $value )`.
pub fn stripslashes_from_strings_only(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(phpfn::stripslashes(s)),
        other => other.clone(),
    }
}

/// `urlencode_deep( $value )`.
pub fn urlencode_deep(value: &Value) -> Value {
    map_deep(value, &mut |v| {
        Value::String(rf_core::util::urlencode(&vstr(v)))
    })
}

/// `rawurlencode_deep( $value )`.
pub fn rawurlencode_deep(value: &Value) -> Value {
    map_deep(value, &mut |v| {
        Value::String(rf_core::util::rawurlencode(&vstr(v)))
    })
}

/// `urldecode_deep( $value )`.
pub fn urldecode_deep(value: &Value) -> Value {
    map_deep(value, &mut |v| {
        Value::String(rf_core::util::urldecode(&vstr(v)))
    })
}

/// `trailingslashit( $value )`.
pub fn trailingslashit(value: &str) -> String {
    format!("{}/", untrailingslashit(value))
}

/// `untrailingslashit( $value )`.
pub fn untrailingslashit(value: &str) -> String {
    phpfn::rtrim_chars(value, b"/\\").to_string()
}

/// `zeroise( $number, $threshold )`: left-pads with zeros (`sprintf( '%0Ns' )`).
pub fn zeroise(number: &str, threshold: usize) -> String {
    phpfn::str_pad_left(number, threshold, '0')
}

/// `backslashit( $value )`: adds backslashes before letters and before a number at
/// the start of a string.
pub fn backslashit(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 2);
    if value.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        out.push_str("\\\\");
    }
    for c in value.chars() {
        if c.is_ascii_alphabetic() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `wp_parse_str( $input_string, &$result )`: PHP `parse_str()` + the `wp_parse_str`
/// filter. (Uses [`phpfn::parse_str`], which implements PHP's name mangling.)
pub fn wp_parse_str(ctx: &Ctx, input: &str) -> Value {
    apply_filters(ctx, "wp_parse_str", phpfn::parse_str(input), &[])
}

lazy_re!(RE_ISO_Q, r"(?i)=\?(.+)\?Q\?(.+)\?=");
lazy_re!(RE_ISO_HEX, r"(?i)=([0-9a-f]{2})");

/// `wp_iso_descrambler( $subject )`: converts an RFC 2047 "Q"-encoded subject.
pub fn wp_iso_descrambler(subject: &str) -> String {
    let Some(c) = RE_ISO_Q.captures(subject.as_bytes()) else {
        return subject.to_string();
    };
    let s = preg::group(&c, 2).replace('_', " ");
    let mut out: Vec<u8> = Vec::with_capacity(s.len());
    let mut last = 0;
    for m in RE_ISO_HEX.captures_iter(s.as_bytes()) {
        let whole = m.get(0).expect("match");
        out.extend_from_slice(&s.as_bytes()[last..whole.start()]);
        let hex = std::str::from_utf8(&m[1]).unwrap_or("0");
        out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
        last = whole.end();
    }
    out.extend_from_slice(&s.as_bytes()[last..]);
    preg::to_string(out)
}

// --- stripping, whitespace -----------------------------------------------------------------

/// `preg_replace( '@<(script|style)[^>]*?>.*?</\\1>@si', '', $text )`.
fn strip_script_style(text: &str) -> String {
    let b = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' {
            let name: Option<&[u8]> = if lb[i + 1..].starts_with(b"script") {
                Some(b"script")
            } else if lb[i + 1..].starts_with(b"style") {
                Some(b"style")
            } else {
                None
            };
            if let Some(name) = name
                && let Some(gt) = b[i + 1 + name.len()..].iter().position(|&c| c == b'>')
            {
                let body_start = i + 1 + name.len() + gt + 1;
                let mut closing = b"</".to_vec();
                closing.extend_from_slice(name);
                closing.push(b'>');
                if let Some(k) = lb[body_start..]
                    .windows(closing.len())
                    .position(|w| w == closing.as_slice())
                {
                    out.extend_from_slice(&b[last..i]);
                    i = body_start + k + closing.len();
                    last = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.extend_from_slice(&b[last..]);
    preg::to_string(out)
}

lazy_re!(RE_BREAKS, r"[\r\n\t ]+");

/// `wp_strip_all_tags( $text, $remove_breaks )`: properly strips all HTML tags
/// including `script` and `style`.
pub fn wp_strip_all_tags(text: &str, remove_breaks: bool) -> String {
    let t = strip_script_style(text);
    let t = phpfn::strip_tags(&t);
    let t = if remove_breaks {
        preg::replace(&RE_BREAKS, &t, " ")
    } else {
        t
    };
    phpfn::trim(&t).to_string()
}

lazy_re!(RE_NL_RUN, r"\n+");
lazy_re!(RE_SP_TAB_RUN, r"[ \t]+");

/// `normalize_whitespace( $str )`: normalizes EOL characters and strips duplicate
/// whitespace.
pub fn normalize_whitespace(s: &str) -> String {
    let s = phpfn::trim(s).replace('\r', "\n");
    let s = preg::replace(&RE_NL_RUN, &s, "\n");
    preg::replace(&RE_SP_TAB_RUN, &s, " ")
}

// --- balancing ----------------------------------------------------------------------------

/// `balanceTags( $text, $force )`: balances tags when forced or when the
/// `use_balanceTags` option is `1`.
#[allow(non_snake_case)]
pub fn balanceTags(ctx: &Ctx, text: &str, force: bool) -> String {
    if force || rf_core::php::value_intval(&util::opt(ctx, "use_balanceTags")) == 1 {
        force_balance_tags(text)
    } else {
        text.to_string()
    }
}

lazy_re!(RE_LT_DIGIT, r"<([0-9])");
lazy_re!(
    RE_BALANCE_TAG,
    r"<(/?)((?:[a-z](?:[a-z0-9._]*)-(?:[a-z0-9._-]+)+)|(?:[\w:]+))(?:\s*(/?)|(\s+)([^>]*))>"
);

const SINGLE_TAGS: &[&str] = &[
    "area", "base", "basefont", "br", "col", "command", "embed", "frame", "hr", "img", "input",
    "isindex", "link", "meta", "param", "source", "track", "wbr",
];
const NESTABLE_TAGS: &[&str] = &[
    "article",
    "aside",
    "blockquote",
    "details",
    "div",
    "figure",
    "object",
    "q",
    "section",
    "span",
];

/// `force_balance_tags( $text )`: balances tags of string using a modified stack.
pub fn force_balance_tags(text: &str) -> String {
    let mut tagstack: Vec<String> = Vec::new();
    let mut tagqueue = String::new();
    let mut newtext = String::new();
    let text = text.replace("< !--", "<    !--");
    let mut text = preg::replace(&RE_LT_DIGIT, &text, "&lt;$1");

    while let Some(c) = RE_BALANCE_TAG.captures(text.as_bytes()) {
        let m0 = c.get(0).expect("match");
        let (i, l) = (m0.start(), m0.len());
        let has_leading_slash = !c[1].is_empty();
        let tag_name = String::from_utf8_lossy(&c[2]).into_owned();
        let mut tag = tag_name.to_ascii_lowercase();
        let is_single = SINGLE_TAGS.contains(&tag.as_str());
        let mut pre_ws = c
            .get(4)
            .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned())
            .unwrap_or_default();
        let raw_attrs = match c.get(5) {
            Some(m) => String::from_utf8_lossy(m.as_bytes()).into_owned(),
            None => c
                .get(3)
                .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned())
                .unwrap_or_default(),
        };
        let mut attributes = phpfn::trim(&raw_attrs).to_string();
        let has_self_closer = attributes.ends_with('/');

        newtext.push_str(&tagqueue);
        tagqueue.clear();

        if has_leading_slash {
            if tagstack.is_empty() {
                tag = String::new();
            } else if tagstack.last() == Some(&tag) {
                tag = format!("</{tag}>");
                tagstack.pop();
            } else {
                if let Some(j) = tagstack.iter().rposition(|t| *t == tag) {
                    while tagstack.len() > j {
                        let t = tagstack.pop().expect("non-empty");
                        tagqueue.push_str(&format!("</{t}>"));
                    }
                }
                tag = String::new();
            }
        } else {
            if has_self_closer {
                if !is_single {
                    let cut = &attributes[..attributes.len() - 1];
                    attributes = format!("{}></{tag}", phpfn::trim(cut));
                }
            } else if is_single {
                pre_ws = " ".to_string();
                attributes.push('/');
            } else {
                if !tagstack.is_empty()
                    && !NESTABLE_TAGS.contains(&tag.as_str())
                    && tagstack.last() == Some(&tag)
                {
                    let t = tagstack.pop().expect("non-empty");
                    tagqueue = format!("</{t}>");
                }
                tagstack.push(tag.clone());
            }
            if has_self_closer && is_single {
                pre_ws = " ".to_string();
            }
            tag = format!("<{tag}{pre_ws}{attributes}>");
            if !tagqueue.is_empty() {
                tagqueue.push_str(&tag);
                tag = String::new();
            }
        }
        newtext.push_str(&text[..i]);
        newtext.push_str(&tag);
        text = text[i + l..].to_string();
    }
    newtext.push_str(&tagqueue);
    newtext.push_str(&text);
    while let Some(x) = tagstack.pop() {
        if x.is_empty() || x == "0" {
            break;
        }
        newtext.push_str(&format!("</{x}>"));
    }
    newtext
        .replace("< !--", "<!--")
        .replace("<    !--", "< !--")
}

// --- make_clickable ------------------------------------------------------------------------

fn is_url_char(c: u8) -> bool {
    phpfn::is_word(c) || c >= 0x80 || b"#%~/@[]*(+=&$-".contains(&c)
}

fn word_run(b: &[u8], mut i: usize) -> usize {
    let s = i;
    while i < b.len() && phpfn::is_word(b[i]) {
        i += 1;
    }
    i - s
}

/// Matches the `make_clickable()` URL pattern at `p`; returns
/// `(end, url_end, paren_end)` where group 2 = `p+1..url_end`, group 3 =
/// `url_end..paren_end`, group 4 = `paren_end..end`.
fn match_clickable_url(b: &[u8], p: usize) -> Option<(usize, usize, usize)> {
    if !matches!(b.get(p), Some(c) if phpfn::is_pcre_space(*c) || b"(<.,;:!?".contains(c)) {
        return None;
    }
    let q = p + 1;
    let n = word_run(b, q).min(20);
    if n == 0 || !b[q + n..].starts_with(b"://") {
        return None;
    }
    let r = q + n + 3;
    // (?=\S{1,2000}\s)
    let mut k = r;
    while k < b.len() && !phpfn::is_pcre_space(b[k]) {
        k += 1;
    }
    let l = k - r;
    if l == 0 || l > 2000 || k >= b.len() {
        return None;
    }
    let mut e = r;
    while e < b.len() && is_url_char(b[e]) {
        e += 1;
    }
    while e + 1 < b.len() && b"'.,;:!?)".contains(&b[e]) && is_url_char(b[e + 1]) {
        e += 1;
        while e < b.len() && is_url_char(b[e]) {
            e += 1;
        }
    }
    let url_end = e;
    let paren_end = if b.get(e) == Some(&b')') { e + 1 } else { e };
    let mut end = paren_end;
    if b.get(end) == Some(&b'.') {
        let w = word_run(b, end + 1).min(6);
        if w >= 2 {
            end = end + 1 + w;
        }
    }
    Some((end, url_end, paren_end))
}

/// `_make_clickable_rel_attr( $url )`: the `rel` attribute for a clickable link
/// (`nofollow` for external http(s) links, `ugc` in `comment_text`; filter
/// `make_clickable_rel`).
pub fn _make_clickable_rel_attr(ctx: &Ctx, url: &str) -> String {
    let mut rel_parts: Vec<&str> = Vec::new();
    let scheme = crate::url::wp_parse_url_component(url, crate::url::UrlComponent::Scheme)
        .unwrap_or_default()
        .to_lowercase();
    let protocols = wp_allowed_protocols(ctx);
    let nofollow_schemes: Vec<&String> = protocols
        .iter()
        .filter(|p| *p == "https" || *p == "http")
        .collect();
    if !wp_is_internal_link(ctx, url) && nofollow_schemes.iter().any(|s| **s == scheme) {
        rel_parts.push("nofollow");
    }
    if current_filter(ctx).as_deref() == Some("comment_text") {
        rel_parts.push("ugc");
    }
    let rel = apply_filters_str(
        ctx,
        "make_clickable_rel",
        rel_parts.join(" "),
        &[json!(url)],
    );
    if rel.is_empty() || rel == "0" {
        String::new()
    } else {
        format!(" rel=\"{}\"", esc_attr(ctx, &rel))
    }
}

/// `_make_url_clickable_cb( $matches )` with `m = [full, lead, url, paren, ext]`.
fn make_url_clickable_cb(ctx: &Ctx, m: [&str; 5]) -> String {
    let mut url = m[2].to_string();
    let mut suffix;
    if m[3] == ")" && url.find('(').is_some_and(|p| p > 0) {
        url.push_str(m[3]);
        suffix = String::new();
    } else {
        suffix = m[3].to_string();
    }
    if !m[4].is_empty() && m[4] != "0" {
        url.push_str(m[4]);
    }
    while url.matches('(').count() < url.matches(')').count() {
        let pos = url.rfind(')').expect("has )");
        suffix = format!("{}{suffix}", &url[pos..]);
        url.truncate(pos);
    }
    let url = esc_url(ctx, &url);
    if url.is_empty() {
        return m[0].to_string();
    }
    let rel_attr = _make_clickable_rel_attr(ctx, &url);
    format!("{}<a href=\"{url}\"{rel_attr}>{url}</a>{suffix}", m[1])
}

lazy_re!(
    RE_WEB_FTP,
    r"(?is)([\s>])((www|ftp)\.[\w\x80-\xff#$%&~/.\-;:=,?@\[\]+]+)"
);
lazy_re!(
    RE_EMAIL_CLICK,
    r"(?i)([\s>])([.0-9a-z_+-]+)@(([0-9a-z-]+\.)+[0-9a-z]{2,})"
);
lazy_re!(
    RE_NESTED_LINKS,
    r"(?i)(<a([ \r\n\t]+[^>]+?>|>))<a [^>]+?>([^>]+?)</a></a>"
);
lazy_re!(RE_SPLIT_TAGS, r"(<[^<>]+>)");

fn starts_with_tag_ci(piece: &str, name: &str) -> bool {
    // '|^<name[\s>]|i'
    let b = piece.as_bytes();
    b.len() > name.len() + 1
        && b[0] == b'<'
        && b[1..=name.len()].eq_ignore_ascii_case(name.as_bytes())
        && (phpfn::is_pcre_space(b[name.len() + 1]) || b[name.len() + 1] == b'>')
}

/// `make_clickable( $text )`: converts plain-text URIs, `www.`/`ftp.` hosts and
/// e-mail addresses into HTML links (skipping `code`, `pre`, `script`, `style`).
pub fn make_clickable(ctx: &Ctx, text: &str) -> String {
    let mut r = String::with_capacity(text.len() + 32);
    let textarr = preg::split(&RE_SPLIT_TAGS, text, -1, true, false);
    let mut nested_code_pre = 0i32;
    for piece in &textarr {
        if ["code", "pre", "script", "style"]
            .iter()
            .any(|t| starts_with_tag_ci(piece, t))
        {
            nested_code_pre += 1;
        } else if nested_code_pre != 0 {
            let lp = piece.to_ascii_lowercase();
            if matches!(lp.as_str(), "</code>" | "</pre>" | "</script>" | "</style>") {
                nested_code_pre -= 1;
            }
        }
        let pb = piece.as_bytes();
        let is_scheme_tag = || {
            // '|^<\s*[\w]{1,20}+://|'
            let mut k = 1;
            while k < pb.len() && phpfn::is_pcre_space(pb[k]) {
                k += 1;
            }
            let n = word_run(pb, k).min(20);
            n > 0 && pb[k + n..].starts_with(b"://")
        };
        if nested_code_pre != 0
            || piece.is_empty()
            || piece == "0"
            || (pb[0] == b'<' && !is_scheme_tag())
        {
            r.push_str(piece);
            continue;
        }
        if piece.len() > 10000 {
            for chunk in _split_str_by_whitespace(piece, 2100) {
                if chunk.len() > 2101 {
                    r.push_str(&chunk);
                } else {
                    r.push_str(&make_clickable(ctx, &chunk));
                }
            }
            continue;
        }
        let ret = format!(" {piece} ");
        // URLs with a scheme.
        let b = ret.as_bytes();
        let mut out = String::with_capacity(ret.len() + 64);
        let mut last = 0;
        let mut p = 0;
        while p < b.len() {
            if let Some((end, url_end, paren_end)) = match_clickable_url(b, p) {
                out.push_str(&ret[last..p]);
                let m = [
                    &ret[p..end],
                    &ret[p..p + 1],
                    &ret[p + 1..url_end],
                    &ret[url_end..paren_end],
                    &ret[paren_end..end],
                ];
                out.push_str(&make_url_clickable_cb(ctx, m));
                p = end;
                last = end;
                continue;
            }
            p += 1;
        }
        out.push_str(&ret[last..]);
        let ret = out;
        // www. and ftp. hosts.
        let ret = preg::replace_callback(&RE_WEB_FTP, &ret, |c| {
            let lead = preg::group(c, 1);
            let mut dest = format!("http://{}", preg::group(c, 2));
            let mut tail = String::new();
            if let Some(last) = dest.chars().last()
                && matches!(last, '.' | ',' | ';' | ':' | ')')
            {
                tail = last.to_string();
                dest.pop();
            }
            let dest = esc_url(ctx, &dest);
            if dest.is_empty() {
                return c[0].to_vec();
            }
            let rel_attr = _make_clickable_rel_attr(ctx, &dest);
            format!("{lead}<a href=\"{dest}\"{rel_attr}>{dest}</a>{tail}").into_bytes()
        });
        // E-mail addresses.
        let ret = preg::replace_callback(&RE_EMAIL_CLICK, &ret, |c| {
            let email = format!("{}@{}", preg::group(c, 2), preg::group(c, 3));
            format!(
                "{}<a href=\"mailto:{email}\">{email}</a>",
                preg::group(c, 1)
            )
            .into_bytes()
        });
        r.push_str(&ret[1..ret.len() - 1]);
    }
    preg::replace(&RE_NESTED_LINKS, &r, "$1$3</a>")
}

/// `_split_str_by_whitespace( $text, $goal )`: breaks a string into chunks of about
/// `goal` bytes, splitting at whitespace.
pub fn _split_str_by_whitespace(text: &str, goal: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut text: Vec<u8> = text.as_bytes().to_vec();
    let mut nulls: Vec<u8> = text
        .iter()
        .map(|&c| {
            if matches!(c, b'\r' | b'\n' | b'\t' | 0x0B | 0x0C | b' ') {
                0
            } else {
                c
            }
        })
        .collect();
    while goal < nulls.len() {
        let pos = match nulls[..(goal + 1).min(nulls.len())]
            .iter()
            .rposition(|&c| c == 0)
        {
            Some(p) => p,
            None => match nulls[goal + 1..].iter().position(|&c| c == 0) {
                Some(p) => goal + 1 + p,
                None => break,
            },
        };
        chunks.push(preg::to_string(text[..pos + 1].to_vec()));
        text = text[pos + 1..].to_vec();
        nulls = nulls[pos + 1..].to_vec();
    }
    if !text.is_empty() && text != b"0" {
        chunks.push(preg::to_string(text));
    }
    chunks
}

// --- rel helpers ---------------------------------------------------------------------------

/// `wp_rel_callback( $matches, $rel )` for the attribute text of an `<a ...>` tag.
pub fn wp_rel_callback(ctx: &Ctx, attrs: &str, rel: &str) -> String {
    let mut text = attrs.to_string();
    let protocols = wp_allowed_protocols(ctx);
    let protocols: Vec<&str> = protocols.iter().map(String::as_str).collect();
    let mut atts = wp_kses_hair(ctx, attrs, &protocols);
    let mut rel = rel.to_string();
    if let Some(href) = atts.iter().find(|a| a.name == "href")
        && !href.value.is_empty()
        && href.value != "0"
        && wp_is_internal_link(ctx, &href.value)
    {
        rel = phpfn::trim(&rel.replace("nofollow", "")).to_string();
    }
    if let Some(pos) = atts.iter().position(|a| a.name == "rel") {
        let existing = atts.remove(pos);
        let mut parts: Vec<String> = Vec::new();
        for p in existing.value.split(' ').chain(rel.split(' ')) {
            let p = phpfn::trim(p).to_string();
            if !parts.contains(&p) {
                parts.push(p);
            }
        }
        rel = parts.join(" ");
        let mut html = String::new();
        for a in &atts {
            if a.vless {
                html.push_str(&a.name);
                html.push(' ');
            } else {
                html.push_str(&format!("{}=\"{}\" ", a.name, esc_attr(ctx, &a.value)));
            }
        }
        text = phpfn::trim(&html).to_string();
    }
    let rel_attr = if rel.is_empty() || rel == "0" {
        String::new()
    } else {
        format!(" rel=\"{}\"", esc_attr(ctx, &rel))
    };
    format!("<a {text}{rel_attr}>")
}

lazy_re!(RE_A_OPEN, r"(?i)<a (.+?)>");

/// `wp_rel_nofollow( $text )`: adds `rel="nofollow"` to all HTML A elements.
///
/// The PHP version unslashes its input and re-slashes its output (it is a pre-save
/// filter on slashed data). RustFolio never slashes data, so both steps are omitted.
pub fn wp_rel_nofollow(ctx: &Ctx, text: &str) -> String {
    preg::replace_callback(&RE_A_OPEN, text, |c| {
        wp_rel_callback(ctx, &preg::group(c, 1), "nofollow").into_bytes()
    })
}

/// `wp_rel_ugc( $text )`: adds `rel="nofollow ugc"` to all HTML A elements (no
/// slashing, see [`wp_rel_nofollow`]).
pub fn wp_rel_ugc(ctx: &Ctx, text: &str) -> String {
    preg::replace_callback(&RE_A_OPEN, text, |c| {
        wp_rel_callback(ctx, &preg::group(c, 1), "nofollow ugc").into_bytes()
    })
}

/// Splits `text` around `<(script|style).*?</\1>` (case-insensitive, dot-all), returning
/// `(html_parts, script_style_parts)` like `preg_split()` / `preg_match_all()`.
fn split_script_style(text: &str) -> (Vec<String>, Vec<String>) {
    let b = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let mut parts = Vec::new();
    let mut extras = Vec::new();
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' {
            let name: Option<&[u8]> = if lb[i + 1..].starts_with(b"script") {
                Some(b"script")
            } else if lb[i + 1..].starts_with(b"style") {
                Some(b"style")
            } else {
                None
            };
            if let Some(name) = name {
                let mut closing = b"</".to_vec();
                closing.extend_from_slice(name);
                closing.push(b'>');
                let from = i + 1 + name.len();
                if let Some(k) = lb[from..]
                    .windows(closing.len())
                    .position(|w| w == closing.as_slice())
                {
                    let end = from + k + closing.len();
                    parts.push(preg::to_string(b[last..i].to_vec()));
                    extras.push(preg::to_string(b[i..end].to_vec()));
                    i = end;
                    last = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    parts.push(preg::to_string(b[last..].to_vec()));
    (parts, extras)
}

lazy_re!(RE_TARGET_LINK, r"(?i)<a\s([^>]*target\s*=[^>]*)>");
lazy_re!(RE_UNESCAPED_QUOTE, r#"(^|[^\\])['"]"#);
lazy_re!(RE_ESCAPED_QUOTE, r#"\\(['"])"#);
lazy_re!(RE_QUOTE, r#"['"]"#);
lazy_re!(RE_WS1, r"\s");

/// `wp_targeted_link_rel( $text )` (deprecated in WP 6.7): adds `rel="noopener"` to
/// all HTML A elements that have a target.
pub fn wp_targeted_link_rel(ctx: &Ctx, text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if !lower.contains("target") || !lower.contains("<a ") || rf_core::php::is_serialized(text) {
        return text.to_string();
    }
    let (parts, extras) = split_script_style(text);
    let mut out = String::with_capacity(text.len() + 32);
    for (i, part) in parts.iter().enumerate() {
        out.push_str(&preg::replace_callback(&RE_TARGET_LINK, part, |c| {
            wp_targeted_link_rel_callback(ctx, &preg::group(c, 1)).into_bytes()
        }));
        if let Some(e) = extras.get(i) {
            out.push_str(e);
        }
    }
    out
}

/// `wp_targeted_link_rel_callback( $matches )` for the attribute text of the link.
pub fn wp_targeted_link_rel_callback(ctx: &Ctx, link_html: &str) -> String {
    let original = link_html;
    let is_escaped = !preg::is_match(&RE_UNESCAPED_QUOTE, link_html);
    let link_html = if is_escaped {
        preg::replace(&RE_ESCAPED_QUOTE, link_html, "$1")
    } else {
        link_html.to_string()
    };
    let protocols = wp_allowed_protocols(ctx);
    let protocols: Vec<&str> = protocols.iter().map(String::as_str).collect();
    let mut atts = wp_kses_hair(ctx, &link_html, &protocols);
    let rel = apply_filters_str(ctx, "wp_targeted_link_rel", "noopener", &[json!(link_html)]);
    if rel.is_empty() || rel == "0" || !atts.iter().any(|a| a.name == "target") {
        return format!("<a {original}>");
    }
    let mut rel = rel;
    if let Some(a) = atts.iter().find(|a| a.name == "rel") {
        let mut all: Vec<String> = Vec::new();
        for p in preg::split(&RE_WS1, &format!("{} {rel}", a.value), -1, false, true) {
            if !all.contains(&p) {
                all.push(p);
            }
        }
        rel = all.join(" ");
    }
    let whole = format!("rel=\"{}\"", esc_attr(ctx, &rel));
    match atts.iter_mut().find(|a| a.name == "rel") {
        Some(a) => a.whole = whole,
        None => atts.push(crate::kses::KsesAttr {
            name: "rel".into(),
            value: String::new(),
            whole,
            vless: false,
        }),
    }
    let mut link_html = atts
        .iter()
        .map(|a| a.whole.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if is_escaped {
        link_html = preg::replace(&RE_QUOTE, &link_html, "\\\\$0");
    }
    format!("<a {link_html}>")
}

/// `wp_init_targeted_link_rel_filters()` (deprecated no-op since WP 6.7).
pub fn wp_init_targeted_link_rel_filters() {}

/// `wp_remove_targeted_link_rel_filters()` (deprecated no-op since WP 6.7).
pub fn wp_remove_targeted_link_rel_filters() {}

// --- trimming & excerpts -------------------------------------------------------------------

/// `wp_get_word_count_type()`: `words`, `characters_excluding_spaces` or
/// `characters_including_spaces` (from the `Word count type` translation).
pub fn wp_get_word_count_type(ctx: &Ctx) -> String {
    let t = _x(ctx, "words", "Word count type. Do not translate!");
    match t.as_str() {
        "characters_excluding_spaces" | "characters_including_spaces" => t,
        _ => "words".to_string(),
    }
}

lazy_re!(RE_UTF8_CHARSET, r"(?i)^utf-?8\n?\z");

/// `wp_trim_words( $text, $num_words, $more )`: trims text to a certain number of
/// words (or characters for character-counting locales). `more` of `None` uses
/// `__( '&hellip;' )`.
pub fn wp_trim_words(ctx: &Ctx, text: &str, num_words: i64, more: Option<&str>) -> String {
    let more = match more {
        Some(m) => m.to_string(),
        None => __(ctx, "&hellip;"),
    };
    let original = text;
    let text = wp_strip_all_tags(text, false);
    let (words, sep): (Vec<String>, &str) = if wp_get_word_count_type(ctx).starts_with("characters")
        && preg::is_match(&RE_UTF8_CHARSET, &util::opt_str(ctx, "blog_charset"))
    {
        let t = preg::replace(&RE_BREAKS, &text, " ");
        let t = phpfn::trim_chars(&t, b" ");
        let take = if num_words + 1 < 0 {
            0
        } else {
            (num_words + 1) as usize
        };
        (
            t.chars()
                .filter(|&c| c != '\n')
                .take(take)
                .map(|c| c.to_string())
                .collect(),
            "",
        )
    } else {
        (
            preg::split(&RE_BREAKS, &text, num_words + 1, false, true),
            " ",
        )
    };
    let mut words = words;
    let out = if (words.len() as i64) > num_words {
        words.pop();
        format!("{}{more}", words.join(sep))
    } else {
        words.join(sep)
    };
    apply_filters_str(
        ctx,
        "wp_trim_words",
        out,
        &[json!(num_words), json!(more), json!(original)],
    )
}

/// The text part of `wp_trim_excerpt( $text, $post )`: when `text` is blank, the
/// excerpt is generated from `rendered_content()` (the post content after
/// `strip_shortcodes()`, `excerpt_remove_blocks()`, `excerpt_remove_footnotes()` and
/// the `the_content` filters — supplied by the posts layer), trimmed to
/// `excerpt_length` words with `excerpt_more` appended. Filter `wp_trim_excerpt`.
pub fn wp_trim_excerpt(
    ctx: &Ctx,
    text: &str,
    rendered_content: impl FnOnce(&Ctx) -> String,
) -> String {
    let raw_excerpt = text;
    let mut text = text.to_string();
    if phpfn::trim(&text).is_empty() {
        let content = rendered_content(ctx).replace("]]>", "]]&gt;");
        let excerpt_length = rf_core::php::intval(&_x(ctx, "55", "excerpt_length"));
        let excerpt_length = apply_filters_i64(ctx, "excerpt_length", excerpt_length, &[]);
        let excerpt_more = apply_filters_str(ctx, "excerpt_more", " [&hellip;]", &[]);
        text = wp_trim_words(ctx, &content, excerpt_length, Some(&excerpt_more));
    }
    apply_filters_str(ctx, "wp_trim_excerpt", text, &[json!(raw_excerpt)])
}

lazy_re!(RE_PARTIAL_ENTITY, r"&[^;\s]{0,6}\z");

/// `wp_html_excerpt( $str, $count, $more )`: safely extracts not more than the first
/// `count` characters from HTML.
pub fn wp_html_excerpt(s: &str, count: usize, more: Option<&str>) -> String {
    let more = more.unwrap_or("");
    let s = wp_strip_all_tags(s, true);
    let excerpt = phpfn::mb_substr(&s, 0, count);
    let excerpt = preg::replace(&RE_PARTIAL_ENTITY, &excerpt, "");
    if s != excerpt {
        format!("{}{more}", phpfn::trim(&excerpt))
    } else {
        excerpt
    }
}

// --- wp_sprintf ------------------------------------------------------------------------------

/// `wp_sprintf( $pattern, ...$args )`: `sprintf()` with the `wp_sprintf` filter on
/// each fragment (WordPress hooks [`wp_sprintf_l`] there for `%l` lists).
pub fn wp_sprintf(ctx: &Ctx, pattern: &str, args: &[Value]) -> String {
    let b = pattern.as_bytes();
    let len = b.len();
    let mut start = 0;
    let mut result = String::new();
    let mut arg_index = 0;
    while len > start {
        if start == len - 1 {
            result.push_str(&pattern[len - 1..]);
            break;
        }
        if &b[start..start + 2] == b"%%" {
            start += 2;
            result.push('%');
            continue;
        }
        let end = b[start + 1..]
            .iter()
            .position(|&c| c == b'%')
            .map(|p| p + start + 1)
            .unwrap_or(len);
        let mut fragment = String::from_utf8_lossy(&b[start..end]).into_owned();
        if b[start] == b'%' {
            let fb = fragment.as_bytes();
            let digits = fb[1..].iter().take_while(|c| c.is_ascii_digit()).count();
            let arg = if digits > 0 && fb.get(1 + digits) == Some(&b'$') {
                let n: usize = fragment[1..1 + digits].parse().unwrap_or(0);
                let a = if n >= 1 {
                    args.get(n - 1).cloned()
                } else {
                    None
                };
                fragment = fragment.replace(&format!("%{}$", &fragment[1..1 + digits]), "%");
                a.unwrap_or(json!(""))
            } else {
                let a = args.get(arg_index).cloned().unwrap_or(json!(""));
                arg_index += 1;
                a
            };
            let filtered = apply_filters(
                ctx,
                "wp_sprintf",
                json!(fragment),
                std::slice::from_ref(&arg),
            );
            let filtered = vstr(&filtered);
            fragment = if filtered != fragment {
                filtered
            } else {
                phpfn::sprintf1(&fragment, &php_string_cast(&arg))
            };
        }
        result.push_str(&fragment);
        start = end;
    }
    result
}

fn php_string_cast(v: &Value) -> String {
    match v {
        Value::Array(_) | Value::Object(_) => "Array".to_string(),
        other => vstr(other),
    }
}

/// `wp_sprintf_l( $pattern, $args )`: localizes list items before the rest of the
/// content (`%l` => "a, b, and c"; filter `wp_sprintf_l`).
pub fn wp_sprintf_l(ctx: &Ctx, pattern: &str, args: &Value) -> String {
    if !pattern.starts_with("%l") {
        return pattern.to_string();
    }
    if !rf_core::php::truthy(args) {
        return String::new();
    }
    let defaults = json!({
        "between": phpfn::sprintf1(&__(ctx, "%1$s, %2$s"), ""),
        "between_last_two": phpfn::sprintf1(&__(ctx, "%1$s, and %2$s"), ""),
        "between_only_two": phpfn::sprintf1(&__(ctx, "%1$s and %2$s"), ""),
    });
    let l = apply_filters(ctx, "wp_sprintf_l", defaults, &[]);
    let lget = |k: &str| l.get(k).map(vstr).unwrap_or_default();
    let mut items: Vec<String> = match args {
        Value::Array(a) => a.iter().map(vstr).collect(),
        Value::Object(m) => m.values().map(vstr).collect(),
        other => vec![vstr(other)],
    };
    let mut result = items.remove(0);
    if items.len() == 1 {
        result.push_str(&lget("between_only_two"));
        result.push_str(&items.remove(0));
    }
    let mut i = items.len();
    let mut it = items.into_iter();
    while i > 0 {
        let arg = it.next().unwrap_or_default();
        i -= 1;
        if i == 0 {
            result.push_str(&lget("between_last_two"));
        } else {
            result.push_str(&lget("between"));
        }
        result.push_str(&arg);
    }
    result.push_str(pattern.get(2..).unwrap_or(""));
    result
}

// --- misc ----------------------------------------------------------------------------------

/// `antispambot( $email_address, $hex_encoding )`: converts e-mail address characters
/// to HTML entities (and, with `hex_encoding`, URL encodes) to block spam bots.
pub fn antispambot(email_address: &str, hex_encoding: u32) -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let mut out = String::with_capacity(email_address.len() * 6);
    for ch in email_address.chars() {
        match rng.gen_range(0..=1 + hex_encoding) {
            0 => out.push_str(&format!("&#{};", ch as u32)),
            1 => out.push(ch),
            _ => {
                let mut buf = [0u8; 4];
                for byte in ch.encode_utf8(&mut buf).bytes() {
                    out.push_str(&format!("%{byte:02x}"));
                }
            }
        }
    }
    out.replace('@', "&#64;")
}

const MINUTE_IN_SECONDS: i64 = 60;
const HOUR_IN_SECONDS: i64 = 3600;
const DAY_IN_SECONDS: i64 = 86400;
const WEEK_IN_SECONDS: i64 = 7 * DAY_IN_SECONDS;
const MONTH_IN_SECONDS: i64 = 30 * DAY_IN_SECONDS;
const YEAR_IN_SECONDS: i64 = 365 * DAY_IN_SECONDS;

/// `human_time_diff( $from, $to )`: "5 mins"-style difference (`to` of `None`/`0` =
/// now). Filter `human_time_diff`.
pub fn human_time_diff(ctx: &Ctx, from: i64, to: Option<i64>) -> String {
    let to = match to {
        Some(t) if t != 0 => t,
        _ => ctx.time(),
    };
    let diff = (to - from).abs();
    let unit = |n: f64| -> i64 {
        let n = phpfn::php_round(n) as i64;
        n.max(1)
    };
    let since = if diff < MINUTE_IN_SECONDS {
        let secs = diff.max(1);
        phpfn::sprintf1(&_n(ctx, "%s second", "%s seconds", secs), &secs.to_string())
    } else if diff < HOUR_IN_SECONDS {
        let n = unit(diff as f64 / MINUTE_IN_SECONDS as f64);
        phpfn::sprintf1(&_n(ctx, "%s minute", "%s minutes", n), &n.to_string())
    } else if diff < DAY_IN_SECONDS {
        let n = unit(diff as f64 / HOUR_IN_SECONDS as f64);
        phpfn::sprintf1(&_n(ctx, "%s hour", "%s hours", n), &n.to_string())
    } else if diff < WEEK_IN_SECONDS {
        let n = unit(diff as f64 / DAY_IN_SECONDS as f64);
        phpfn::sprintf1(&_n(ctx, "%s day", "%s days", n), &n.to_string())
    } else if diff < MONTH_IN_SECONDS {
        let n = unit(diff as f64 / WEEK_IN_SECONDS as f64);
        phpfn::sprintf1(&_n(ctx, "%s week", "%s weeks", n), &n.to_string())
    } else if diff < YEAR_IN_SECONDS {
        let n = unit(diff as f64 / MONTH_IN_SECONDS as f64);
        phpfn::sprintf1(&_n(ctx, "%s month", "%s months", n), &n.to_string())
    } else {
        let n = unit(diff as f64 / YEAR_IN_SECONDS as f64);
        phpfn::sprintf1(&_n(ctx, "%s year", "%s years", n), &n.to_string())
    };
    apply_filters_str(
        ctx,
        "human_time_diff",
        since,
        &[json!(diff), json!(from), json!(to)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_all() {
        assert_eq!(
            wp_strip_all_tags("<p>a<script>x</script>b<STYLE x>y</style>c</p>", false),
            "abc"
        );
        assert_eq!(wp_strip_all_tags(" a\n\n b ", true), "a b");
    }

    #[test]
    fn balance() {
        assert_eq!(
            force_balance_tags("<div><p>a<b>b</div>"),
            "<div><p>a<b>b</b></p></div>"
        );
        assert_eq!(force_balance_tags("<br><img src=x>"), "<br /><img src=x/>");
        assert_eq!(force_balance_tags("a <3 b</i>"), "a &lt;3 b");
    }

    #[test]
    fn misc() {
        assert_eq!(backslashit("1ab"), "\\\\1\\a\\b");
        assert_eq!(zeroise("7", 3), "007");
        assert_eq!(trailingslashit("a//"), "a/");
        assert_eq!(normalize_whitespace(" a\r\n\n b\t\tc "), "a\n b c");
        assert_eq!(
            _split_str_by_whitespace("aaa bbb ccc", 4),
            vec!["aaa ", "bbb ", "ccc"]
        );
        assert_eq!(
            wp_html_excerpt("<b>Hello &amp; world</b>", 8, Some("…")),
            "Hello…"
        );
    }
}
