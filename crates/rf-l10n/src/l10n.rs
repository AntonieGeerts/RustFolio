//! Port of `wp-includes/l10n.php`: the gettext API (`__()`, `_x()`, `_n()` ...), locale
//! determination, text domain loading/unloading, available languages and settings
//! translation via i18n schemas.

use crate::controller::TranslationEntry;
use crate::escape::{esc_attr, esc_html};
use crate::state::{
    DomainTranslations, abspath, file_cache, get_stylesheet_directory, get_template_directory, is_admin, is_network_admin,
    option, pagenow, state, wp_installing, wp_is_json_request, wp_lang_dir, wp_plugin_dir, wpmu_plugin_dir, Boot,
};
use crate::textdomain_registry::{get_language_files_from_path, registry_get, registry_has, registry_set, registry_set_custom_path};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use rf_core::hooks::{apply_filters, apply_filters_str, did_action, do_action, doing_filter, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Value, json};

// ---------------------------------------------------------------------------------------
// Boot
// ---------------------------------------------------------------------------------------

/// Lazily performs what `wp-settings.php` does for localization on every request:
/// `load_default_textdomain()` for the determined locale. Called automatically by the
/// translation functions; re-entrant calls (filters translating during boot) are no-ops.
pub fn ensure_boot(ctx: &Ctx) {
    {
        let st = state(ctx);
        let mut st = st.borrow_mut();
        if st.boot != Boot::NotStarted {
            return;
        }
        st.boot = Boot::InProgress;
    }
    load_default_textdomain(ctx, None);
    state(ctx).borrow_mut().boot = Boot::Done;
}

// ---------------------------------------------------------------------------------------
// Locale
// ---------------------------------------------------------------------------------------

/// Applies `WP_Locale_Switcher::filter_locale()` when [`crate::register`] (which installs
/// it as a `locale`/`determine_locale` filter) was not called for this app.
fn maybe_switcher_filter(ctx: &Ctx, locale: String) -> String {
    if ctx.reg::<crate::state::L10nRegistry>().is_some() {
        return locale;
    }
    crate::locale::switched_locale(ctx).unwrap_or(locale)
}

/// `get_locale()`: the site locale (`WPLANG` constant/option, default `en_US`), filtered
/// by `locale`.
pub fn get_locale(ctx: &Ctx) -> String {
    let cached = state(ctx).borrow().locale.clone();
    let locale = match cached {
        Some(l) => l,
        None => {
            let mut locale: Option<String> = state(ctx).borrow().env.local_package.clone();
            if let Some(w) = ctx.cfg().constant("WPLANG") {
                locale = Some(w.to_string());
            }
            let db_locale = option(ctx, "WPLANG");
            if db_locale != Value::Bool(false) {
                locale = Some(to_php_string(&db_locale));
            }
            let locale = match locale {
                Some(l) if !l.is_empty() && l != "0" => l,
                _ => "en_US".to_string(),
            };
            state(ctx).borrow_mut().locale = Some(locale.clone());
            locale
        }
    };
    let l = apply_filters_str(ctx, "locale", locale, &[]);
    maybe_switcher_filter(ctx, l)
}

/// Fetches a user's `locale` meta (`$user->locale`). Consults the `get_user_metadata`
/// filter and the `user_meta` object-cache group before querying the database.
fn user_locale_meta(ctx: &Ctx, user_id: u64) -> Option<String> {
    let check = apply_filters(ctx, "get_user_metadata", Value::Null, &[json!(user_id), json!("locale"), json!(true), json!("user")]);
    if !check.is_null() {
        let v = match check {
            Value::Array(a) => a.into_iter().next().unwrap_or(Value::Null),
            other => other,
        };
        return Some(to_php_string(&v));
    }
    if let Some(Value::Object(m)) = ctx.cache.borrow_mut().get(&user_id.to_string(), "user_meta") {
        return m.get("locale").and_then(|v| match v {
            Value::Array(a) => a.first().map(to_php_string),
            other => Some(to_php_string(other)),
        });
    }
    if user_id == 0 || !ctx.app.has_db() {
        return None;
    }
    let sql = format!("SELECT meta_value FROM {} WHERE user_id = ? AND meta_key = 'locale' ORDER BY umeta_id ASC LIMIT 1", ctx.db().usermeta());
    ctx.db().get_var(&sql, (user_id,)).unwrap_or_else(|e| {
        tracing::warn!(user_id, error = %e, "get_user_locale: usermeta lookup failed");
        None
    })
}

/// `get_user_locale( $user )`: the user's locale (`0` = current user), falling back to
/// [`get_locale`].
pub fn get_user_locale(ctx: &Ctx, user_id: u64) -> String {
    let id = if user_id == 0 { ctx.current_user_id() } else { user_id };
    match user_locale_meta(ctx, id) {
        Some(l) if !l.is_empty() && l != "0" => l,
        _ => get_locale(ctx),
    }
}

/// `sanitize_locale_name()`.
pub fn sanitize_locale_name(ctx: &Ctx, locale_name: &str) -> String {
    let sanitized: String = locale_name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    apply_filters_str(ctx, "sanitize_locale_name", sanitized, &[json!(locale_name)])
}

