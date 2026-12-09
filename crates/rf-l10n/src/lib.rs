//! rf-l10n — WordPress localization and date/time APIs.
//!
//! Ports `wp-includes/l10n.php`, `class-wp-locale.php`, `class-wp-locale-switcher.php`,
//! `class-wp-textdomain-registry.php`, `wp-includes/l10n/*` (`WP_Translation_Controller`,
//! `WP_Translations`, `WP_Translation_File{,_MO,_PHP}`), the relevant parts of
//! `wp-includes/pomo` (MO parsing, `Plural_Forms`, `Translation_Entry`) and the date,
//! time and number formatting functions of `functions.php` / `formatting.php`.
//!
//! # Design
//!
//! * **Boot** ([`register`]): resolves `WP_LANG_DIR`, parses every language pack found
//!   there into the process-wide [`TranslationFileCache`] (inside [`L10nRegistry`]) and
//!   installs `WP_Locale_Switcher`'s `locale`/`determine_locale` filters.
//! * **Per request** ([`L10nState`], `ctx.st::<L10nState>()`): the `$l10n` map, the
//!   translation controller (locale → domain → shared `Arc<TranslationFile>`), the text
//!   domain registry, `$wp_locale` and the locale switcher stack. The first translation
//!   call of a request runs `load_default_textdomain()` for `determine_locale()` — for a
//!   clean `en_US` install that is two failed `realpath()`s, after which every `__()` is
//!   a hash lookup returning the original string.
//! * Translation functions take `&Ctx` and an explicit text domain (`"default"` for core
//!   strings): `__(ctx, "Hello", "default")`.
//!
//! # Public API
//!
//! Gettext ([`l10n`]):
//! * `__(ctx, text, domain) -> String`, [`_e`], [`_x`]`(ctx, text, context, domain)`, [`_ex`],
//!   [`_n`]`(ctx, single, plural, number: i64, domain)`, [`_nx`], [`_n_noop`], [`_nx_noop`] →
//!   [`NoopedPlural`], [`translate_nooped_plural`], [`translate`],
//!   [`translate_with_gettext_context`], [`translate_user_role`], [`before_last_bar`],
//!   [`esc_html__`], [`esc_attr__`], [`esc_html_e`], [`esc_attr_e`], [`esc_html_x`],
//!   [`esc_attr_x`], [`has_translation`]; filter-free lookups [`translate_raw`]`(ctx, text,
//!   context, domain)` and [`translate_plural_raw`]. Filters: `gettext`, `gettext_{domain}`,
//!   `gettext_with_context(_{domain})`, `ngettext(_{domain})`, `ngettext_with_context(_{domain})`.
//! * Escaping ([`escape`]): [`esc_html`], [`esc_attr`], [`wp_specialchars_quotes`]
//!   (`_wp_specialchars( $s, ENT_QUOTES )`, no double encoding, WordPress-exact).
//!
//! Locales and text domains:
//! * [`get_locale`], [`get_user_locale`]`(ctx, user_id)`, [`determine_locale`],
//!   [`sanitize_locale_name`], [`switch_to_locale`], [`switch_to_user_locale`],
//!   [`restore_previous_locale`], [`restore_current_locale`], [`is_locale_switched`], [`is_rtl`].
//! * [`load_textdomain`]`(ctx, domain, mofile, locale) -> bool`, [`unload_textdomain`],
//!   [`load_default_textdomain`], [`load_plugin_textdomain`], [`load_muplugin_textdomain`],
//!   [`load_theme_textdomain`], [`load_child_theme_textdomain`],
//!   [`load_textdomain_just_in_time`], [`get_translations_for_domain`] →
//!   [`DomainTranslations`], [`is_textdomain_loaded`], [`get_translation_headers`],
//!   [`get_translation_entries`].
//! * [`get_available_languages`], [`wp_get_installed_translations`],
//!   [`wp_get_pomo_file_data`], [`wp_get_l10n_php_file_data`], [`get_file_data`],
//!   [`wp_dropdown_languages`], [`translate_settings_using_i18n_schema`],
//!   [`wp_get_list_item_separator`], [`wp_get_word_count_type`].
//! * [`WpLocale`] (`WP_Locale`) via [`wp_locale`]`(ctx) -> Rc<WpLocale>`, [`zeroise`].
//! * Request facts used by `determine_locale()`: [`set_request_env`] / [`RequestEnv`],
//!   [`is_admin`], [`wp_installing`], [`wp_is_json_request`], [`wp_lang_dir`].
//!
//! Translation files ([`translation_file`], [`controller`], [`plural_forms`],
//! [`textdomain_registry`]): [`TranslationFile`] (`create`, `from_mo_bytes`,
//! `from_php_source`, `translate`, `get_plural_form`, `export_mo`, `export_php`,
//! `transform`), [`TranslationController`], [`PluralForms`], [`TranslationEntry`].
//!
//! JavaScript translations ([`script_i18n`]): [`load_script_textdomain`]`(ctx, handle, src,
//! domain, path) -> Option<String>` (JSON), [`load_script_module_textdomain`],
//! [`load_script_textdomain_from_src`], [`load_script_translations`].
//!
//! Dates and numbers ([`date`], [`datetime`], [`number`]):
//! * [`wp_date`]`(ctx, format, Option<ts>, Option<&TimeZone>) -> String`, [`date_i18n`],
//!   [`mysql2date`]`(ctx, format, date, translate) -> Option<String>`, [`current_time`],
//!   [`current_time_mysql`], [`date_create_immutable_from_format`], [`date_create_from_mysql`]
//!   (strict `createFromFormat( 'Y-m-d H:i:s' )`),
//!   [`current_time_timestamp`], [`current_datetime`], [`wp_timezone`],
//!   [`wp_timezone_string`], [`wp_maybe_decline_date`], [`get_gmt_from_date`],
//!   [`get_date_from_gmt`], [`iso8601_timezone_to_offset`], [`iso8601_to_datetime`],
//!   [`mysql_to_rfc3339`], [`get_weekstartend`], [`wp_checkdate`], [`mktime`],
//!   [`wp_timezone_override_offset`] (hooked to `pre_option_gmt_offset` by [`register`]).
//! * PHP date engine: [`DateTime`] (`create` = `date_create()`, `format` = complete PHP
//!   `date()` formatting, `from_timestamp`, `with_timezone`), [`TimeZone`]
//!   (`DateTimeZone`; `new` = `timezone_open()`, `from_identifier`), [`checkdate`].
//! * [`timelib`]: port of PHP's timelib parser (every `strtotime()` / `date_create()`
//!   format, relative expressions, timezone abbreviations, DST gap/overlap resolution):
//!   [`timelib::date_create`], [`timelib::date_create_from_format`], [`timelib::parse_timezone`],
//!   [`strtotime`].
//! * [`number_format_i18n`], [`size_format`], [`human_time_diff`],
//!   [`human_readable_duration`], [`number_format`] and [`php_round`] (PHP 8.3 exact).

