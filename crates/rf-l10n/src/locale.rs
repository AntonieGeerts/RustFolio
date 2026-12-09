//! Ports of `WP_Locale` (`wp-includes/class-wp-locale.php`) and `WP_Locale_Switcher`
//! (`wp-includes/class-wp-locale-switcher.php`).

use crate::l10n::{__, _x};
use crate::state::state;
use indexmap::IndexMap;
use rf_core::hooks::do_action;
use rf_core::{Ctx, json};
use std::rc::Rc;

/// `WP_Locale::$number_format`.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberFormat {
    pub thousands_sep: String,
    pub decimal_point: String,
}

/// `WP_Locale` — translated weekday/month names, meridiems, number format, text
/// direction, list separator and word count type of the current locale.
#[derive(Debug, Clone, PartialEq)]
pub struct WpLocale {
    /// Weekday names, 0 = Sunday.
    pub weekday: Vec<String>,
    /// Weekday name → one-letter initial.
    pub weekday_initial: IndexMap<String, String>,
    /// Weekday name → three-letter abbreviation.
    pub weekday_abbrev: IndexMap<String, String>,
    /// `'01'`..`'12'` → month name.
    pub month: IndexMap<String, String>,
    /// `'01'`..`'12'` → genitive month name.
    pub month_genitive: IndexMap<String, String>,
    /// Month name → abbreviation.
    pub month_abbrev: IndexMap<String, String>,
    /// `am`, `pm`, `AM`, `PM` → translation.
    pub meridiem: IndexMap<String, String>,
    pub text_direction: String,
    pub number_format: NumberFormat,
    pub list_item_separator: String,
    pub word_count_type: String,
}

/// `zeroise( $number, $threshold )` — `sprintf( '%0{threshold}s', $number )`.
pub fn zeroise(number: impl std::fmt::Display, threshold: usize) -> String {
    format!("{:0>threshold$}", number.to_string())
}

