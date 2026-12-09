//! Port of `WP_Translation_Controller` and `WP_Translations`.
//!
//! In WordPress the controller is a per-process singleton, which for PHP means
//! per-request. RustFolio keeps one controller per request (inside
//! [`crate::L10nState`]); the parsed files themselves are shared process-wide through
//! [`crate::translation_file::TranslationFileCache`], so loading a language pack in a
//! request is a hash lookup after the first parse.

use crate::translation_file::{TranslationFile, TranslationFileCache};
use indexmap::IndexMap;
use std::collections::HashMap;
use std::sync::Arc;

/// A located translation: the `\0`-split entries and the file they came from.
#[derive(Debug, Clone)]
pub struct LocatedTranslation {
    pub entries: Vec<String>,
    pub source: Arc<TranslationFile>,
}

/// Text domain → file (`None` = failed to load, PHP `false`).
type DomainFiles = IndexMap<String, Option<Arc<TranslationFile>>>;

/// `WP_Translation_Controller`.
#[derive(Debug, Clone)]
pub struct TranslationController {
    current_locale: String,
    /// locale → text domain → files.
    loaded_translations: HashMap<String, IndexMap<String, Vec<Arc<TranslationFile>>>>,
    /// real path → locale → text domain → file (`None` = failed, PHP `false`).
    loaded_files: HashMap<String, HashMap<String, DomainFiles>>,
}

impl Default for TranslationController {
    fn default() -> Self {
        TranslationController {
            current_locale: "en_US".into(),
            loaded_translations: HashMap::new(),
            loaded_files: HashMap::new(),
        }
    }
}

