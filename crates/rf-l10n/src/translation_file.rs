//! Port of `WP_Translation_File`, `WP_Translation_File_MO` and `WP_Translation_File_PHP`
//! (`wp-includes/l10n/`): parsing (and exporting) `.mo` and `.l10n.php` translation files.
//!
//! Files are parsed eagerly and shared process-wide through [`TranslationFileCache`]
//! (keyed by real path, invalidated when the file's mtime/size change).

use crate::plural_forms::{PluralForms, make_plural_form_function, nplurals_and_expression_from_header};
use indexmap::IndexMap;
use once_cell::sync::OnceCell;
use parking_lot::RwLock;
use rf_core::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// `WP_Translation_File_MO::MAGIC_MARKER`.
pub const MO_MAGIC_MARKER: u32 = 0x9504_12de;

/// The file flavor (`WP_Translation_File_MO` / `WP_Translation_File_PHP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslationFileType {
    Mo,
    Php,
}

impl TranslationFileType {
    /// Type from a file name's extension (`substr( $file, strrpos( $file, '.' ) + 1 )`).
    pub fn from_path(file: &str) -> Option<TranslationFileType> {
        let ext = file.rsplit_once('.').map(|(_, e)| e)?;
        Self::from_ext(ext)
    }
    /// `'mo'` / `'php'`.
    pub fn from_ext(ext: &str) -> Option<TranslationFileType> {
        match ext {
            "mo" => Some(TranslationFileType::Mo),
            "php" => Some(TranslationFileType::Php),
            _ => None,
        }
    }
}

/// `WP_Translation_File` (with the MO and PHP subclasses folded in).
#[derive(Debug)]
pub struct TranslationFile {
    file: String,
    kind: TranslationFileType,
    /// Headers with lower-cased names.
    headers: IndexMap<String, String>,
    /// Original (with `context\x04` prefix, without the plural part) → translation
    /// (plural forms joined with `\0`).
    entries: IndexMap<String, String>,
    error: Option<String>,
    /// `'N'` (big endian) or `'V'` (little endian) for MO files.
    big_endian: bool,
    plural_forms: OnceCell<Option<PluralForms>>,
}

impl TranslationFile {
    fn empty(file: &str, kind: TranslationFileType) -> TranslationFile {
        TranslationFile {
            file: file.to_string(),
            kind,
            headers: IndexMap::new(),
            entries: IndexMap::new(),
            error: None,
            big_endian: false,
            plural_forms: OnceCell::new(),
        }
    }

    /// `WP_Translation_File::create( $file, $filetype )`: `None` if the file is not
    /// readable or of an unknown type. The file is parsed right away; parse problems are
    /// reported through [`TranslationFile::error`] like PHP's lazily parsed objects.
    pub fn create(file: &str, filetype: Option<&str>) -> Option<TranslationFile> {
        let kind = match filetype {
            Some(t) => TranslationFileType::from_ext(t)?,
            None => TranslationFileType::from_path(file)?,
        };
        let bytes = std::fs::read(file).ok()?;
        Some(match kind {
            TranslationFileType::Mo => Self::from_mo_bytes(file, &bytes),
            TranslationFileType::Php => Self::from_php_source(file, &String::from_utf8_lossy(&bytes)),
        })
    }

    /// Parses MO data (`WP_Translation_File_MO::parse_file()`).
    pub fn from_mo_bytes(file: &str, data: &[u8]) -> TranslationFile {
        let mut tf = Self::empty(file, TranslationFileType::Mo);
        tf.parse_mo(data);
        tf
    }