impl WpLocale {
    /// `new WP_Locale()` (`init()`), translating through the current request's text domains.
    pub fn new(ctx: &Ctx) -> WpLocale {
        let weekday: Vec<String> =
            ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"].iter().map(|d| __(ctx, d, "default")).collect();
        let initials = [
            ("S", "Sunday initial"),
            ("M", "Monday initial"),
            ("T", "Tuesday initial"),
            ("W", "Wednesday initial"),
            ("T", "Thursday initial"),
            ("F", "Friday initial"),
            ("S", "Saturday initial"),
        ];
        let mut weekday_initial = IndexMap::new();
        for (i, (t, c)) in initials.iter().enumerate() {
            weekday_initial.insert(weekday[i].clone(), _x(ctx, t, c, "default"));
        }
        let mut weekday_abbrev = IndexMap::new();
        for (i, a) in ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].iter().enumerate() {
            weekday_abbrev.insert(weekday[i].clone(), __(ctx, a, "default"));
        }
        let months =
            ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        let mut month = IndexMap::new();
        for (i, m) in months.iter().enumerate() {
            month.insert(format!("{:02}", i + 1), __(ctx, m, "default"));
        }
        let mut month_genitive = IndexMap::new();
        for (i, m) in months.iter().enumerate() {
            month_genitive.insert(format!("{:02}", i + 1), _x(ctx, m, "genitive", "default"));
        }
        let abbrevs = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let mut month_abbrev = IndexMap::new();
        for (i, a) in abbrevs.iter().enumerate() {
            let name = month[&format!("{:02}", i + 1)].clone();
            month_abbrev.insert(name, _x(ctx, a, &format!("{} abbreviation", months[i]), "default"));
        }
        let mut meridiem = IndexMap::new();
        for m in ["am", "pm", "AM", "PM"] {
            meridiem.insert(m.to_string(), __(ctx, m, "default"));
        }
        let thousands_sep = __(ctx, "number_format_thousands_sep", "default").replace(' ', "&nbsp;");
        let thousands_sep = if thousands_sep == "number_format_thousands_sep" { ",".to_string() } else { thousands_sep };
        let decimal_point = __(ctx, "number_format_decimal_point", "default");
        let decimal_point = if decimal_point == "number_format_decimal_point" { ".".to_string() } else { decimal_point };
        let list_item_separator = __(ctx, ", ", "default");
        let env_dir = state(ctx).borrow().env.text_direction.clone();
        let text_direction = match env_dir {
            Some(d) => d,
            None => {
                if _x(ctx, "ltr", "text direction", "default") == "rtl" {
                    "rtl".to_string()
                } else {
                    "ltr".to_string()
                }
            }
        };
        let wct = _x(ctx, "words", "Word count type. Do not translate!", "default");
        let word_count_type = if wct == "characters_excluding_spaces" || wct == "characters_including_spaces" { wct } else { "words".into() };
        WpLocale {
            weekday,
            weekday_initial,
            weekday_abbrev,
            month,
            month_genitive,
            month_abbrev,
            meridiem,
            text_direction,
            number_format: NumberFormat { thousands_sep, decimal_point },
            list_item_separator,
            word_count_type,
        }
    }

    /// `get_weekday( $weekday_number )` (0 = Sunday).
    pub fn get_weekday(&self, weekday_number: usize) -> &str {
        self.weekday.get(weekday_number).map(String::as_str).unwrap_or("")
    }

    /// `get_weekday_initial( $weekday_name )`.
    pub fn get_weekday_initial(&self, weekday_name: &str) -> &str {
        self.weekday_initial.get(weekday_name).map(String::as_str).unwrap_or("")
    }

    /// `get_weekday_abbrev( $weekday_name )`.
    pub fn get_weekday_abbrev(&self, weekday_name: &str) -> &str {
        self.weekday_abbrev.get(weekday_name).map(String::as_str).unwrap_or("")
    }

    /// `get_month( $month_number )` (`1`, `'01'` ...); `""` if out of range.
    pub fn get_month(&self, month_number: impl std::fmt::Display) -> &str {
        self.month.get(&zeroise(month_number, 2)).map(String::as_str).unwrap_or("")
    }

    /// `get_month_abbrev( $month_name )`.
    pub fn get_month_abbrev(&self, month_name: &str) -> &str {
        self.month_abbrev.get(month_name).map(String::as_str).unwrap_or("")
    }

    /// `get_month_genitive( $month_number )`.
    pub fn get_month_genitive(&self, month_number: impl std::fmt::Display) -> &str {
        self.month_genitive.get(&zeroise(month_number, 2)).map(String::as_str).unwrap_or("")
    }

    /// `get_meridiem( $meridiem )`.
    pub fn get_meridiem(&self, meridiem: &str) -> &str {
        self.meridiem.get(meridiem).map(String::as_str).unwrap_or("")
    }

    /// `is_rtl()`.
    pub fn is_rtl(&self) -> bool {
        self.text_direction == "rtl"
    }

    /// `get_list_item_separator()`.
    pub fn get_list_item_separator(&self) -> &str {
        &self.list_item_separator
    }

    /// `get_word_count_type()`.
    pub fn get_word_count_type(&self) -> &str {
        &self.word_count_type
    }
}

/// The request's `$wp_locale` (created on first use, recreated on locale switches).
pub fn wp_locale(ctx: &Ctx) -> Rc<WpLocale> {
    crate::l10n::ensure_boot(ctx);
    if let Some(l) = state(ctx).borrow().wp_locale.clone() {
        return l;
    }
    let l = Rc::new(WpLocale::new(ctx));
    state(ctx).borrow_mut().wp_locale = Some(l.clone());
    l
}

/// Drops the cached `$wp_locale` so the next [`wp_locale`] call rebuilds it.
pub fn reset_wp_locale(ctx: &Ctx) {
    state(ctx).borrow_mut().wp_locale = None;
}

/// `WP_Locale_Switcher` state.
#[derive(Debug, Clone, Default)]
pub struct LocaleSwitcher {
    /// Stack of `(locale, user_id)`.
    pub stack: Vec<(String, Option<u64>)>,
    pub original_locale: String,
    pub available_languages: Vec<String>,
}

