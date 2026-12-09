//! Emoji helpers from `formatting.php`: `wp_encode_emoji()`, `wp_staticize_emoji()`,
//! `wp_staticize_emoji_for_email()` and `_wp_emoji_list()`.

use crate::lazy_re;
use crate::preg;
use once_cell::sync::Lazy;
use rf_core::hooks::apply_filters_str;
use rf_core::{Ctx, Value, json};
use std::collections::HashMap;

/// The emoji CDN used by WordPress 7.1.5.
pub const EMOJI_CDN_URL: &str = "https://s.w.org/images/core/emoji/17.0.2/72x72/";

struct EmojiData {
    entities: Vec<String>,
    partials: Vec<String>,
    /// partial code point => entity text
    partial_map: HashMap<char, String>,
    /// entity text => decoded characters (for `entities`)
    decoded: Vec<String>,
}

fn decode_hex_entities(s: &str) -> String {
    let mut out = String::new();
    for part in s.split(';') {
        if let Some(hex) = part.strip_prefix("&#x")
            && let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        {
            out.push(c);
        }
    }
    out
}

static EMOJI: Lazy<EmojiData> = Lazy::new(|| {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("data/emoji.json")).expect("emoji.json");
    let list = |k: &str| -> Vec<String> {
        v[k].as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let entities = list("entities");
    let partials = list("partials");
    let partial_map = partials
        .iter()
        .filter_map(|p| {
            decode_hex_entities(p)
                .chars()
                .next()
                .map(|c| (c, p.clone()))
        })
        .collect();
    let decoded = entities.iter().map(|e| decode_hex_entities(e)).collect();
    EmojiData {
        entities,
        partials,
        partial_map,
        decoded,
    }
});

/// `_wp_emoji_list( $type )`: `"entities"` (full emoji sequences, longest first) or
/// `"partials"` (single code points).
pub fn _wp_emoji_list(kind: &str) -> &'static [String] {
    if kind == "entities" {
        &EMOJI.entities
    } else {
        &EMOJI.partials
    }
}

/// `wp_encode_emoji( $content )`: converts emoji characters to their equivalent HTML
/// entities (`&#x1f600;`).
pub fn wp_encode_emoji(content: &str) -> String {
    if content.is_ascii() {
        return content.to_string();
    }
    let mut out = String::with_capacity(content.len() + 16);
    for c in content.chars() {
        match EMOJI.partial_map.get(&c) {
            Some(e) => out.push_str(e),
            None => out.push(c),
        }
    }
    out
}

lazy_re!(RE_EMOJI_SPLIT, r"(<.*?>)");
lazy_re!(RE_EMOJI_IGNORE, r"^<(code|pre|style|script|textarea)>");

/// `wp_staticize_emoji( $text )`: converts emoji to static `<img>` elements from the
/// WordPress.org CDN (filters `emoji_url`, `emoji_ext`).
pub fn wp_staticize_emoji(ctx: &Ctx, text: &str) -> String {
    let mut text = text.to_string();
    if !text.contains("&#x") {
        if text.is_ascii() {
            return text;
        }
        let encoded = wp_encode_emoji(&text);
        if encoded == text {
            return encoded;
        }
        text = encoded;
    }
    let possible: Vec<(&str, &str)> = EMOJI
        .entities
        .iter()
        .zip(EMOJI.decoded.iter())
        .filter(|(e, _)| text.contains(e.as_str()))
        .map(|(e, d)| (e.as_str(), d.as_str()))
        .collect();
    if possible.is_empty() {
        return text;
    }
    let cdn_url = apply_filters_str(ctx, "emoji_url", EMOJI_CDN_URL, &[]);
    let ext = apply_filters_str(ctx, "emoji_ext", ".png", &[]);

    let textarr = preg::split(&RE_EMOJI_SPLIT, &text, -1, true, false);
    let mut output = String::with_capacity(text.len() * 2);
    let mut ignore_block = String::new();
    for content in textarr {
        let mut content = content;
        if ignore_block.is_empty()
            && let Some(c) = RE_EMOJI_IGNORE.captures(content.as_bytes())
        {
            ignore_block = String::from_utf8_lossy(&c[1]).into_owned();
        }
        if ignore_block.is_empty()
            && !content.is_empty()
            && !content.starts_with('<')
            && content.contains("&#x")
        {
            for (emojum, emoji_char) in &possible {
                if !content.contains(emojum) {
                    continue;
                }
                let file = emojum
                    .replace(";&#x", "-")
                    .replace("&#x", "")
                    .replace(';', "");
                let entity = format!(
                    "<img src=\"{cdn_url}{file}{ext}\" alt=\"{emoji_char}\" class=\"wp-smiley\" style=\"height: 1em; max-height: 1em;\" />"
                );
                content = content.replace(emojum, &entity);
            }
        }
        if !ignore_block.is_empty() && content == format!("</{ignore_block}>") {
            ignore_block.clear();
        }
        output.push_str(&content);
    }
    output.replace("&#xfe0f;", "")
}

/// `wp_staticize_emoji_for_email( $mail )`: converts emoji in `text/html` e-mails
/// (`$mail` is the `wp_mail` filter array: `to`, `subject`, `message`, `headers`, ...).
pub fn wp_staticize_emoji_for_email(ctx: &Ctx, mail: Value) -> Value {
    let Some(message) = mail.get("message").cloned() else {
        return mail;
    };
    let headers: Vec<String> = match mail.get("headers") {
        Some(Value::Array(a)) => a.iter().map(crate::util::vstr).collect(),
        Some(Value::Object(m)) => m.values().map(crate::util::vstr).collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(other) => crate::util::vstr(other)
            .replace("\r\n", "\n")
            .split('\n')
            .map(str::to_string)
            .collect(),
    };
    let mut content_type: Option<String> = None;
    for header in &headers {
        if !header.contains(':') {
            continue;
        }
        let (name, content) = crate::phpfn::trim(header)
            .split_once(':')
            .unwrap_or(("", ""));
        let (name, content) = (crate::phpfn::trim(name), crate::phpfn::trim(content));
        if name.eq_ignore_ascii_case("content-type") {
            content_type = Some(match content.split_once(';') {
                Some((t, _)) => crate::phpfn::trim(t).to_string(),
                None => content.to_string(),
            });
            break;
        }
    }
    let content_type = content_type.unwrap_or_else(|| "text/plain".to_string());
    let content_type = apply_filters_str(ctx, "wp_mail_content_type", content_type, &[]);
    let mut mail = mail;
    if content_type == "text/html"
        && let Value::Object(m) = &mut mail
    {
        m.insert(
            "message".into(),
            json!(wp_staticize_emoji(ctx, &crate::util::vstr(&message))),
        );
    }
    mail
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode() {
        assert_eq!(
            wp_encode_emoji("a 😀 #️⃣ 1 * b ❤️ é"),
            "a &#x1f600; #&#xfe0f;&#x20e3; 1 * b &#x2764;&#xfe0f; é"
        );
    }
}