/// `determine_locale()`: the locale for the current request (user locale in the admin,
/// `wp_lang` on the login screen, the site locale otherwise), filtered by
/// `pre_determine_locale` and `determine_locale`.
pub fn determine_locale(ctx: &Ctx) -> String {
    let pre = apply_filters(ctx, "pre_determine_locale", Value::Null, &[]);
    if let Value::String(s) = &pre
        && !s.is_empty() && s != "0" {
            return s.clone();
        }
    let nonempty = |v: Option<&str>| v.is_some_and(|s| !s.is_empty() && s != "0");
    let mut determined: Option<String> = None;
    let get_wp_lang = ctx.req.query("wp_lang");
    let cookie_wp_lang = ctx.req.cookie("wp_lang");
    if pagenow(ctx) == "wp-login.php" && (nonempty(get_wp_lang) || nonempty(cookie_wp_lang)) {
        determined = Some(if nonempty(get_wp_lang) {
            sanitize_locale_name(ctx, get_wp_lang.unwrap_or(""))
        } else {
            sanitize_locale_name(ctx, cookie_wp_lang.unwrap_or(""))
        });
    } else if is_admin(ctx) || (ctx.req.query("_locale") == Some("user") && wp_is_json_request(ctx)) {
        determined = Some(get_user_locale(ctx, 0));
    } else {
        let language = ctx.req.param("language");
        let local_package = state(ctx).borrow().env.local_package.clone();
        if (nonempty(language) || local_package.is_some()) && wp_installing(ctx) {
            determined = Some(if nonempty(language) {
                sanitize_locale_name(ctx, language.unwrap_or(""))
            } else {
                local_package.unwrap_or_default()
            });
        }
    }
    let determined = match determined {
        Some(d) if !d.is_empty() && d != "0" => d,
        _ => get_locale(ctx),
    };
    let l = apply_filters_str(ctx, "determine_locale", determined, &[]);
    maybe_switcher_filter(ctx, l)
}

// ---------------------------------------------------------------------------------------
// Gettext
// ---------------------------------------------------------------------------------------

/// `WP_Translations::translate()` / `NOOP_Translations::translate()` for a domain.
fn raw_translate(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    if get_translations_for_domain(ctx, domain) == DomainTranslations::Noop {
        return text.to_string();
    }
    let st = state(ctx);
    let mut st = st.borrow_mut();
    st.controller.translate(text, context, domain, None).unwrap_or_else(|| text.to_string())
}

/// `WP_Translations::translate_plural()` / NOOP equivalent.
fn raw_translate_plural(ctx: &Ctx, single: &str, plural: &str, number: i64, context: &str, domain: &str) -> String {
    let english = || if number == 1 { single.to_string() } else { plural.to_string() };
    if get_translations_for_domain(ctx, domain) == DomainTranslations::Noop {
        return english();
    }
    let st = state(ctx);
    let mut st = st.borrow_mut();
    st.controller.translate_plural(&[single, plural], number, context, domain, None).unwrap_or_else(english)
}

/// The translation of `text` (with gettext `context`, empty for none) in `domain` straight
/// from the loaded translation files — `get_translations_for_domain( $domain )->translate(
/// $text, $context )` — **without** the `gettext*` filters. Loads the domain just in time
/// like [`translate`]. Use it where the caller applies the filters itself (e.g. rf-themejson's
/// theme.json translator, which runs `gettext_with_context` on its own).
pub fn translate_raw(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    raw_translate(ctx, text, context, domain)
}

/// Plural counterpart of [`translate_raw`]: `get_translations_for_domain( $domain )->
/// translate_plural( $single, $plural, $number, $context )` without the `ngettext*` filters.
pub fn translate_plural_raw(ctx: &Ctx, single: &str, plural: &str, number: i64, context: &str, domain: &str) -> String {
    raw_translate_plural(ctx, single, plural, number, context, domain)
}

/// `translate( $text, $domain )`: retrieves the translation of `$text` (filters
/// `gettext` and `gettext_{$domain}`).
pub fn translate(ctx: &Ctx, text: &str, domain: &str) -> String {
    let translation = raw_translate(ctx, text, "", domain);
    let args = || [json!(text), json!(domain)];
    let translation =
        if has_filter(ctx, "gettext") { apply_filters_str(ctx, "gettext", translation, &args()) } else { translation };
    let dyn_tag = format!("gettext_{domain}");
    if has_filter(ctx, &dyn_tag) { apply_filters_str(ctx, &dyn_tag, translation, &args()) } else { translation }
}

/// `before_last_bar( $text )`.
pub fn before_last_bar(text: &str) -> &str {
    match text.rfind('|') {
        Some(i) => &text[..i],
        None => text,
    }
}

/// `translate_with_gettext_context( $text, $context, $domain )` (filters
/// `gettext_with_context` and `gettext_with_context_{$domain}`).
pub fn translate_with_gettext_context(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    let translation = raw_translate(ctx, text, context, domain);
    let args = || [json!(text), json!(context), json!(domain)];
    let translation = if has_filter(ctx, "gettext_with_context") {
        apply_filters_str(ctx, "gettext_with_context", translation, &args())
    } else {
        translation
    };
    let dyn_tag = format!("gettext_with_context_{domain}");
    if has_filter(ctx, &dyn_tag) { apply_filters_str(ctx, &dyn_tag, translation, &args()) } else { translation }
}

/// `__( $text, $domain )` — the translation of `$text` (`domain` is usually `"default"`).
#[allow(non_snake_case)]
pub fn __(ctx: &Ctx, text: &str, domain: &str) -> String {
    translate(ctx, text, domain)
}

/// `esc_attr__( $text, $domain )`.
pub fn esc_attr__(ctx: &Ctx, text: &str, domain: &str) -> String {
    esc_attr(ctx, &translate(ctx, text, domain))
}

/// `esc_html__( $text, $domain )`.
pub fn esc_html__(ctx: &Ctx, text: &str, domain: &str) -> String {
    esc_html(ctx, &translate(ctx, text, domain))
}