fn switcher_init(ctx: &Ctx) {
    if state(ctx).borrow().switcher.is_some() {
        return;
    }
    let original_locale = crate::l10n::determine_locale(ctx);
    let mut available_languages = vec!["en_US".to_string()];
    available_languages.extend(crate::l10n::get_available_languages(ctx, None));
    let st = state(ctx);
    let mut st = st.borrow_mut();
    if st.switcher.is_none() {
        st.switcher = Some(LocaleSwitcher { stack: Vec::new(), original_locale, available_languages });
    }
}

/// `WP_Locale_Switcher::filter_locale()`: the switched locale, if any.
pub fn switched_locale(ctx: &Ctx) -> Option<String> {
    state(ctx).borrow().switcher.as_ref().and_then(|s| s.stack.last().map(|e| e.0.clone()))
}

/// `WP_Locale_Switcher::get_switched_user_id()`.
pub fn get_switched_user_id(ctx: &Ctx) -> Option<u64> {
    state(ctx).borrow().switcher.as_ref().and_then(|s| s.stack.last().and_then(|e| e.1))
}

/// `switch_to_locale( $locale )` / `WP_Locale_Switcher::switch_to_locale( $locale, $user_id )`.
pub fn switch_to_locale_for_user(ctx: &Ctx, locale: &str, user_id: Option<u64>) -> bool {
    crate::l10n::ensure_boot(ctx);
    switcher_init(ctx);
    let current = crate::l10n::determine_locale(ctx);
    if current == locale {
        return false;
    }
    let available = {
        let st = state(ctx);
        let st = st.borrow();
        st.switcher.as_ref().is_some_and(|s| s.available_languages.iter().any(|l| l == locale))
    };
    if !available {
        return false;
    }
    if let Some(s) = state(ctx).borrow_mut().switcher.as_mut() {
        s.stack.push((locale.to_string(), user_id));
    }
    change_locale(ctx, locale);
    do_action(ctx, "switch_locale", &[json!(locale), user_id.map(|u| json!(u)).unwrap_or(json!(false))]);
    true
}

/// `restore_previous_locale()`: returns the restored locale, `None` if nothing was switched.
pub fn restore_previous_locale(ctx: &Ctx) -> Option<String> {
    let (previous, locale) = {
        let st = state(ctx);
        let mut st = st.borrow_mut();
        let sw = st.switcher.as_mut()?;
        let previous = sw.stack.pop()?;
        let locale = match sw.stack.last() {
            Some(e) if !e.0.is_empty() => e.0.clone(),
            _ => sw.original_locale.clone(),
        };
        (previous, locale)
    };
    change_locale(ctx, &locale);
    do_action(ctx, "restore_previous_locale", &[json!(locale), json!(previous.0)]);
    Some(locale)
}

/// `restore_current_locale()`.
pub fn restore_current_locale(ctx: &Ctx) -> Option<String> {
    {
        let st = state(ctx);
        let mut st = st.borrow_mut();
        let sw = st.switcher.as_mut()?;
        if sw.stack.is_empty() {
            return None;
        }
        sw.stack = vec![(sw.original_locale.clone(), None)];
    }
    restore_previous_locale(ctx)
}

/// `is_locale_switched()`.
pub fn is_locale_switched(ctx: &Ctx) -> bool {
    state(ctx).borrow().switcher.as_ref().is_some_and(|s| !s.stack.is_empty())
}

/// `WP_Locale_Switcher::change_locale()` (with `load_translations()`).
fn change_locale(ctx: &Ctx, locale: &str) {
    let domains: Vec<String> = state(ctx).borrow().l10n.keys().cloned().collect();
    crate::l10n::load_default_textdomain(ctx, Some(locale));
    for domain in domains {
        if domain == "default" {
            continue;
        }
        crate::l10n::unload_textdomain(ctx, &domain, true);
        crate::l10n::get_translations_for_domain(ctx, &domain);
    }
    reset_wp_locale(ctx);
    let _ = wp_locale(ctx);
    state(ctx).borrow_mut().controller.set_locale(locale);
    do_action(ctx, "change_locale", &[json!(locale)]);
}