pub mod controller;
pub mod date;
pub mod datetime;
pub mod escape;
pub mod l10n;
pub mod locale;
pub mod number;
pub mod plural_forms;
pub mod script_i18n;
pub mod state;
pub mod textdomain_registry;
pub mod timelib;
pub mod translation_file;

pub use controller::{TranslationController, TranslationEntry};
pub use date::*;
pub use datetime::{DateTime, TimeZone, checkdate};
pub use timelib::strtotime;
pub use escape::{esc_attr, esc_html, wp_specialchars_quotes};
pub use l10n::*;
pub use locale::{WpLocale, wp_locale, zeroise};
pub use number::*;
pub use plural_forms::PluralForms;
pub use script_i18n::{load_script_module_textdomain, load_script_textdomain, load_script_textdomain_from_src, load_script_translations};
pub use state::{
    DomainTranslations, L10nRegistry, L10nState, RequestEnv, is_admin, request_env, set_request_env, wp_installing,
    wp_is_json_request, wp_lang_dir,
};
pub use translation_file::{TranslationFile, TranslationFileCache};

use rf_core::AppBuilder;

/// Installs the localization registry at boot: resolves `WP_LANG_DIR`, preloads (parses)
/// every `.mo` / `.l10n.php` file in it and in its `plugins/` and `themes/`
/// subdirectories, and adds `WP_Locale_Switcher::filter_locale()` to the `locale` and
/// `determine_locale` filters.
pub fn register(b: &mut AppBuilder) {
    let lang_dir = state::compute_lang_dir(&b.cfg);
    let reg = b.registry::<L10nRegistry>();
    reg.lang_dir = Some(lang_dir.clone());
    for dir in [lang_dir.clone(), lang_dir.join("plugins"), lang_dir.join("themes")] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = p.to_string_lossy();
            if (name.ends_with(".mo") || name.ends_with(".l10n.php"))
                && let Ok(real) = std::fs::canonicalize(&p) {
                    reg.files.preload(&real);
                }
        }
    }
    for tag in ["locale", "determine_locale"] {
        b.hooks.add_filter(tag, "WP_Locale_Switcher::filter_locale", 10, |ctx, v, _| match locale::switched_locale(ctx) {
            Some(l) => rf_core::Value::String(l),
            None => v,
        });
    }
    // default-filters.php: add_filter( 'pre_option_gmt_offset', 'wp_timezone_override_offset' ).
    b.hooks.add_filter("pre_option_gmt_offset", "wp_timezone_override_offset", 10, |ctx, _v, _| {
        match date::wp_timezone_override_offset(ctx) {
            Some(f) => rf_core::json!(f),
            None => rf_core::Value::Bool(false),
        }
    });
}