/// `_e( $text, $domain )` — returns what WordPress would echo.
pub fn _e(ctx: &Ctx, text: &str, domain: &str) -> String {
    translate(ctx, text, domain)
}

/// `esc_attr_e( $text, $domain )` — returns what WordPress would echo.
pub fn esc_attr_e(ctx: &Ctx, text: &str, domain: &str) -> String {
    esc_attr__(ctx, text, domain)
}

/// `esc_html_e( $text, $domain )` — returns what WordPress would echo.
pub fn esc_html_e(ctx: &Ctx, text: &str, domain: &str) -> String {
    esc_html__(ctx, text, domain)
}

/// `_x( $text, $context, $domain )`.
pub fn _x(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    translate_with_gettext_context(ctx, text, context, domain)
}

/// `_ex( $text, $context, $domain )` — returns what WordPress would echo.
pub fn _ex(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    _x(ctx, text, context, domain)
}

/// `esc_attr_x( $text, $context, $domain )`.
pub fn esc_attr_x(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    esc_attr(ctx, &translate_with_gettext_context(ctx, text, context, domain))
}

/// `esc_html_x( $text, $context, $domain )`.
pub fn esc_html_x(ctx: &Ctx, text: &str, context: &str, domain: &str) -> String {
    esc_html(ctx, &translate_with_gettext_context(ctx, text, context, domain))
}

/// `_n( $single, $plural, $number, $domain )` (filters `ngettext`, `ngettext_{$domain}`).
pub fn _n(ctx: &Ctx, single: &str, plural: &str, number: i64, domain: &str) -> String {
    let translation = raw_translate_plural(ctx, single, plural, number, "", domain);
    let args = || [json!(single), json!(plural), json!(number), json!(domain)];
    let translation =
        if has_filter(ctx, "ngettext") { apply_filters_str(ctx, "ngettext", translation, &args()) } else { translation };
    let dyn_tag = format!("ngettext_{domain}");
    if has_filter(ctx, &dyn_tag) { apply_filters_str(ctx, &dyn_tag, translation, &args()) } else { translation }
}

/// `_nx( $single, $plural, $number, $context, $domain )` (filters `ngettext_with_context`,
/// `ngettext_with_context_{$domain}`).
pub fn _nx(ctx: &Ctx, single: &str, plural: &str, number: i64, context: &str, domain: &str) -> String {
    let translation = raw_translate_plural(ctx, single, plural, number, context, domain);
    let args = || [json!(single), json!(plural), json!(number), json!(context), json!(domain)];
    let translation = if has_filter(ctx, "ngettext_with_context") {
        apply_filters_str(ctx, "ngettext_with_context", translation, &args())
    } else {
        translation
    };
    let dyn_tag = format!("ngettext_with_context_{domain}");
    if has_filter(ctx, &dyn_tag) { apply_filters_str(ctx, &dyn_tag, translation, &args()) } else { translation }
}

/// The array returned by `_n_noop()` / `_nx_noop()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoopedPlural {
    pub singular: String,
    pub plural: String,
    pub context: Option<String>,
    pub domain: Option<String>,
}

impl NoopedPlural {
    /// The PHP array form (`[0 => singular, 1 => plural, (2 => context,) 'singular' => ...]`).
    pub fn to_value(&self) -> Value {
        let mut m = rf_core::Map::new();
        m.insert("0".into(), json!(self.singular));
        m.insert("1".into(), json!(self.plural));
        if let Some(c) = &self.context {
            m.insert("2".into(), json!(c));
        }
        m.insert("singular".into(), json!(self.singular));
        m.insert("plural".into(), json!(self.plural));
        m.insert("context".into(), self.context.as_ref().map(|c| json!(c)).unwrap_or(Value::Null));
        m.insert("domain".into(), self.domain.as_ref().map(|c| json!(c)).unwrap_or(Value::Null));
        Value::Object(m)
    }
}

/// `_n_noop( $singular, $plural, $domain )`.
pub fn _n_noop(singular: &str, plural: &str, domain: Option<&str>) -> NoopedPlural {
    NoopedPlural { singular: singular.into(), plural: plural.into(), context: None, domain: domain.map(str::to_string) }
}

/// `_nx_noop( $singular, $plural, $context, $domain )`.
pub fn _nx_noop(singular: &str, plural: &str, context: &str, domain: Option<&str>) -> NoopedPlural {
    NoopedPlural {
        singular: singular.into(),
        plural: plural.into(),
        context: Some(context.into()),
        domain: domain.map(str::to_string),
    }
}

/// `translate_nooped_plural( $nooped_plural, $count, $domain )`.
pub fn translate_nooped_plural(ctx: &Ctx, nooped: &NoopedPlural, count: i64, domain: &str) -> String {
    let domain = match &nooped.domain {
        Some(d) if !d.is_empty() && d != "0" => d.as_str(),
        _ => domain,
    };
    match &nooped.context {
        Some(c) if !c.is_empty() && c != "0" => _nx(ctx, &nooped.singular, &nooped.plural, count, c, domain),
        _ => _n(ctx, &nooped.singular, &nooped.plural, count, domain),
    }
}

/// `translate_user_role( $name, $domain )`.
pub fn translate_user_role(ctx: &Ctx, name: &str, domain: &str) -> String {
    translate_with_gettext_context(ctx, before_last_bar(name), "User role", domain)
}

/// `has_translation( $singular, $textdomain, $locale )`.
pub fn has_translation(ctx: &Ctx, singular: &str, textdomain: &str, locale: Option<&str>) -> bool {
    ensure_boot(ctx);
    state(ctx).borrow_mut().controller.has_translation(singular, textdomain, locale)
}

