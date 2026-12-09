//! Context helpers shared by the formatting modules: safe option access, the
//! gettext filter flow (`__()`, `_x()`, `_n()`), `get_locale()`, `is_admin()` and a
//! pluggable `current_user_can()`.

use rf_core::hooks::{apply_filters, apply_filters_str, has_filter};
use rf_core::{AppBuilder, Ctx, Value, json};
use std::sync::Arc;

/// `get_option( $name )` that works on offline apps (no database): the `pre_option_*`
/// filters still apply and the default is `false`.
pub fn opt(ctx: &Ctx, name: &str) -> Value {
    if ctx.app.has_db() {
        return rf_core::options::get_option(ctx, name);
    }
    let pre = apply_filters(
        ctx,
        &format!("pre_option_{name}"),
        Value::Bool(false),
        &[json!(name), Value::Bool(false)],
    );
    let pre = apply_filters(ctx, "pre_option", pre, &[json!(name), Value::Bool(false)]);
    if pre != Value::Bool(false) {
        return pre;
    }
    apply_filters(
        ctx,
        &format!("default_option_{name}"),
        Value::Bool(false),
        &[json!(name), Value::Bool(true)],
    )
}

/// `(string) get_option( $name )` via [`opt`].
pub fn opt_str(ctx: &Ctx, name: &str) -> String {
    rf_core::php::to_php_string(&opt(ctx, name))
}

/// `get_option( 'blog_charset' )`, defaulting to `UTF-8` when unavailable.
pub fn blog_charset(ctx: &Ctx) -> String {
    let c = opt_str(ctx, "blog_charset");
    if c.is_empty() { "UTF-8".to_string() } else { c }
}

/// `__( $text )`: WordPress' `gettext` / `gettext_default` filters applied to the
/// untranslated text (translation catalogs hook these filters).
pub fn __(ctx: &Ctx, text: &str) -> String {
    if !has_filter(ctx, "gettext") && !has_filter(ctx, "gettext_default") {
        return text.to_string();
    }
    let t = apply_filters_str(ctx, "gettext", text, &[json!(text), json!("default")]);
    apply_filters_str(ctx, "gettext_default", t, &[json!(text), json!("default")])
}

/// `_x( $text, $context )` via the `gettext_with_context` filters.
pub fn _x(ctx: &Ctx, text: &str, context: &str) -> String {
    if !has_filter(ctx, "gettext_with_context") && !has_filter(ctx, "gettext_with_context_default")
    {
        return text.to_string();
    }
    let t = apply_filters_str(
        ctx,
        "gettext_with_context",
        text,
        &[json!(text), json!(context), json!("default")],
    );
    apply_filters_str(
        ctx,
        "gettext_with_context_default",
        t,
        &[json!(text), json!(context), json!("default")],
    )
}

/// `_n( $single, $plural, $number )` via the `ngettext` filters (English plural rule).
pub fn _n(ctx: &Ctx, single: &str, plural: &str, number: i64) -> String {
    let t = if number == 1 { single } else { plural };
    if !has_filter(ctx, "ngettext") && !has_filter(ctx, "ngettext_default") {
        return t.to_string();
    }
    let args = [
        json!(single),
        json!(plural),
        json!(number),
        json!("default"),
    ];
    let t = apply_filters_str(ctx, "ngettext", t, &args);
    apply_filters_str(ctx, "ngettext_default", t, &args)
}

/// `get_locale()`: the `WPLANG` constant/option (default `en_US`), filtered by `locale`.
pub fn get_locale(ctx: &Ctx) -> String {
    let mut locale = ctx
        .cfg()
        .constant("WPLANG")
        .map(str::to_string)
        .unwrap_or_default();
    let db_locale = opt(ctx, "WPLANG");
    if db_locale != Value::Bool(false) {
        locale = rf_core::php::to_php_string(&db_locale);
    }
    if locale.is_empty() {
        locale = "en_US".to_string();
    }
    apply_filters_str(ctx, "locale", locale, &[])
}

/// `is_admin()` (`WP_ADMIN`): `ctx.is_admin()`, the request flag set by the bootstrap from
/// the entry script (true for admin-ajax.php, false for e.g. wp-admin/load-styles.php).
///
/// Only when the request flags were never populated (`ctx.env().pagenow` is empty: a bare
/// `Ctx` in unit tests or tools that skip the bootstrap) is the flag derived from the path
/// (`…/wp-admin/…`).
pub fn is_admin(ctx: &Ctx) -> bool {
    if ctx.is_admin() {
        return true;
    }
    if !ctx.env().pagenow.is_empty() {
        return false;
    }
    let p = ctx.req.path.as_str();
    p == "/wp-admin" || p.ends_with("/wp-admin") || p.contains("/wp-admin/")
}

/// A `current_user_can()` implementation installed by the capabilities layer
/// (rf-models). rf-formatting cannot depend on it, so it looks this registry up.
#[derive(Clone)]
pub struct CapabilityChecker(pub CtxStrPredicate);

/// A shareable `Fn(&Ctx, &str) -> bool` callback.
pub type CtxStrPredicate = Arc<dyn Fn(&Ctx, &str) -> bool + Send + Sync>;

/// Install the `current_user_can()` callback used by kses/mime-type checks.
pub fn set_capability_checker(
    b: &mut AppBuilder,
    f: impl Fn(&Ctx, &str) -> bool + Send + Sync + 'static,
) {
    b.ext.insert(CapabilityChecker(Arc::new(f)));
}

/// `current_user_can( $cap )` through the installed [`CapabilityChecker`]; without one,
/// nobody has any capability (the safe default: kses filters stay active).
pub fn current_user_can(ctx: &Ctx, cap: &str) -> bool {
    match ctx.reg::<CapabilityChecker>() {
        Some(c) => (c.0)(ctx, cap),
        None => false,
    }
}

/// `Value` → `String` with PHP `(string)` semantics.
pub fn vstr(v: &Value) -> String {
    rf_core::php::to_php_string(v)
}

/// A filter result interpreted as a list of strings (`(array)` cast of a PHP array).
pub fn value_to_string_list(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(vstr).collect(),
        Value::Object(m) => m.values().map(vstr).collect(),
        Value::Null => Vec::new(),
        other => vec![vstr(other)],
    }
}

/// A string list as a PHP indexed array value.
pub fn string_list_value<S: AsRef<str>>(l: &[S]) -> Value {
    Value::Array(
        l.iter()
            .map(|s| Value::String(s.as_ref().to_string()))
            .collect(),
    )
}
