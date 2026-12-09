//! Embeds: the parts of embed.php / class-wp-oembed-controller.php that no wave-1/2 crate
//! provides.
//!
//! Most of the embed machinery already lives elsewhere and is reused as is:
//! rf-media (`get_post_embed_html()`, `get_oembed_response_data*()`, `WP_oEmbed`,
//! `WP_Embed`, the theme-compat embed parts and the `print_embed_*()` functions), rf-rest
//! (the `oembed/1.0/embed` and `oembed/1.0/proxy` routes, response caching), rf-assets (the
//! `wp-embed` script and the embed script/style printing). This module adds:
//!
//! * [`oembed_proxy`]: the body of `WP_oEmbed_Controller::get_proxy_item()` after the
//!   transient lookup, installed in rf-rest's `RestBridges::oembed_proxy` slot;
//! * [`register_embed_head`]: `add_action( 'embed_head', 'wp_robots' )`, placed before
//!   `rel_canonical` as in default-filters.php.

use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Map, RfResult, Value, WpError, json};
use rf_l10n::__;

/// `WP_oEmbed_Controller::get_proxy_item()` without the transient handling (done by
/// rf-rest's caller). `args` are the request parameters minus `_wpnonce`.
///
/// Returns `Ok(Err(oembed_invalid_url))` (status 404) when neither an oEmbed provider nor
/// an embed handler recognises the URL.
pub fn oembed_proxy(ctx: &Ctx, params: &Map<String, Value>) -> RfResult<Result<Value, WpError>> {
    let mut args = params.clone();
    let url = args.get("url").map(to_php_string).unwrap_or_default();
    args.shift_remove("url");
    // Copy maxwidth/maxheight to width/height since WP_oEmbed::fetch() uses these names.
    if let Some(w) = args.get("maxwidth").filter(|v| !v.is_null()).cloned() {
        args.insert("width".into(), w);
    }
    if let Some(h) = args.get("maxheight").filter(|v| !v.is_null()).cloned() {
        args.insert("height".into(), h);
    }
    let args_v = Value::Object(args);

    // Short-circuit process for URLs belonging to the current site.
    if let Some(data) =
        rf_media::embed::get_oembed_response_data_for_url(ctx, &url, &args_v).filter(truthy)
    {
        return Ok(Ok(data));
    }

    let Some(data) = rf_media::oembed::get_data(ctx, &url, &args_v) else {
        // Try using a classic embed, instead.
        let html = rf_media::embed::get_embed_handler_html(ctx, &args_v, &url).unwrap_or_default();
        if !html.is_empty() {
            // Scripts enqueued by the shortcode are included in the response.
            let scripts: Vec<Value> = rf_assets::scripts::with_scripts(ctx, Vec::new(), |s| {
                s.deps
                    .queue
                    .iter()
                    .map(|h| {
                        s.deps
                            .registered
                            .get(h)
                            .map(|d| d.src.clone())
                            .unwrap_or(Value::Null)
                    })
                    .collect()
            });
            return Ok(Ok(json!({
                "provider_name": __(ctx, "Embed Handler", "default"),
                "html": html,
                "scripts": scripts,
            })));
        }
        return Ok(Err(WpError::with_data(
            "oembed_invalid_url",
            "Not Found",
            json!({"status": 404}),
        )));
    };

    let mut data = data;
    if let Value::Object(m) = &mut data {
        // Only embed handlers return scripts.
        m.shift_remove("scripts");
    }
    let html = rf_media::oembed::data2html(ctx, &data, &url)
        .map(Value::String)
        .unwrap_or(Value::Bool(false));
    let html = apply_filters(ctx, "oembed_result", html, &[json!(url), args_v]);
    if let Value::Object(m) = &mut data {
        m.insert("html".into(), html);
    }
    Ok(Ok(data))
}

/// default-filters.php: `add_action( 'embed_head', 'wp_robots' )`. Within priority 10 PHP
/// runs `print_emoji_detection_script`, `print_embed_styles`, `wp_robots`, `rel_canonical`
/// (registration order), so a `rel_canonical` registered earlier (rf-rewrite) is moved
/// behind `wp_robots`. Registering the same id again (another crate) replaces it in place.
pub fn register_embed_head(b: &mut AppBuilder) {
    let canonical = b
        .hooks
        .get_callback("embed_head", "rel_canonical")
        .filter(|(p, _)| *p == 10)
        .map(|(_, cb)| cb);
    if canonical.is_some() {
        b.hooks
            .remove_filter("embed_head", "rel_canonical", Some(10));
    }
    b.hooks.add_action("embed_head", "wp_robots", 10, |ctx, _| {
        rf_login::robots::wp_robots(ctx)
    });
    if let Some(cb) = canonical {
        b.hooks
            .add_filter_arc("embed_head", "rel_canonical", 10, cb);
    }
}
