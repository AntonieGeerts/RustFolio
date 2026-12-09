//! Site icon helpers from `general-template.php`: `get_site_icon_url()`, `site_icon_url()`,
//! `has_site_icon()`, `wp_site_icon()`.

use crate::bridges::is_customize_preview;
use crate::util::{echo, esc_url};
use rf_core::hooks::apply_filters;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Value, json};

/// `get_site_icon_url( $size, $url )` (filter `get_site_icon_url`): rf-models' shared
/// implementation.
pub fn get_site_icon_url(ctx: &Ctx, size: i64, url: &str) -> String {
    rf_models::attachments::get_site_icon_url(ctx, size, url)
}

/// `site_icon_url( $size, $url )`: echoes the escaped URL.
pub fn site_icon_url(ctx: &Ctx, size: i64, url: &str) {
    echo(ctx, &esc_url(ctx, &get_site_icon_url(ctx, size, url)));
}

/// `has_site_icon()`.
pub fn has_site_icon(ctx: &Ctx) -> bool {
    !get_site_icon_url(ctx, 512, "").is_empty()
}

/// The markup `wp_site_icon()` prints (filter `site_icon_meta_tags`).
pub fn get_wp_site_icon(ctx: &Ctx) -> String {
    if !has_site_icon(ctx) && !is_customize_preview(ctx) {
        return String::new();
    }
    let mut meta_tags: Vec<Value> = Vec::new();
    let mut icon_32 = get_site_icon_url(ctx, 32, "");
    if icon_32.is_empty() && is_customize_preview(ctx) {
        icon_32 = "/favicon.ico".into();
    }
    if !icon_32.is_empty() {
        meta_tags.push(json!(format!("<link rel=\"icon\" href=\"{}\" sizes=\"32x32\" />", esc_url(ctx, &icon_32))));
    }
    let icon_192 = get_site_icon_url(ctx, 192, "");
    if !icon_192.is_empty() {
        meta_tags.push(json!(format!("<link rel=\"icon\" href=\"{}\" sizes=\"192x192\" />", esc_url(ctx, &icon_192))));
    }
    let icon_180 = get_site_icon_url(ctx, 180, "");
    if !icon_180.is_empty() {
        meta_tags.push(json!(format!("<link rel=\"apple-touch-icon\" href=\"{}\" />", esc_url(ctx, &icon_180))));
    }
    let icon_270 = get_site_icon_url(ctx, 270, "");
    if !icon_270.is_empty() {
        meta_tags.push(json!(format!("<meta name=\"msapplication-TileImage\" content=\"{}\" />", esc_url(ctx, &icon_270))));
    }
    let tags = apply_filters(ctx, "site_icon_meta_tags", Value::Array(meta_tags), &[]);
    let items: Vec<Value> = match tags {
        Value::Array(a) => a,
        Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    };
    let mut out = String::new();
    for t in items {
        if rf_core::php::truthy(&t) {
            out.push_str(&to_php_string(&t));
            out.push('\n');
        }
    }
    out
}

/// `wp_site_icon()`: prints the site icon `<link>`/`<meta>` tags.
pub fn wp_site_icon(ctx: &Ctx) {
    let s = get_wp_site_icon(ctx);
    if !s.is_empty() {
        echo(ctx, &s);
    }
}