    /// Parses `.l10n.php` source (`WP_Translation_File_PHP::parse_file()`), reading the
    /// returned array with `rf_core::phpdata` (no PHP is executed).
    pub fn from_php_source(file: &str, src: &str) -> TranslationFile {
        let mut tf = Self::empty(file, TranslationFileType::Php);
        let result = rf_core::phpdata::parse_php_return(src).ok();
        let map = match result {
            Some(Value::Object(m)) if !m.is_empty() => m,
            Some(Value::Array(a)) if !a.is_empty() => {
                a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect()
            }
            _ => {
                tf.error = Some("Invalid data".into());
                return tf;
            }
        };
        for (k, v) in map {
            if k == "messages" {
                match v {
                    Value::Object(msgs) => {
                        for (orig, tr) in msgs {
                            tf.entries.insert(orig, rf_core::php::to_php_string(&tr));
                        }
                        continue;
                    }
                    Value::Array(list) => {
                        for (i, tr) in list.into_iter().enumerate() {
                            tf.entries.insert(i.to_string(), rf_core::php::to_php_string(&tr));
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            // array_change_key_case() — later duplicates win.
            tf.headers.insert(k.to_ascii_lowercase(), rf_core::php::to_php_string(&v));
        }
        tf
    }

    /// Builds a file object from already known headers and entries (used by exporters/tests).
    pub fn from_parts(
        file: &str,
        kind: TranslationFileType,
        headers: IndexMap<String, String>,
        entries: IndexMap<String, String>,
    ) -> TranslationFile {
        let mut tf = Self::empty(file, kind);
        tf.headers = headers;
        tf.entries = entries;
        tf
    }

    fn parse_mo(&mut self, data: &[u8]) {
        let file_length = data.len();
        if file_length < 24 {
            self.error = Some("Invalid data".into());
            return;
        }
        let big = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let little = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        if big == MO_MAGIC_MARKER {
            self.big_endian = true;
        } else if little == MO_MAGIC_MARKER {
            self.big_endian = false;
        } else {
            self.error = Some("Magic marker does not exist".into());
            return;
        }
        let be = self.big_endian;
        let rd = |off: usize| -> Option<u32> {
            let b = data.get(off..off + 4)?;
            Some(if be { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) })
        };
        // unpack() of a too-short header fails silently in PHP (no error set).
        let (Some(rev), Some(total), Some(originals_addr), Some(translations_addr), Some(_hash_length), Some(hash_addr)) =
            (rd(4), rd(8), rd(12), rd(16), rd(20), rd(24))
        else {
            return;
        };
        let originals_length = translations_addr as i64 - originals_addr as i64;
        let translations_length = hash_addr as i64 - translations_addr as i64;
        if rev > 0 {
            self.error = Some("Unsupported revision".into());
            return;
        }
        if translations_addr as usize > file_length || originals_addr as usize > file_length {
            self.error = Some("Invalid data".into());
            return;
        }
        let original_data = php_substr(data, originals_addr as i64, Some(originals_length));
        let translations_data = php_substr(data, translations_addr as i64, Some(translations_length));
        // `for ( $i = 0; $i < $total; $i++ )` over `str_split( ..., 8 )` chunks; missing or
        // short chunks fail to unpack and are skipped.
        let n = original_data.len().div_ceil(8).min(total as usize);
        for i in 0..n {
            let o = original_data.get(i * 8..i * 8 + 8);
            let t = translations_data.get(i * 8..i * 8 + 8);
            let (Some(o), Some(t)) = (o, t) else { continue };
            let u = |b: &[u8]| -> u32 {
                if be { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) }
            };
            let (o_len, o_pos) = (u(&o[0..4]), u(&o[4..8]));
            let (t_len, t_pos) = (u(&t[0..4]), u(&t[4..8]));
            let original = php_substr(data, o_pos as i64, Some(o_len as i64));
            let mut translation = php_substr(data, t_pos as i64, Some(t_len as i64));
            // GlotPress bug: rtrim( $translation, "\0" ).
            while translation.last() == Some(&0) {
                translation = &translation[..translation.len() - 1];
            }
            let translation = String::from_utf8_lossy(translation).into_owned();
            if original.is_empty() {
                for meta_line in translation.split('\n') {
                    if meta_line.is_empty() {
                        continue;
                    }
                    // A line without ':' becomes a header with a null (empty) value.
                    let (name, value) = meta_line.split_once(':').unwrap_or((meta_line, ""));
                    self.headers.insert(php_trim(name).to_ascii_lowercase(), php_trim(value).to_string());
                }
            } else {
                // Use the singular as key; plural forms of the original are irrelevant.
                let original = String::from_utf8_lossy(original);
                let key = original.split('\0').next().unwrap_or("").to_string();
                self.entries.insert(key, translation);
            }
        }
    }

    /// `headers()` (lower-cased names).
    pub fn headers(&self) -> &IndexMap<String, String> {
        &self.headers
    }

    /// `entries()`.
    pub fn entries(&self) -> &IndexMap<String, String> {
        &self.entries
    }

    /// `error()`.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// `get_file()`.
    pub fn get_file(&self) -> &str {
        &self.file
    }

    /// The file type.
    pub fn kind(&self) -> TranslationFileType {
        self.kind
    }

    /// `translate( $text )`: the raw translation (plural forms joined by `\0`).
    pub fn translate(&self, text: &str) -> Option<&str> {
        self.entries.get(text).map(String::as_str)
    }

    /// `get_plural_form( $number )`.
    pub fn get_plural_form(&self, number: i64) -> i64 {
        let pf = self.plural_forms.get_or_init(|| {
            self.headers.get("plural-forms").map(|h| {
                let (_, expr) = nplurals_and_expression_from_header(h);
                make_plural_form_function(&expr)
            })
        });
        match pf {
            Some(f) => f.get(number).unwrap_or(if number == 1 { 0 } else { 1 }),
            None => {
                if number == 1 {
                    0
                } else {
                    1
                }
            }
        }
    }

    /// `WP_Translation_File_MO::export()` — MO bytes (little endian unless the source
    /// was big endian).
    pub fn export_mo(&self) -> Vec<u8> {
        let mut headers_string = String::new();
        for (h, v) in &self.headers {
            headers_string.push_str(&format!("{h}: {v}\n"));
        }
        let mut entries: Vec<(&str, &str)> = vec![("", headers_string.as_str())];
        for (k, v) in &self.entries {
            if k.is_empty() {
                entries[0].1 = v.as_str();
                continue;
            }
            entries.push((k.as_str(), v.as_str()));
        }
        let be = self.big_endian;
        let pack = |out: &mut Vec<u8>, v: u32| {
            if be {
                out.extend_from_slice(&v.to_be_bytes());
            } else {
                out.extend_from_slice(&v.to_le_bytes());
            }
        };
        let entry_count = entries.len() as u32;
        let bytes_for_entries = entry_count * 4 * 2;
        let originals_addr = 28u32;
        let translations_addr = originals_addr + bytes_for_entries;
        let hash_addr = translations_addr + bytes_for_entries;
        let mut entry_offsets = hash_addr;
        let mut out = Vec::new();
        for v in [MO_MAGIC_MARKER, 0, entry_count, originals_addr, translations_addr, 0, hash_addr] {
            pack(&mut out, v);
        }
        let mut o_entries = Vec::new();
        let mut t_entries = Vec::new();
        let mut o_addr = Vec::new();
        let mut t_addr = Vec::new();
        for (o, _) in &entries {
            pack(&mut o_addr, o.len() as u32);
            pack(&mut o_addr, entry_offsets);
            entry_offsets += o.len() as u32 + 1;
            o_entries.extend_from_slice(o.as_bytes());
            o_entries.push(0);
        }
        for (_, t) in &entries {
            pack(&mut t_addr, t.len() as u32);
            pack(&mut t_addr, entry_offsets);
            entry_offsets += t.len() as u32 + 1;
            t_entries.extend_from_slice(t.as_bytes());
            t_entries.push(0);
        }
        out.extend(o_addr);
        out.extend(t_addr);
        out.extend(o_entries);
        out.extend(t_entries);
        out
    }

    /// `WP_Translation_File_PHP::export()` — `.l10n.php` source.
    pub fn export_php(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for (k, v) in &self.headers {
            if k == "messages" {
                continue;
            }
            parts.push(format!("{}=>{}", var_export_key(k), var_export_str(v)));
        }
        let is_list = self.entries.keys().enumerate().all(|(i, k)| *k == i.to_string());
        let msgs: Vec<String> = self
            .entries
            .iter()
            .map(|(k, v)| if is_list { var_export_str(v) } else { format!("{}=>{}", var_export_key(k), var_export_str(v)) })
            .collect();
        parts.push(format!("'messages'=>[{}]", msgs.join(",")));
        format!("<?php\nreturn [{}];\n", parts.join(","))
    }

    /// `WP_Translation_File::transform( $file, $filetype )`: converts a translation file
    /// to the other format. `None` on failure.
    pub fn transform(file: &str, filetype: &str) -> Option<Vec<u8>> {
        let source = TranslationFile::create(file, None)?;
        if source.error().is_some() {
            return None;
        }
        let kind = TranslationFileType::from_ext(filetype)?;
        let dest = TranslationFile::from_parts("", kind, source.headers.clone(), source.entries.clone());
        Some(match kind {
            TranslationFileType::Mo => dest.export_mo(),
            TranslationFileType::Php => dest.export_php().into_bytes(),
        })
    }
}

/// PHP `trim()` with the default character list.
fn php_trim(s: &str) -> &str {
    crate::plural_forms::php_trim(s)
}

/// PHP `substr()` on bytes.
fn php_substr(data: &[u8], start: i64, len: Option<i64>) -> &[u8] {
    let n = data.len() as i64;
    let mut s = if start < 0 { (n + start).max(0) } else { start };
    if s > n {
        s = n;
    }
    let e = match len {
        None => n,
        Some(l) if l < 0 => (n + l).max(s),
        Some(l) => (s + l).min(n),
    };
    &data[s as usize..e.max(s) as usize]
}

/// `var_export()` of a string (NUL bytes become `' . "\0" . '`).
pub(crate) fn var_export_str(s: &str) -> String {
    let esc = |p: &str| format!("'{}'", p.replace('\\', "\\\\").replace('\'', "\\'"));
    s.split('\0').map(esc).collect::<Vec<_>>().join(" . \"\\0\" . ")
}

/// `var_export()` of an array key (canonical integer strings are integer keys in PHP).
fn var_export_key(k: &str) -> String {
    if is_php_int_key(k) { k.to_string() } else { var_export_str(k) }
}

/// Whether PHP would store this string key as an integer key.
pub(crate) fn is_php_int_key(k: &str) -> bool {
    let digits = k.strip_prefix('-').unwrap_or(k);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if digits.len() > 1 && digits.starts_with('0') || k == "-0" {
        return false;
    }
    k.parse::<i64>().is_ok()
}

/// Cache entry: (mtime, size, parsed file).
type CacheEntry = (Option<SystemTime>, u64, Arc<TranslationFile>);

/// Process-wide cache of parsed translation files (keyed by real path).
#[derive(Default)]
pub struct TranslationFileCache {
    files: RwLock<HashMap<PathBuf, CacheEntry>>,
}

impl TranslationFileCache {
    /// Returns the parsed file at `path` (a real path), re-parsing if it changed on disk.
    /// `None` if it is unreadable or of an unknown type.
    pub fn get(&self, path: &Path) -> Option<Arc<TranslationFile>> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let mtime = meta.modified().ok();
        let len = meta.len();
        if let Some((m, l, f)) = self.files.read().get(path)
            && *m == mtime && *l == len {
                return Some(f.clone());
            }
        let file = Arc::new(TranslationFile::create(path.to_str()?, None)?);
        self.files.write().insert(path.to_path_buf(), (mtime, len, file.clone()));
        Some(file)
    }

    /// Parses a file into the cache (used at boot to preload language packs).
    pub fn preload(&self, path: &Path) -> bool {
        self.get(path).is_some()
    }

    /// Number of cached files.
    pub fn len(&self) -> usize {
        self.files.read().len()
    }

    /// Whether the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.files.read().is_empty()
    }