// ---------------------------------------------------------------------------------------
// Text domains
// ---------------------------------------------------------------------------------------

/// PHP `substr_replace( $s, $rep, -$n )`.
fn substr_replace_tail(s: &str, rep: &str, n: usize) -> String {
    let mut cut = s.len().saturating_sub(n);
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{}", &s[..cut], rep)
}

/// PHP `dirname()` for a file path.
fn php_dirname(p: &str) -> String {
    match p.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => p[..i].to_string(),
        None => ".".into(),
    }
}

/// `load_textdomain( $domain, $mofile, $locale )`: loads a `.mo` file (preferring the
/// `.l10n.php` sibling) into the text domain. Returns whether a file was loaded.
pub fn load_textdomain(ctx: &Ctx, domain: &str, mofile: &str, locale: Option<&str>) -> bool {
    ensure_boot(ctx);
    let loc_v = locale.map(|l| json!(l)).unwrap_or(Value::Null);
    let loaded = apply_filters(ctx, "pre_load_textdomain", Value::Null, &[json!(domain), json!(mofile), loc_v.clone()]);
    if !loaded.is_null() {
        if loaded == Value::Bool(true) {
            state(ctx).borrow_mut().l10n_unloaded.remove(domain);
        }
        return truthy(&loaded);
    }
    let plugin_override = apply_filters(ctx, "override_load_textdomain", Value::Bool(false), &[json!(domain), json!(mofile), loc_v]);
    if truthy(&plugin_override) {
        state(ctx).borrow_mut().l10n_unloaded.remove(domain);
        return true;
    }
    do_action(ctx, "load_textdomain", &[json!(domain), json!(mofile)]);
    let mofile = apply_filters_str(ctx, "load_textdomain_mofile", mofile, &[json!(domain)]);
    let locale = match locale {
        Some(l) if !l.is_empty() => l.to_string(),
        _ => determine_locale(ctx),
    };
    state(ctx).borrow_mut().controller.set_locale(&locale);
    let mut preferred_format = apply_filters_str(ctx, "translation_file_format", "php", &[json!(domain)]);
    if preferred_format != "php" && preferred_format != "mo" {
        preferred_format = "php".into();
    }
    let mut translation_files = Vec::new();
    if preferred_format != "mo" {
        translation_files.push(substr_replace_tail(&mofile, &format!(".l10n.{preferred_format}"), 3));
    }
    translation_files.push(mofile.clone());
    for file in translation_files {
        let file = apply_filters_str(ctx, "load_translation_file", file, &[json!(domain), json!(locale)]);
        let success = {
            let st = state(ctx);
            let mut st = st.borrow_mut();
            st.controller.load_file(file_cache(ctx), &file, domain, Some(&locale))
        };
        if success {
            state(ctx).borrow_mut().l10n.insert(domain.to_string(), DomainTranslations::Translations);
            registry_set(ctx, domain, &locale, Some(&php_dirname(&file)));
            return true;
        }
    }
    false
}

/// `unload_textdomain( $domain, $reloadable )`.
pub fn unload_textdomain(ctx: &Ctx, domain: &str, reloadable: bool) -> bool {
    ensure_boot(ctx);
    let plugin_override = apply_filters(ctx, "override_unload_textdomain", Value::Bool(false), &[json!(domain), json!(reloadable)]);
    if truthy(&plugin_override) {
        if !reloadable {
            state(ctx).borrow_mut().l10n_unloaded.insert(domain.to_string());
        }
        return true;
    }
    do_action(ctx, "unload_textdomain", &[json!(domain), json!(reloadable)]);
    let st = state(ctx);
    let mut st = st.borrow_mut();
    if !reloadable {
        st.controller.unload_textdomain(domain, None);
    }
    match st.l10n.remove(domain) {
        Some(DomainTranslations::Noop) => false,
        Some(DomainTranslations::Translations) => {
            if !reloadable {
                st.l10n_unloaded.insert(domain.to_string());
            }
            true
        }
        None => false,
    }
}

/// `load_default_textdomain( $locale )`: loads `WP_LANG_DIR/{$locale}.mo` (plus the
/// `admin-` file in the admin).
pub fn load_default_textdomain(ctx: &Ctx, locale: Option<&str>) -> bool {
    let locale = match locale {
        Some(l) => l.to_string(),
        None => determine_locale(ctx),
    };
    unload_textdomain(ctx, "default", true);
    let dir = wp_lang_dir(ctx);
    let ret = load_textdomain(ctx, "default", &format!("{dir}/{locale}.mo"), Some(&locale));
    if is_admin(ctx)
        || wp_installing(ctx)
        || ctx.cfg().constant_bool("WP_REPAIRING", false)
        || doing_filter(ctx, Some("wp_maybe_auto_update"))
    {
        load_textdomain(ctx, "default", &format!("{dir}/admin-{locale}.mo"), Some(&locale));
    }
    if is_network_admin(ctx) || ctx.cfg().constant_bool("WP_INSTALLING_NETWORK", false) {
        load_textdomain(ctx, "default", &format!("{dir}/admin-network-{locale}.mo"), Some(&locale));
    }
    ret
}

fn reset_noop(ctx: &Ctx, domain: &str) {
    let st = state(ctx);
    let mut st = st.borrow_mut();
    if st.l10n.get(domain) == Some(&DomainTranslations::Noop) {
        st.l10n.remove(domain);
    }
}

