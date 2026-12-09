//! Translation hooks for the strings WordPress' installer writes into the database.
//!
//! rf-schema is a wave-1 crate and cannot depend on rf-l10n, but `wp_install()`,
//! `populate_options()`, `wp_install_defaults()` and the default privacy policy store
//! *translated* strings (`__( 'Uncategorized' )`, `__( 'My Site' )`, the first post …).
//! WordPress' installer loads the chosen language before calling `wp_install()`, so a
//! German install gets German default content.
//!
//! The host (the installer front end, which may depend on rf-l10n) installs a translator
//! for the request with [`set_translator`], e.g.
//!
//! ```ignore
//! rf_schema::l10n::set_translator(ctx, std::rc::Rc::new(|ctx, text, context| {
//!     if context.is_empty() { rf_l10n::__(ctx, text, "default") }
//!     else { rf_l10n::_x(ctx, text, context, "default") }
//! }));
//! ```
//!
//! The translator is responsible for the `gettext*` filters (rf-l10n's `translate()` applies
//! them). Without a translator the strings stay English — like WordPress' NOOP translations —
//! but the `gettext` / `gettext_default` (`gettext_with_context` /
//! `gettext_with_context_default`) filters still run, exactly as `translate()` does.

use rf_core::hooks::{apply_filters_str, has_filter};
use rf_core::{Ctx, json};
use std::rc::Rc;

/// `(ctx, text, context) -> translation` (context is `""` for `__()`).
pub type TranslateFn = Rc<dyn Fn(&Ctx, &str, &str) -> String>;

/// Per-request translator state (see [`set_translator`]).
#[derive(Default, Clone)]
pub struct SchemaTranslator(pub Option<TranslateFn>);

/// Install the translator used by this request's install routines.
pub fn set_translator(ctx: &Ctx, f: TranslateFn) {
    ctx.st::<SchemaTranslator>().borrow_mut().0 = Some(f);
}

/// Remove the request's translator (English strings again).
pub fn clear_translator(ctx: &Ctx) {
    ctx.st::<SchemaTranslator>().borrow_mut().0 = None;
}

fn translator(ctx: &Ctx) -> Option<TranslateFn> {
    ctx.st::<SchemaTranslator>().borrow().0.clone()
}

/// `__( $text )` in the `default` text domain.
#[allow(non_snake_case)]
pub fn __(ctx: &Ctx, text: &str) -> String {
    if let Some(t) = translator(ctx) {
        return t(ctx, text, "");
    }
    let args = [json!(text), json!("default")];
    let mut s = text.to_string();
    if has_filter(ctx, "gettext") {
        s = apply_filters_str(ctx, "gettext", s, &args);
    }
    if has_filter(ctx, "gettext_default") {
        s = apply_filters_str(ctx, "gettext_default", s, &args);
    }
    s
}

/// `_x( $text, $context )` in the `default` text domain.
pub fn _x(ctx: &Ctx, text: &str, context: &str) -> String {
    if let Some(t) = translator(ctx) {
        return t(ctx, text, context);
    }
    let args = [json!(text), json!(context), json!("default")];
    let mut s = text.to_string();
    if has_filter(ctx, "gettext_with_context") {
        s = apply_filters_str(ctx, "gettext_with_context", s, &args);
    }
    if has_filter(ctx, "gettext_with_context_default") {
        s = apply_filters_str(ctx, "gettext_with_context_default", s, &args);
    }
    s
}

/// PHP `sprintf()` restricted to what translated templates use: `%s`, `%d`, positional
/// `%1$s` / `%2$d` and `%%`. Unknown conversions are copied verbatim.
pub fn sprintf(format: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(format.len() + 32);
    let b = format.as_bytes();
    let mut i = 0;
    let mut next = 0usize;
    let mut lit_start = 0;
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&format[lit_start..i]);
        if b.get(i + 1) == Some(&b'%') {
            out.push('%');
            i += 2;
            lit_start = i;
            continue;
        }
        // %[argnum$]conv
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let (argnum, conv_at) = if j > i + 1 && b.get(j) == Some(&b'$') {
            (
                format[i + 1..j]
                    .parse::<usize>()
                    .ok()
                    .map(|n| n.saturating_sub(1)),
                j + 1,
            )
        } else {
            (None, i + 1)
        };
        match b.get(conv_at) {
            Some(c @ (b's' | b'd')) => {
                let idx = match argnum {
                    Some(n) => n,
                    None => {
                        next += 1;
                        next - 1
                    }
                };
                let a = args.get(idx).copied().unwrap_or("");
                if *c == b'd' {
                    out.push_str(&rf_core::php::intval(a).to_string());
                } else {
                    out.push_str(a);
                }
                i = conv_at + 1;
            }
            _ => {
                out.push('%');
                i += 1;
            }
        }
        lit_start = i;
    }
    out.push_str(&format[lit_start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprintf_like_php() {
        assert_eq!(sprintf("a %s b %s", &["1", "2"]), "a 1 b 2");
        assert_eq!(sprintf("%2$s-%1$s %%", &["x", "y"]), "y-x %");
        assert_eq!(
            sprintf("<a href=\"%s\">x</a>", &["http://e.x/"]),
            "<a href=\"http://e.x/\">x</a>"
        );
        assert_eq!(sprintf("%d%%", &["12abc"]), "12%");
    }
}