    /// Drops every cached file.
    pub fn clear(&self) {
        self.files.write().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mo_roundtrip() {
        let mut headers = IndexMap::new();
        headers.insert("plural-forms".to_string(), "nplurals=2; plural=n != 1;".to_string());
        headers.insert("language".to_string(), "de_DE".to_string());
        let mut entries = IndexMap::new();
        entries.insert("Hello".to_string(), "Hallo".to_string());
        entries.insert("verb\u{4}Post".to_string(), "Veröffentlichen".to_string());
        entries.insert("%s item".to_string(), "%s Element\0%s Elemente".to_string());
        let src = TranslationFile::from_parts("x.mo", TranslationFileType::Mo, headers, entries);
        let bytes = src.export_mo();
        let back = TranslationFile::from_mo_bytes("x.mo", &bytes);
        assert_eq!(back.error(), None);
        assert_eq!(back.translate("Hello"), Some("Hallo"));
        assert_eq!(back.translate("verb\u{4}Post"), Some("Veröffentlichen"));
        assert_eq!(back.translate("%s item"), Some("%s Element\0%s Elemente"));
        assert_eq!(back.headers().get("language").map(String::as_str), Some("de_DE"));
        assert_eq!(back.get_plural_form(1), 0);
        assert_eq!(back.get_plural_form(2), 1);
    }

    #[test]
    fn invalid_mo() {
        assert_eq!(TranslationFile::from_mo_bytes("x", b"short").error(), Some("Invalid data"));
        assert_eq!(TranslationFile::from_mo_bytes("x", &[1u8; 40]).error(), Some("Magic marker does not exist"));
    }

    #[test]
    fn php_file() {
        let src = "<?php\nreturn ['project-id-version'=>'X','Plural-Forms'=>'nplurals=3; plural=(n==1 ? 0 : (n>=2 && n<=4 ? 1 : 2));','messages'=>['One'=>'Jedna','%d file'=>'%d soubor'.\"\\0\".'%d soubory'.\"\\0\".'%d souborů',\"ctx\\4Word\"=>'Slovo']];\n";
        let f = TranslationFile::from_php_source("x.l10n.php", src);
        assert_eq!(f.error(), None);
        assert_eq!(f.translate("One"), Some("Jedna"));
        assert_eq!(f.translate("ctx\u{4}Word"), Some("Slovo"));
        assert_eq!(f.headers().get("plural-forms").map(String::as_str), Some("nplurals=3; plural=(n==1 ? 0 : (n>=2 && n<=4 ? 1 : 2));"));
        assert_eq!([1, 3, 5].map(|n| f.get_plural_form(n)), [0, 1, 2]);
        let exported = f.export_php();
        let again = TranslationFile::from_php_source("y.l10n.php", &exported);
        assert_eq!(again.entries(), f.entries());
        assert_eq!(again.headers(), f.headers());
        assert!(exported.contains("'%d soubor' . \"\\0\" . '%d soubory'"));
        assert_eq!(TranslationFile::from_php_source("z", "<?php return [];").error(), Some("Invalid data"));
        assert_eq!(TranslationFile::from_php_source("z", "<?php return 5;").error(), Some("Invalid data"));
    }
}