/// `load_plugin_textdomain( $domain, $deprecated, $plugin_rel_path )`: registers the
/// plugin's language directory for just-in-time loading.
pub fn load_plugin_textdomain(ctx: &Ctx, domain: &str, deprecated: Option<&str>, plugin_rel_path: Option<&str>) -> bool {
    ensure_boot(ctx);
    let path = if let Some(rel) = plugin_rel_path {
        format!("{}/{}", wp_plugin_dir(ctx), rel.trim_matches('/'))
    } else if let Some(dep) = deprecated {
        tracing::debug!("load_plugin_textdomain(): the $deprecated argument is deprecated since 2.7.0");
        format!("{}{}", abspath(ctx), dep.trim_matches('/'))
    } else {
        wp_plugin_dir(ctx)
    };
    registry_set_custom_path(ctx, domain, &path);
    reset_noop(ctx, domain);
    true
}

/// `load_muplugin_textdomain( $domain, $mu_plugin_rel_path )`.
pub fn load_muplugin_textdomain(ctx: &Ctx, domain: &str, mu_plugin_rel_path: &str) -> bool {
    ensure_boot(ctx);
    let path = format!("{}/{}", wpmu_plugin_dir(ctx), mu_plugin_rel_path.trim_start_matches('/'));
    registry_set_custom_path(ctx, domain, &path);
    reset_noop(ctx, domain);
    true
}

/// `load_theme_textdomain( $domain, $path )` (default path: the template directory).
pub fn load_theme_textdomain(ctx: &Ctx, domain: &str, path: Option<&str>) -> bool {
    ensure_boot(ctx);
    let path = match path {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => get_template_directory(ctx),
    };
    registry_set_custom_path(ctx, domain, &path);
    reset_noop(ctx, domain);
    true
}

/// `load_child_theme_textdomain( $domain, $path )` (default path: the stylesheet directory).
pub fn load_child_theme_textdomain(ctx: &Ctx, domain: &str, path: Option<&str>) -> bool {
    let path = match path {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => get_stylesheet_directory(ctx),
    };
    load_theme_textdomain(ctx, domain, Some(&path))
}

/// `_doing_it_wrong()` (fires `doing_it_wrong_run`; logged instead of `trigger_error`).
pub fn doing_it_wrong(ctx: &Ctx, function: &str, message: &str, version: &str) {
    do_action(ctx, "doing_it_wrong_run", &[json!(function), json!(message), json!(version)]);
    if ctx.cfg().debug() {
        tracing::warn!("{function} was called incorrectly. {message} (This message was added in version {version}.)");
    }
}

/// `_load_textdomain_just_in_time( $domain )`.
pub fn load_textdomain_just_in_time(ctx: &Ctx, domain: &str) -> bool {
    if domain == "default" || state(ctx).borrow().l10n_unloaded.contains(domain) {
        return false;
    }
    if !registry_has(ctx, domain) {
        return false;
    }
    let locale = determine_locale(ctx);
    let Some(path) = registry_get(ctx, domain, &locale) else {
        return false;
    };
    if !doing_filter(ctx, Some("after_setup_theme")) && did_action(ctx, "after_setup_theme") == 0 {
        let msg = __(ctx, "Translation loading for the %1$s domain was triggered too early. This is usually an indicator for some code in the plugin or theme running too early. Translations should be loaded at the %2$s action or later.", "default")
            .replace("%1$s", &format!("<code>{domain}</code>"))
            .replace("%2$s", "<code>init</code>");
        doing_it_wrong(ctx, "_load_textdomain_just_in_time", &msg, "6.7.0");
    }
    let template_directory = format!("{}/", get_template_directory(ctx).trim_end_matches('/'));
    let stylesheet_directory = format!("{}/", get_stylesheet_directory(ctx).trim_end_matches('/'));
    let mofile = if path.starts_with(&template_directory) || path.starts_with(&stylesheet_directory) {
        format!("{path}{locale}.mo")
    } else {
        format!("{path}{domain}-{locale}.mo")
    };
    load_textdomain(ctx, domain, &mofile, Some(&locale))
}

/// `get_translations_for_domain( $domain )`: whether the domain is backed by loaded
/// translations (`WP_Translations`) or is a `NOOP_Translations` placeholder. Triggers
/// just-in-time loading.
pub fn get_translations_for_domain(ctx: &Ctx, domain: &str) -> DomainTranslations {
    ensure_boot(ctx);
    if let Some(t) = state(ctx).borrow().l10n.get(domain) {
        return *t;
    }
    if load_textdomain_just_in_time(ctx, domain)
        && let Some(t) = state(ctx).borrow().l10n.get(domain) {
            return *t;
        }
    state(ctx).borrow_mut().l10n.insert(domain.to_string(), DomainTranslations::Noop);
    DomainTranslations::Noop
}

/// `is_textdomain_loaded( $domain )`.
pub fn is_textdomain_loaded(ctx: &Ctx, domain: &str) -> bool {
    ensure_boot(ctx);
    state(ctx).borrow().l10n.get(domain) == Some(&DomainTranslations::Translations)
}

/// `WP_Translations::$headers` for a domain.
pub fn get_translation_headers(ctx: &Ctx, domain: &str) -> IndexMap<String, String> {
    if get_translations_for_domain(ctx, domain) == DomainTranslations::Noop {
        return IndexMap::new();
    }
    state(ctx).borrow().controller.get_headers(domain)
}

/// `WP_Translations::$entries` for a domain.
pub fn get_translation_entries(ctx: &Ctx, domain: &str) -> Vec<TranslationEntry> {
    if get_translations_for_domain(ctx, domain) == DomainTranslations::Noop {
        return Vec::new();
    }
    let entries = state(ctx).borrow().controller.get_entries(domain);
    entries.iter().map(|(o, t)| crate::controller::make_entry(o, t)).collect()
}

