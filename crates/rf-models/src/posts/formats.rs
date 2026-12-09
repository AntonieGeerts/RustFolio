//! Post formats — ports of wp-includes/post-formats.php (`get_post_format()`,
//! `has_post_format()`, `set_post_format()`, `get_post_format_strings()`,
//! `get_post_format_slugs()`, `get_post_format_string()`).

use super::formatting::sanitize_key;
use super::get_post;
use crate::post_types::post_type_supports;
use indexmap::IndexMap;
use rf_core::{Ctx, RfResult, Value, WpError, json};

/// `get_post_format_strings()` — slug → label, `standard` first (untranslated English; see
/// [`get_post_format_strings_i18n`]).
pub fn get_post_format_strings() -> IndexMap<&'static str, &'static str> {
    IndexMap::from([
        ("standard", "Standard"),
        ("aside", "Aside"),
        ("chat", "Chat"),
        ("gallery", "Gallery"),
        ("link", "Link"),
        ("image", "Image"),
        ("quote", "Quote"),
        ("status", "Status"),
        ("video", "Video"),
        ("audio", "Audio"),
    ])
}

/// `get_post_format_strings()` translated (`_x( 'Aside', 'Post format' )` ...).
pub fn get_post_format_strings_i18n(ctx: &Ctx) -> IndexMap<String, String> {
    get_post_format_strings()
        .into_iter()
        .map(|(k, v)| (k.to_string(), rf_core::l10n::_x(ctx, v, "Post format", "default")))
        .collect()
}

/// `get_post_format_string( $slug )` translated (`''` for unknown slugs).
pub fn get_post_format_string_i18n(ctx: &Ctx, slug: &str) -> String {
    let s = if slug.is_empty() || slug == "0" { "standard" } else { slug };
    match get_post_format_strings().get(s) {
        Some(label) => rf_core::l10n::_x(ctx, label, "Post format", "default"),
        None => String::new(),
    }
}

/// `get_post_format_slugs()`.
pub fn get_post_format_slugs() -> Vec<&'static str> {
    get_post_format_strings().keys().copied().collect()
}

/// `get_post_format_string( $slug )` (untranslated; see [`get_post_format_string_i18n`]).
pub fn get_post_format_string(slug: &str) -> &'static str {
    let s = get_post_format_strings();
    if slug.is_empty() || slug == "0" {
        return s["standard"];
    }
    s.get(slug).copied().unwrap_or("")
}

/// `get_post_format( $post )` — `None` for `false` (no format / formats unsupported).
/// Reads the terms through `get_the_terms()` (object-term cache primed by `WP_Query`, and
/// the `get_the_terms` filter), like WordPress.
pub fn get_post_format(ctx: &Ctx, post_id: u64) -> RfResult<Option<String>> {
    let Some(post) = get_post(ctx, post_id)? else { return Ok(None) };
    if !post_type_supports(ctx, &post.post_type, "post-formats") {
        return Ok(None);
    }
    let terms = match crate::terms::get_the_terms(ctx, post.id, "post_format")? {
        Ok(Some(t)) => t,
        _ => return Ok(None),
    };
    Ok(terms.first().map(|t| t.slug.replace("post-format-", "")))
}

/// `has_post_format( $format, $post )` = `has_term( $prefixed, 'post_format', $post )`.
/// An empty `formats` list matches any format.
pub fn has_post_format(ctx: &Ctx, formats: &[&str], post_id: u64) -> RfResult<bool> {
    let prefixed: Vec<Value> = formats.iter().map(|f| json!(format!("post-format-{}", sanitize_key(ctx, f)))).collect();
    crate::terms::has_term(ctx, &prefixed, "post_format", post_id)
}

/// `set_post_format( $post, $format )` — `Ok(true)` when PHP returns a non-empty term
/// list (setting `standard` / an unknown format removes the format and returns `false`).
pub fn set_post_format(ctx: &Ctx, post_id: u64, format: &str) -> RfResult<Result<bool, WpError>> {
    let Some(post) = get_post(ctx, post_id)? else {
        return Ok(Err(WpError::new("invalid_post", "Invalid post.")));
    };
    let mut fmt = String::new();
    if !format.is_empty() && format != "0" {
        let f = sanitize_key(ctx, format);
        if f != "standard" && get_post_format_slugs().contains(&f.as_str()) {
            fmt = format!("post-format-{f}");
        }
    }
    Ok(Ok(!super::insert::wp_set_post_terms(ctx, post.id, &json!(fmt), "post_format", false)?.is_empty()))
}
