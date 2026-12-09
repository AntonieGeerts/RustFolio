//! Smilies: `smilies_init()` (from `functions.php`), `translate_smiley()` and
//! `convert_smilies()` (from `formatting.php`).

use crate::escape::{esc_attr, esc_url};
use crate::lazy_re;
use crate::preg;
use crate::spaces::Spaces;
use crate::util::{self, vstr};
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::{Ctx, Value, json};

/// Optional `$wpsmiliestrans` global preset at boot (`b.ext.insert(...)`); replaces
/// the default smiley table before the `smilies` filter runs.
#[derive(Clone, Debug, Default)]
pub struct WpSmiliesTrans(pub Vec<(String, String)>);

/// The default `$wpsmiliestrans` table.
pub const DEFAULT_SMILIES: &[(&str, &str)] = &[
    (":mrgreen:", "mrgreen.png"),
    (":neutral:", "\u{1f610}"),
    (":twisted:", "\u{1f608}"),
    (":arrow:", "\u{27a1}"),
    (":shock:", "\u{1f62f}"),
    (":smile:", "\u{1f642}"),
    (":???:", "\u{1f615}"),
    (":cool:", "\u{1f60e}"),
    (":evil:", "\u{1f47f}"),
    (":grin:", "\u{1f600}"),
    (":idea:", "\u{1f4a1}"),
    (":oops:", "\u{1f633}"),
    (":razz:", "\u{1f61b}"),
    (":roll:", "\u{1f644}"),
    (":wink:", "\u{1f609}"),
    (":cry:", "\u{1f625}"),
    (":eek:", "\u{1f62e}"),
    (":lol:", "\u{1f606}"),
    (":mad:", "\u{1f621}"),
    (":sad:", "\u{1f641}"),
    ("8-)", "\u{1f60e}"),
    ("8-O", "\u{1f62f}"),
    (":-(", "\u{1f641}"),
    (":-)", "\u{1f642}"),
    (":-?", "\u{1f615}"),
    (":-D", "\u{1f600}"),
    (":-P", "\u{1f61b}"),
    (":-o", "\u{1f62e}"),
    (":-x", "\u{1f621}"),
    (":-|", "\u{1f610}"),
    (";-)", "\u{1f609}"),
    ("8O", "\u{1f62f}"),
    (":(", "\u{1f641}"),
    (":)", "\u{1f642}"),
    (":?", "\u{1f615}"),
    (":D", "\u{1f600}"),
    (":P", "\u{1f61b}"),
    (":o", "\u{1f62e}"),
    (":x", "\u{1f621}"),
    (":|", "\u{1f610}"),
    (";)", "\u{1f609}"),
    (":!:", "\u{2757}"),
    (":?:", "\u{2753}"),
];

/// Per-request `$wpsmiliestrans` (sorted with `krsort()`); `None` until
/// [`smilies_init`] ran (or when smilies are disabled).
#[derive(Clone, Debug, Default)]
pub struct SmiliesState {
    pub initialized: bool,
    /// `$wpsmiliestrans` after the `smilies` filter and `krsort()`.
    pub trans: Vec<(String, String)>,
}

/// `smilies_init()`: builds the smiley table when `use_smilies` is on (filter
/// `smilies`). The search pattern of WordPress is emulated by [`convert_smilies`].
pub fn smilies_init(ctx: &Ctx) {
    let st = ctx.st::<SmiliesState>();
    st.borrow_mut().initialized = true;
    if !rf_core::php::truthy(&util::opt(ctx, "use_smilies")) {
        st.borrow_mut().trans.clear();
        return;
    }
    let base: Vec<(String, String)> = match ctx.reg::<WpSmiliesTrans>() {
        Some(t) => t.0.clone(),
        None => DEFAULT_SMILIES
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
    };
    let v = Value::Object(
        base.into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect(),
    );
    let v = apply_filters(ctx, "smilies", v, &[]);
    let mut trans: Vec<(String, String)> = match v {
        Value::Object(m) => m.into_iter().map(|(k, v)| (k, vstr(&v))).collect(),
        _ => Vec::new(),
    };
    // krsort(): keys in descending order (byte-wise for non-numeric strings).
    trans.sort_by(|a, b| php_key_cmp(&b.0, &a.0));
    st.borrow_mut().trans = trans;
}