/// `WP_Translation_Controller::get_instance()->get_locale()`.
pub fn translation_controller_locale(ctx: &Ctx) -> String {
    state(ctx).borrow().controller.get_locale().to_string()
}

/// Direct access to `WP_Translation_Controller::load_file()` for the current request.
pub fn translation_controller_load_file(ctx: &Ctx, file: &str, domain: &str, locale: Option<&str>) -> bool {
    let st = state(ctx);
    let mut st = st.borrow_mut();
    st.controller.load_file(file_cache(ctx), file, domain, locale)
}

// ---------------------------------------------------------------------------------------
// Available languages
// ---------------------------------------------------------------------------------------

/// PHP `basename( $path, $suffix )`.
fn php_basename<'a>(path: &'a str, suffix: &str) -> &'a str {
    let base = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
    match base.strip_suffix(suffix) {
        Some(b) if !b.is_empty() && !suffix.is_empty() => b,
        _ => base,
    }
}

/// `get_available_languages( $dir )`: installed language codes in `WP_LANG_DIR` (or `dir`).
pub fn get_available_languages(ctx: &Ctx, dir: Option<&str>) -> Vec<String> {
    let path = match dir {
        Some(d) => d.to_string(),
        None => wp_lang_dir(ctx),
    };
    let mut languages: Vec<String> = Vec::new();
    for lang_file in get_language_files_from_path(ctx, &path) {
        let f = php_basename(&lang_file, ".mo");
        let f = php_basename(f, ".l10n.php");
        if !f.starts_with("continents-cities") && !f.starts_with("ms-") && !f.starts_with("admin-") && !languages.iter().any(|l| l == f) {
            languages.push(f.to_string());
        }
    }
    let v = apply_filters(ctx, "get_available_languages", json!(languages), &[dir.map(|d| json!(d)).unwrap_or(Value::Null)]);
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// Header data of an installed translation (`wp_get_pomo_file_data()` result).
pub type TranslationFileData = IndexMap<String, String>;

static INSTALLED_RE: Lazy<regex::Regex> =
    Lazy::new(|| regex::Regex::new(r"(?:(.+)-)?([a-z]{2,3}(?:_[A-Z]{2})?(?:_[a-z0-9]+)?)\.(?:mo|l10n\.php)").unwrap());

/// `wp_get_installed_translations( $type )` (`core`, `plugins` or `themes`):
/// text domain → language → headers.
pub fn wp_get_installed_translations(ctx: &Ctx, kind: &str) -> IndexMap<String, IndexMap<String, TranslationFileData>> {
    let mut out: IndexMap<String, IndexMap<String, TranslationFileData>> = IndexMap::new();
    if kind != "themes" && kind != "plugins" && kind != "core" {
        return out;
    }
    let lang = wp_lang_dir(ctx);
    let dir = if kind == "core" { lang } else { format!("{lang}/{kind}") };
    if !std::path::Path::new(&dir).is_dir() {
        return out;
    }
    for file in get_language_files_from_path(ctx, &dir) {
        let base = php_basename(&file, "");
        let Some(m) = INSTALLED_RE.captures(base) else { continue };
        let textdomain = m.get(1).map(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or("default").to_string();
        let language = m.get(2).map(|x| x.as_str()).unwrap_or("").to_string();
        if let Some(stem) = file.strip_suffix(".mo") {
            let pofile = format!("{stem}.po");
            if !std::path::Path::new(&pofile).exists() {
                continue;
            }
            out.entry(textdomain).or_default().insert(language, wp_get_pomo_file_data(ctx, &pofile));
        } else {
            let stem = file.strip_suffix(".l10n.php").unwrap_or(&file);
            let pofile = format!("{stem}.po");
            if std::path::Path::new(&pofile).exists() {
                continue;
            }
            out.entry(textdomain).or_default().insert(language, wp_get_l10n_php_file_data(&file));
        }
    }
    out
}

/// `_cleanup_header_comment()`.
fn cleanup_header_comment(s: &str) -> String {
    static RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"(?s)\s*(?:\*/|\?>).*").unwrap());
    RE.replace(s, "").trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B')).to_string()
}

/// `get_file_data( $file, $default_headers, $context )` (first 8 KiB of the file;
/// `$default_headers` maps field name → header name).
pub fn get_file_data(ctx: &Ctx, file: &str, default_headers: &[(&str, &str)], context: &str) -> IndexMap<String, String> {
    // `file_get_contents( $file, false, null, 0, 8 * KB_IN_BYTES )`: read only the first 8 KiB.
    let data = {
        use std::io::Read;
        let mut buf = Vec::with_capacity(8192);
        if let Ok(f) = std::fs::File::open(file)
            && f.take(8192).read_to_end(&mut buf).is_err()
        {
            buf.clear();
        }
        buf
    };
    let data = String::from_utf8_lossy(&data).replace('\r', "\n");
    let mut all: Vec<(String, String)> = Vec::new();
    if !context.is_empty() {
        let extra = apply_filters(ctx, &format!("extra_{context}_headers"), json!([]), &[]);
        if let Value::Array(a) = extra {
            for h in a {
                let h = to_php_string(&h);
                all.push((h.clone(), h));
            }
        }
    }
    for (k, v) in default_headers {
        if let Some(e) = all.iter_mut().find(|(ek, _)| ek == k) {
            e.1 = v.to_string();
        } else {
            all.push((k.to_string(), v.to_string()));
        }
    }
    let mut out = IndexMap::new();
    for (field, header) in all {
        let val = file_data_header_regex(&header).and_then(|re| re.captures(&data).map(|c| cleanup_header_comment(&c[1]))).unwrap_or_default();
        out.insert(field, val);
    }
    out
}

