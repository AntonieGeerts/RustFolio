//! A translation slot for rf-core's own user-facing strings (HTTP API errors, cron
//! schedule labels, `get_bloginfo( 'language' )` ...). rf-core cannot depend on rf-l10n,
//! so the binary (or any crate that depends on rf-l10n) installs the real gettext:
//!
//! ```ignore
//! b.ext.insert(rf_core::l10n::Translator(Arc::new(|ctx, text, context, domain| {
//!     if context.is_empty() { rf_l10n::__(ctx, text, domain) } else { rf_l10n::_x(ctx, text, context, domain) }
//! })));
//! ```
//!
//! Without a translator the strings are returned through the `gettext` /
//! `gettext_{$domain}` (or `gettext_with_context` / `gettext_with_context_{$domain}`)
//! filters, which is exactly what WordPress does when no translation is loaded.

use crate::Ctx;
use crate::hooks::{apply_filters_str, has_filter};
use serde_json::json;
use std::sync::Arc;

/// `(ctx, text, context, domain) -> translation`; `context` is empty for `__()`.
pub type TranslateFn = Arc<dyn Fn(&Ctx, &str, &str, &str) -> String + Send + Sync>;

/// The installed translator (app registry slot).
pub struct Translator(pub TranslateFn);

/// `__( $text, $domain )`.
pub fn __(ctx: &Ctx, text: &str, domain: &str) -> String {
    if let Some(t) = ctx.reg::<Translator>() {
        return (t.0)(ctx, text, "", domain);
    }
    let args = [json!(text), json!(domain)];
    let mut out = text.to_string();
    if has_filter(ctx, "gettext") {
        out = apply_filters_str(ctx, "gettext", out, &args);
    }
    let tag = format!("gettext_{domain}");
    if has_filter(ctx, &tag) {
        out = apply_filters_str(ctx, &tag, out, &args);
    }
    out
}

/// `_x( $text, $context, $domain )`.
pub fn _x(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    if let Some(t) = ctx.reg::<Translator>() {
        return (t.0)(ctx, text, context, domain);
    }
    let args = [json!(text), json!(context), json!(domain)];
    let mut out = text.to_string();
    if has_filter(ctx, "gettext_with_context") {
        out = apply_filters_str(ctx, "gettext_with_context", out, &args);
    }
    let tag = format!("gettext_with_context_{domain}");
    if has_filter(ctx, &tag) {
        out = apply_filters_str(ctx, &tag, out, &args);
    }
    out
}

/// `__( $text )` in the `default` domain.
pub fn t(ctx: &Ctx, text: &str) -> String {
    __(ctx, text, "default")
}