/// PHP 8 comparison of two array keys (numeric strings compare numerically).
fn php_key_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let num = |s: &str| -> Option<i64> {
        if s == "0"
            || (!s.starts_with('0')
                && !s.starts_with('-')
                && !s.is_empty()
                && s.bytes().all(|c| c.is_ascii_digit()))
        {
            s.parse().ok()
        } else {
            None
        }
    };
    match (num(a), num(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(x), None) => compare_mixed(&x.to_string(), b),
        (None, Some(y)) => compare_mixed(a, &y.to_string()),
        (None, None) => a.as_bytes().cmp(b.as_bytes()),
    }
}

fn compare_mixed(a: &str, b: &str) -> std::cmp::Ordering {
    a.as_bytes().cmp(b.as_bytes())
}

fn smilies_trans(ctx: &Ctx) -> Vec<(String, String)> {
    let initialized = ctx.st::<SmiliesState>().borrow().initialized;
    if !initialized {
        smilies_init(ctx);
    }
    ctx.st::<SmiliesState>().borrow().trans.clone()
}

/// `translate_smiley( $matches )` for the matched smiley text: an `<img>` for image
/// smilies (filter `smilies_src`), the emoji character otherwise.
pub fn translate_smiley(ctx: &Ctx, smiley: &str) -> String {
    let smiley = crate::phpfn::trim(smiley);
    let trans = smilies_trans(ctx);
    let img = trans
        .iter()
        .find(|(k, _)| k == smiley)
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let ext = match img.rfind('.') {
        Some(p) if p + 1 < img.len() => Some(img[p + 1..].to_ascii_lowercase()),
        _ => None,
    };
    let image_exts = ["jpg", "jpeg", "jpe", "gif", "png", "webp", "avif"];
    if !ext.is_some_and(|e| image_exts.contains(&e.as_str())) {
        return img;
    }
    let src_url = apply_filters_str(
        ctx,
        "smilies_src",
        rf_core::links::includes_url(ctx, &format!("images/smilies/{img}")),
        &[json!(img), json!(rf_core::links::site_url(ctx, ""))],
    );
    format!(
        "<img src=\"{}\" alt=\"{}\" class=\"wp-smiley\" style=\"height: 1em; max-height: 1em;\" />",
        esc_url(ctx, &src_url),
        esc_attr(ctx, smiley)
    )
}

/// `preg_replace_callback( $wp_smiliessearch, 'translate_smiley', $text )`: the
/// pattern is `(?<=$spaces|^)SMILEY(?=$spaces|$)` (multiline), tried in `krsort()` order.
fn replace_smilies(ctx: &Ctx, text: &str, trans: &[(String, String)]) -> String {
    let sp = Spaces::new(ctx);
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        if i == 0 || b[i - 1] == b'\n' || sp.before(b, i) {
            let hit = trans.iter().find(|(s, _)| {
                let sb = s.as_bytes();
                if sb.is_empty() || !b[i..].starts_with(sb) {
                    return false;
                }
                let e = i + sb.len();
                e == b.len() || b[e] == b'\n' || sp.at(b, e).is_some()
            });
            if let Some((s, _)) = hit
                && text.is_char_boundary(i)
                && text.is_char_boundary(i + s.len())
            {
                out.push_str(&text[last..i]);
                out.push_str(&translate_smiley(ctx, s));
                i += s.len();
                last = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

lazy_re!(RE_SMILIES_SPLIT, r"(<[^>]*>)");
lazy_re!(
    RE_SMILIES_IGNORE,
    r"^<(code|pre|style|script|textarea)[^>]*>"
);

/// `convert_smilies( $text )`: converts text equivalent of smilies to images (when the
/// `use_smilies` option is on), skipping `code`, `pre`, `style`, `script`, `textarea`.
pub fn convert_smilies(ctx: &Ctx, text: &str) -> String {
    if !rf_core::php::truthy(&util::opt(ctx, "use_smilies")) {
        return text.to_string();
    }
    let trans = smilies_trans(ctx);
    if trans.is_empty() {
        return text.to_string();
    }
    let textarr = preg::split(&RE_SMILIES_SPLIT, text, -1, true, false);
    let mut output = String::with_capacity(text.len());
    let mut ignore_block = String::new();
    for content in textarr {
        let mut content = content;
        if ignore_block.is_empty()
            && let Some(c) = RE_SMILIES_IGNORE.captures(content.as_bytes())
        {
            ignore_block = String::from_utf8_lossy(&c[1]).into_owned();
        }
        if ignore_block.is_empty() && !content.is_empty() && !content.starts_with('<') {
            content = replace_smilies(ctx, &content, &trans);
        }
        if !ignore_block.is_empty() && content == format!("</{ignore_block}>") {
            ignore_block.clear();
        }
        output.push_str(&content);
    }
    output
}