/// The `get_file_data()` pattern of one header name, compiled once per process (theme and
/// plugin headers are read on every request).
fn file_data_header_regex(header: &str) -> Option<regex::Regex> {
    static CACHE: Lazy<std::sync::Mutex<std::collections::HashMap<String, Option<regex::Regex>>>> = Lazy::new(Default::default);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(re) = cache.get(header) {
        return re.clone();
    }
    let pat = format!(r"(?mi)^(?:[ \t]*<\?php)?[ \t/*#@]*{}:(.*)$", regex::escape(header));
    let re = regex::Regex::new(&pat).ok();
    if cache.len() < 1024 {
        cache.insert(header.to_string(), re.clone());
    }
    re
}

/// `wp_get_pomo_file_data( $po_file )`.
pub fn wp_get_pomo_file_data(ctx: &Ctx, po_file: &str) -> TranslationFileData {
    static RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r#"(\\n)?"$"#).unwrap());
    let headers = get_file_data(
        ctx,
        po_file,
        &[
            ("POT-Creation-Date", "\"POT-Creation-Date"),
            ("PO-Revision-Date", "\"PO-Revision-Date"),
            ("Project-Id-Version", "\"Project-Id-Version"),
            ("X-Generator", "\"X-Generator"),
        ],
        "",
    );
    headers.into_iter().map(|(k, v)| (k, RE.replace(&v, "").into_owned())).collect()
}

/// `wp_get_l10n_php_file_data( $php_file )`.
pub fn wp_get_l10n_php_file_data(php_file: &str) -> TranslationFileData {
    let data = rf_core::phpdata::read_php_data_file(std::path::Path::new(php_file)).unwrap_or(Value::Null);
    let mut result = IndexMap::new();
    for (po, php) in [
        ("POT-Creation-Date", "pot-creation-date"),
        ("PO-Revision-Date", "po-revision-date"),
        ("Project-Id-Version", "project-id-version"),
        ("X-Generator", "x-generator"),
    ] {
        let v = data.get(php).filter(|v| !v.is_null()).map(to_php_string).unwrap_or_default();
        result.insert(po.to_string(), v);
    }
    result
}

/// One entry of `wp_get_available_translations()` as used by [`wp_dropdown_languages`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AvailableTranslation {
    pub language: String,
    pub native_name: String,
    /// First ISO code (`current( $translation['iso'] )`).
    pub iso: String,
}

/// Arguments of [`wp_dropdown_languages`] (`wp_dropdown_languages( $args )`).
#[derive(Debug, Clone)]
pub struct DropdownLanguagesArgs {
    pub id: String,
    pub name: String,
    pub languages: Vec<String>,
    /// Available translations keyed by locale. Empty = read the `available_translations`
    /// site transient (RustFolio does not contact api.wordpress.org here).
    pub translations: IndexMap<String, AvailableTranslation>,
    pub selected: String,
    pub show_available_translations: bool,
    pub show_option_site_default: bool,
    pub show_option_en_us: bool,
    pub explicit_option_en_us: bool,
}

impl Default for DropdownLanguagesArgs {
    fn default() -> Self {
        DropdownLanguagesArgs {
            id: "locale".into(),
            name: "locale".into(),
            languages: Vec::new(),
            translations: IndexMap::new(),
            selected: String::new(),
            show_available_translations: true,
            show_option_site_default: false,
            show_option_en_us: true,
            explicit_option_en_us: false,
        }
    }
}

fn selected_attr(a: &str, b: &str) -> &'static str {
    if a == b { " selected='selected'" } else { "" }
}

/// Reads `available_translations` from the site transient (as stored by
/// `wp_get_available_translations()`).
pub fn cached_available_translations(ctx: &Ctx) -> IndexMap<String, AvailableTranslation> {
    let mut out = IndexMap::new();
    if !ctx.app.has_db() {
        return out;
    }
    if let Value::Object(m) = rf_core::options::get_site_transient(ctx, "available_translations") {
        for (k, v) in m {
            let iso = match v.get("iso") {
                Some(Value::Object(o)) => o.values().next().map(to_php_string).unwrap_or_default(),
                Some(Value::Array(a)) => a.first().map(to_php_string).unwrap_or_default(),
                _ => String::new(),
            };
            out.insert(
                k,
                AvailableTranslation {
                    language: v.get("language").map(to_php_string).unwrap_or_default(),
                    native_name: v.get("native_name").map(to_php_string).unwrap_or_default(),
                    iso,
                },
            );
        }
    }
    out
}

