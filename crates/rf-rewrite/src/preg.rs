//! PCRE emulation for rewrite rules: `preg_match( "#^$match#", $subject, $matches )`.
//!
//! Rewrite regexes are matched without the `u` modifier in PHP, i.e. byte-wise with ASCII
//! classes. We compile them with `regex::bytes` in `(?-u)` mode, which reproduces those
//! semantics (and PCRE's leftmost-first capture semantics, including lazy quantifiers).
//! Patterns using features the `regex` crate lacks (lookaround, backreferences, atomic
//! groups ...) fall back to `fancy_regex`. Compiled patterns are cached process-wide.

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

enum Compiled {
    Bytes(regex::bytes::Regex),
    Fancy(fancy_regex::Regex),
    Invalid,
}

static CACHE: Lazy<Mutex<HashMap<String, Arc<Compiled>>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// Rewrite every unescaped `$` outside a character class into `with` (PCRE's `$` without
/// the `D` / `m` modifiers also matches before a final newline; the `regex` crate's only at
/// the very end).
fn pcre_dollar(pattern: &str, with: &str) -> String {
    let b = pattern.as_bytes();
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut i = 0;
    let mut in_class = false;
    while i < b.len() {
        let c = b[i];
        if c == b'\\' {
            let end = (i + 1 + pattern[i + 1..].chars().next().map_or(0, char::len_utf8)).min(b.len());
            out.push_str(&pattern[i..end]);
            i = end;
            continue;
        }
        if in_class {
            if c == b']' {
                in_class = false;
            }
        } else if c == b'[' {
            in_class = true;
            out.push('[');
            i += 1;
            // A `]` right after `[` or `[^` is literal.
            if i < b.len() && b[i] == b'^' {
                out.push('^');
                i += 1;
            }
            if i < b.len() && b[i] == b']' {
                out.push(']');
                i += 1;
            }
            continue;
        } else if c == b'$' {
            out.push_str(with);
            i += 1;
            continue;
        }
        let ch = pattern[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn compile(pattern: &str) -> Arc<Compiled> {
    compile_mode(pattern, true)
}

/// Compile `pattern`; with `pcre_eol` an unescaped `$` gets PCRE's meaning (end of subject
/// or before a final `\n`; emulated as `\n?\z`, which also consumes that newline — fine for
/// matching, where only the capture groups are used).
fn compile_mode(pattern: &str, pcre_eol: bool) -> Arc<Compiled> {
    let key = if pcre_eol { format!("M{pattern}") } else { format!("R{pattern}") };
    if let Some(c) = CACHE.lock().get(&key) {
        return c.clone();
    }
    let (bytes_pat, fancy_pat) = if pcre_eol && pattern.contains('$') {
        (pcre_dollar(pattern, "(?:\\n?\\z)"), pcre_dollar(pattern, "(?=\\n?\\z)"))
    } else {
        (pattern.to_string(), pattern.to_string())
    };
    let c = match regex::bytes::RegexBuilder::new(&format!("(?-u){bytes_pat}")).size_limit(1 << 24).build() {
        Ok(r) => Compiled::Bytes(r),
        Err(_) => match fancy_regex::Regex::new(&fancy_pat) {
            Ok(r) => Compiled::Fancy(r),
            Err(_) => Compiled::Invalid,
        },
    };
    let c = Arc::new(c);
    let mut cache = CACHE.lock();
    if cache.len() > 20_000 {
        cache.clear();
    }
    cache.insert(key, c.clone());
    c
}

/// `preg_match( "#$pattern#", $subject, $matches )`: `Some(matches)` (index 0 = whole
/// match; groups that did not participate are empty strings) or `None`.
pub fn preg_match(pattern: &str, subject: &str) -> Option<Vec<String>> {
    match &*compile(pattern) {
        Compiled::Bytes(r) => {
            let caps = r.captures(subject.as_bytes())?;
            Some(
                (0..caps.len())
                    .map(|i| caps.get(i).map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned()).unwrap_or_default())
                    .collect(),
            )
        }
        Compiled::Fancy(r) => {
            let caps = r.captures(subject).ok()??;
            Some((0..caps.len()).map(|i| caps.get(i).map(|m| m.as_str().to_string()).unwrap_or_default()).collect())
        }
        Compiled::Invalid => None,
    }
}

/// Whether `pattern` matches `subject`.
pub fn preg_test(pattern: &str, subject: &str) -> bool {
    match &*compile(pattern) {
        Compiled::Bytes(r) => r.is_match(subject.as_bytes()),
        Compiled::Fancy(r) => r.is_match(subject).unwrap_or(false),
        Compiled::Invalid => false,
    }
}

/// `preg_replace( "#$pattern#", $replacement, $subject )` with `$1`-style references.
///
/// `$` keeps the `regex` crate meaning (end of subject) here: emulating PCRE's "before a
/// final newline" by consuming the newline would delete it from the result.
pub fn preg_replace(pattern: &str, replacement: &str, subject: &str) -> String {
    match &*compile_mode(pattern, false) {
        Compiled::Bytes(r) => {
            let out = r.replace_all(subject.as_bytes(), php_replacement(replacement).as_bytes());
            String::from_utf8_lossy(&out).into_owned()
        }
        Compiled::Fancy(r) => r.replace_all(subject, php_replacement(replacement).as_str()).into_owned(),
        Compiled::Invalid => subject.to_string(),
    }
}

/// Convert a PHP replacement (`$1`, `\1`, `${1}`) into `regex` syntax (`${1}`), escaping
/// literal `$`.
fn php_replacement(rep: &str) -> String {
    let b = rep.as_bytes();
    let mut out = String::with_capacity(rep.len() + 8);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if (c == b'$' || c == b'\\') && i + 1 < b.len() {
            if b[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                while j < b.len() && j < i + 3 && b[j].is_ascii_digit() {
                    j += 1;
                }
                out.push_str(&format!("${{{}}}", &rep[i + 1..j]));
                i = j;
                continue;
            }
            if c == b'$' && b[i + 1] == b'{'
                && let Some(end) = rep[i + 2..].find('}') {
                    let n = &rep[i + 2..i + 2 + end];
                    if !n.is_empty() && n.bytes().all(|d| d.is_ascii_digit()) {
                        out.push_str(&format!("${{{n}}}"));
                        i += 3 + end;
                        continue;
                    }
                }
        }
        if c == b'$' {
            out.push_str("$$");
            i += 1;
            continue;
        }
        let ch = rep[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// PHP `preg_quote( $str, $delimiter )`.
pub fn preg_quote(s: &str, delimiter: Option<char>) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if ".\\+*?[^]$(){}=!<>|:-#/".contains(c) && (c != '/' || delimiter == Some('/')) || Some(c) == delimiter {
            out.push('\\');
            out.push(c);
        } else if c == '\0' {
            out.push_str("\\000");
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_like_pcre() {
        let m = preg_match("^(.?.+?)(?:/([0-9]+))?/?$", "parent/child/2").unwrap();
        assert_eq!(m, vec!["parent/child/2", "parent/child", "2"]);
        let m = preg_match("^([^/]+)(?:/([0-9]+))?/?$", "hello-world/").unwrap();
        assert_eq!(m, vec!["hello-world/", "hello-world", ""]);
        assert!(preg_match("^robots\\.txt$", "robotsXtxt").is_none());
        let m = preg_match("^wp-sitemap-([a-z]+?)-([a-z\\d_-]+?)-(\\d+?)\\.xml$", "wp-sitemap-posts-post-1.xml").unwrap();
        assert_eq!(m[1..], ["posts", "post", "1"]);
    }

    #[test]
    fn dollar_before_final_newline() {
        let m = preg_match("^([^/]+)(?:/([0-9]+))?/?$", "hello-world/\n").unwrap();
        assert_eq!(m[1..], ["hello-world", ""]);
        assert!(preg_match("^([0-9]{4})/?$", "2024/\n").is_some());
        assert!(preg_match("^([0-9]{4})/?$", "2024/\n\n").is_none());
        assert!(preg_test("^a[$]b$", "a$b"));
        assert!(preg_test("^a\\$$", "a$"));
        assert_eq!(pcre_dollar("x[]$]\\$(a|$)", "E"), "x[]$]\\$(a|E)");
    }

    #[test]
    fn replace_and_quote() {
        assert_eq!(preg_replace("^/+", "", "//a/b"), "a/b");
        assert_eq!(preg_replace("(a)(b)", "$2$1", "abab"), "baba");
        assert_eq!(preg_quote("/blog.x", Some('|')), "/blog\\.x");
        assert_eq!(preg_quote("a|b", Some('|')), "a\\|b");
    }
}