/// Identifies a loaded file for [`TranslationController::unload_file`].
pub enum FileRef<'a> {
    /// A path (resolved with `realpath()`).
    Path(&'a str),
    /// A file object.
    File(&'a Arc<TranslationFile>),
}

impl TranslationController {
    /// `get_locale()`.
    pub fn get_locale(&self) -> &str {
        &self.current_locale
    }

    /// `set_locale()`.
    pub fn set_locale(&mut self, locale: &str) {
        self.current_locale = locale.to_string();
    }

    /// Whether nothing at all is loaded (fast path for en_US installs).
    pub fn is_empty(&self) -> bool {
        self.loaded_translations.is_empty()
    }

    /// `load_file( $translation_file, $textdomain, $locale )`.
    pub fn load_file(&mut self, cache: &TranslationFileCache, translation_file: &str, textdomain: &str, locale: Option<&str>) -> bool {
        let locale = locale.unwrap_or(&self.current_locale).to_string();
        let Ok(real) = std::fs::canonicalize(translation_file) else {
            return false;
        };
        let Some(real_s) = real.to_str().map(str::to_string) else {
            return false;
        };
        if let Some(Some(moe)) = self.loaded_files.get(&real_s).and_then(|l| l.get(&locale)).and_then(|d| d.get(textdomain)) {
            return moe.error().is_none();
        }
        let existing = self.loaded_files.get(&real_s).and_then(|l| l.get(&locale)).filter(|d| !d.is_empty());
        let moe: Option<Arc<TranslationFile>> = match existing {
            Some(d) => d.values().next().cloned().flatten(),
            // PHP creates the object lazily: parse errors only surface on first lookup.
            None => cache.get(&real),
        };
        self.loaded_files.entry(real_s).or_default().entry(locale.clone()).or_default().insert(textdomain.to_string(), moe.clone());
        let Some(moe) = moe else {
            return false;
        };
        self.loaded_translations.entry(locale).or_default().entry(textdomain.to_string()).or_default().push(moe);
        true
    }

    /// `unload_file( $file, $textdomain, $locale )`.
    pub fn unload_file(&mut self, file: FileRef<'_>, textdomain: &str, locale: Option<&str>) -> bool {
        let path: Option<String> = match &file {
            FileRef::Path(p) => std::fs::canonicalize(p).ok().and_then(|r| r.to_str().map(str::to_string)),
            FileRef::File(_) => None,
        };
        let matches = |moe: &Arc<TranslationFile>| match &file {
            FileRef::File(f) => Arc::ptr_eq(f, moe),
            FileRef::Path(_) => path.as_deref() == Some(moe.get_file()),
        };
        let locales: Vec<String> = match locale {
            Some(l) => vec![l.to_string()],
            None => self.loaded_translations.keys().cloned().collect(),
        };
        for l in locales {
            let Some(files) = self.loaded_translations.get_mut(&l).and_then(|d| d.get_mut(textdomain)) else {
                continue;
            };
            if let Some(pos) = files.iter().position(&matches) {
                let moe = files.remove(pos);
                if let Some(d) = self.loaded_files.get_mut(moe.get_file()).and_then(|m| m.get_mut(&l)) {
                    d.shift_remove(textdomain);
                }
                return true;
            }
        }
        locale.is_some()
    }

    /// `unload_textdomain( $textdomain, $locale )`.
    pub fn unload_textdomain(&mut self, textdomain: &str, locale: Option<&str>) -> bool {
        let mut unloaded = false;
        let locales: Vec<String> = match locale {
            Some(l) => vec![l.to_string()],
            None => self.loaded_translations.keys().cloned().collect(),
        };
        for l in locales {
            let Some(domains) = self.loaded_translations.get_mut(&l) else {
                continue;
            };
            if let Some(files) = domains.shift_remove(textdomain) {
                unloaded = true;
                for moe in files {
                    if let Some(d) = self.loaded_files.get_mut(moe.get_file()).and_then(|m| m.get_mut(&l)) {
                        d.shift_remove(textdomain);
                    }
                }
            }
        }
        unloaded
    }

    /// `is_textdomain_loaded( $textdomain, $locale )`.
    pub fn is_textdomain_loaded(&self, textdomain: &str, locale: Option<&str>) -> bool {
        let locale = locale.unwrap_or(&self.current_locale);
        self.loaded_translations.get(locale).and_then(|d| d.get(textdomain)).is_some_and(|f| !f.is_empty())
    }

    /// `translate( $text, $context, $textdomain, $locale )`.
    pub fn translate(&mut self, text: &str, context: &str, textdomain: &str, locale: Option<&str>) -> Option<String> {
        if self.loaded_translations.is_empty() {
            return None;
        }
        let key = if context.is_empty() { text.to_string() } else { format!("{context}\u{4}{text}") };
        self.locate_translation(&key, textdomain, locale).and_then(|t| t.entries.into_iter().next())
    }

    /// `translate_plural( $plurals, $number, $context, $textdomain, $locale )`.
    pub fn translate_plural(
        &mut self,
        plurals: &[&str],
        number: i64,
        context: &str,
        textdomain: &str,
        locale: Option<&str>,
    ) -> Option<String> {
        if self.loaded_translations.is_empty() {
            return None;
        }
        let prefix = if context.is_empty() { String::new() } else { format!("{context}\u{4}") };
        let joined = format!("{prefix}{}", plurals.join("\0"));
        let t = match self.locate_translation(&joined, textdomain, locale) {
            Some(t) => t,
            None => self.locate_translation(&format!("{prefix}{}", plurals.first().copied().unwrap_or("")), textdomain, locale)?,
        };
        let num = t.source.get_plural_form(number);
        let idx = usize::try_from(num).ok();
        Some(idx.and_then(|i| t.entries.get(i)).or_else(|| t.entries.first()).cloned().unwrap_or_default())
    }

    /// `get_headers( $textdomain )` (header names normalized like `Plural-Forms`).
    pub fn get_headers(&self, textdomain: &str) -> IndexMap<String, String> {
        let mut headers = IndexMap::new();
        for moe in self.get_files(textdomain, None) {
            for (h, v) in moe.headers() {
                headers.insert(normalize_header(h), v.clone());
            }
        }
        headers
    }

    /// `get_entries( $textdomain )`.
    pub fn get_entries(&self, textdomain: &str) -> IndexMap<String, String> {
        let mut entries = IndexMap::new();
        for moe in self.get_files(textdomain, None) {
            for (k, v) in moe.entries() {
                entries.insert(k.clone(), v.clone());
            }
        }
        entries
    }

    /// `locate_translation( $singular, $textdomain, $locale )`.
    pub fn locate_translation(&mut self, singular: &str, textdomain: &str, locale: Option<&str>) -> Option<LocatedTranslation> {
        if self.loaded_translations.is_empty() {
            return None;
        }
        let files: Vec<Arc<TranslationFile>> = self.get_files(textdomain, locale).to_vec();
        for moe in files {
            if let Some(t) = moe.translate(singular) {
                return Some(LocatedTranslation { entries: t.split('\0').map(str::to_string).collect(), source: moe.clone() });
            }
            if moe.error().is_some() {
                // Unload this file, something is wrong.
                self.unload_file(FileRef::File(&moe), textdomain, locale);
            }
        }
        None
    }

    /// `get_files( $textdomain, $locale )`.
    pub fn get_files(&self, textdomain: &str, locale: Option<&str>) -> &[Arc<TranslationFile>] {
        let locale = locale.unwrap_or(&self.current_locale);
        self.loaded_translations.get(locale).and_then(|d| d.get(textdomain)).map(Vec::as_slice).unwrap_or(&[])
    }

    /// `has_translation( $singular, $textdomain, $locale )`.
    pub fn has_translation(&mut self, singular: &str, textdomain: &str, locale: Option<&str>) -> bool {
        let locale = locale.map(str::to_string).unwrap_or_else(|| self.current_locale.clone());
        self.locate_translation(singular, textdomain, Some(&locale)).is_some()
    }
}

/// `normalize_header()`: `plural-forms` → `Plural-Forms`.
pub fn normalize_header(header: &str) -> String {
    header.split('-').map(rf_core::util::ucfirst).collect::<Vec<_>>().join("-")
}

/// A `Translation_Entry` as exposed by `WP_Translations::$entries`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TranslationEntry {
    pub singular: String,
    pub plural: Option<String>,
    pub context: Option<String>,
    pub translations: Vec<String>,
    pub is_plural: bool,
}

impl TranslationEntry {
    /// `Translation_Entry::key()`: `context\4singular` (or the singular), `None` when
    /// the singular is empty... (PHP returns false for a null singular only).
    pub fn key(&self) -> String {
        match &self.context {
            Some(c) if !c.is_empty() => format!("{c}\u{4}{}", self.singular),
            _ => self.singular.clone(),
        }
    }
}

/// `WP_Translations::make_entry()`.
pub fn make_entry(original: &str, translations: &str) -> TranslationEntry {
    let (context, singular) = match original.split_once('\u{4}') {
        Some((c, rest)) => (Some(c.to_string()), rest.split('\u{4}').next().unwrap_or(rest).to_string()),
        None => (None, original.to_string()),
    };
    let translations: Vec<String> = translations.split('\0').map(str::to_string).collect();
    let is_plural = translations.len() > 1;
    TranslationEntry { singular, plural: None, context, translations, is_plural }
}