/// `wp_dropdown_languages( $args )` — returns the `<select>` markup (`None` if `id` or
/// `name` is empty).
pub fn wp_dropdown_languages(ctx: &Ctx, args: &DropdownLanguagesArgs) -> Option<String> {
    if args.id.is_empty() || args.name.is_empty() {
        return None;
    }
    let mut selected = args.selected.clone();
    if selected == "en_US" && !args.explicit_option_en_us {
        selected.clear();
    }
    let mut translations = if args.translations.is_empty() { cached_available_translations(ctx) } else { args.translations.clone() };
    let mut languages: Vec<AvailableTranslation> = Vec::new();
    for locale in &args.languages {
        if let Some(t) = translations.shift_remove(locale) {
            languages.push(t);
        } else {
            languages.push(AvailableTranslation { language: locale.clone(), native_name: locale.clone(), iso: String::new() });
        }
    }
    let translations_available = !translations.is_empty() && args.show_available_translations;
    let mut structure: Vec<String> = Vec::new();
    if translations_available {
        structure.push(format!("<optgroup label=\"{}\">", esc_attr_x(ctx, "Installed", "translations", "default")));
    }
    if args.show_option_site_default {
        structure.push(format!(
            "<option value=\"site-default\" data-installed=\"1\"{}>{}</option>",
            selected_attr("site-default", &selected),
            _x(ctx, "Site Default", "default site language", "default")
        ));
    }
    if args.show_option_en_us {
        let value = if args.explicit_option_en_us { "en_US" } else { "" };
        structure.push(format!(
            "<option value=\"{}\" lang=\"en\" data-installed=\"1\"{}>English (United States)</option>",
            esc_attr(ctx, value),
            selected_attr("", &selected)
        ));
    }
    for l in &languages {
        structure.push(format!(
            "<option value=\"{}\" lang=\"{}\"{} data-installed=\"1\">{}</option>",
            esc_attr(ctx, &l.language),
            esc_attr(ctx, &l.iso),
            selected_attr(&l.language, &selected),
            esc_html(ctx, &l.native_name)
        ));
    }
    if translations_available {
        structure.push("</optgroup>".into());
        structure.push(format!("<optgroup label=\"{}\">", esc_attr_x(ctx, "Available", "translations", "default")));
        for t in translations.values() {
            structure.push(format!(
                "<option value=\"{}\" lang=\"{}\"{}>{}</option>",
                esc_attr(ctx, &t.language),
                esc_attr(ctx, &t.iso),
                selected_attr(&t.language, &selected),
                esc_html(ctx, &t.native_name)
            ));
        }
        structure.push("</optgroup>".into());
    }
    Some(format!(
        "<select name=\"{}\" id=\"{}\">{}</select>",
        esc_attr(ctx, &args.name),
        esc_attr(ctx, &args.id),
        structure.join("\n")
    ))
}

// ---------------------------------------------------------------------------------------
// Misc
// ---------------------------------------------------------------------------------------

/// `is_rtl()`.
pub fn is_rtl(ctx: &Ctx) -> bool {
    crate::locale::wp_locale(ctx).is_rtl()
}

/// `switch_to_locale( $locale )`.
pub fn switch_to_locale(ctx: &Ctx, locale: &str) -> bool {
    crate::locale::switch_to_locale_for_user(ctx, locale, None)
}

/// `switch_to_user_locale( $user_id )`.
pub fn switch_to_user_locale(ctx: &Ctx, user_id: u64) -> bool {
    let locale = get_user_locale(ctx, user_id);
    crate::locale::switch_to_locale_for_user(ctx, &locale, Some(user_id))
}

/// `restore_previous_locale()`: the restored locale, `None` (PHP `false`) if not switched.
pub fn restore_previous_locale(ctx: &Ctx) -> Option<String> {
    crate::locale::restore_previous_locale(ctx)
}

/// `restore_current_locale()`.
pub fn restore_current_locale(ctx: &Ctx) -> Option<String> {
    crate::locale::restore_current_locale(ctx)
}

/// `is_locale_switched()`.
pub fn is_locale_switched(ctx: &Ctx) -> bool {
    crate::locale::is_locale_switched(ctx)
}

/// `translate_settings_using_i18n_schema( $i18n_schema, $settings, $textdomain )`.
/// JSON objects in the schema play the role of PHP `stdClass` objects; settings use
/// PHP-array semantics (objects and lists).
pub fn translate_settings_using_i18n_schema(ctx: &Ctx, i18n_schema: &Value, settings: &Value, textdomain: &str) -> Value {
    let schema_empty = match i18n_schema {
        Value::Object(_) => false,
        other => !truthy(other),
    };
    if schema_empty || !truthy(settings) || textdomain.is_empty() || textdomain == "0" {
        return settings.clone();
    }
    match (i18n_schema, settings) {
        (Value::String(ctx_str), Value::String(s)) => Value::String(translate_with_gettext_context(ctx, s, ctx_str, textdomain)),
        (Value::Array(schema), Value::Array(_) | Value::Object(_)) => {
            let item_schema = schema.first().cloned().unwrap_or(Value::Null);
            let values: Vec<Value> = match settings {
                Value::Array(a) => a.clone(),
                Value::Object(m) => m.values().cloned().collect(),
                _ => Vec::new(),
            };
            Value::Array(values.iter().map(|v| translate_settings_using_i18n_schema(ctx, &item_schema, v, textdomain)).collect())
        }
        (Value::Object(schema), Value::Array(_) | Value::Object(_)) => {
            let lookup = |key: &str, value: &Value| -> Value {
                if let Some(s) = schema.get(key).filter(|s| !s.is_null()) {
                    translate_settings_using_i18n_schema(ctx, s, value, textdomain)
                } else if let Some(s) = schema.get("*").filter(|s| !s.is_null()) {
                    translate_settings_using_i18n_schema(ctx, s, value, textdomain)
                } else {
                    value.clone()
                }
            };
            match settings {
                Value::Array(a) => Value::Array(a.iter().enumerate().map(|(i, v)| lookup(&i.to_string(), v)).collect()),
                Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), lookup(k, v))).collect()),
                _ => settings.clone(),
            }
        }
        _ => settings.clone(),
    }
}

/// `wp_get_list_item_separator()`.
pub fn wp_get_list_item_separator(ctx: &Ctx) -> String {
    crate::locale::wp_locale(ctx).get_list_item_separator().to_string()
}

/// `wp_get_word_count_type()`.
pub fn wp_get_word_count_type(ctx: &Ctx) -> String {
    crate::locale::wp_locale(ctx).get_word_count_type().to_string()
}
