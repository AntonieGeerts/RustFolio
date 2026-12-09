//! Byte-oriented PCRE helpers emulating PHP's `preg_*` functions.
//!
//! WordPress' formatting regexes run without the `/u` modifier, i.e. on bytes. We use
//! `regex::bytes` with Unicode disabled so `\s`, `\w`, `\d`, `.` and case-insensitivity
//! behave exactly like PCRE in non-UTF mode. Regexes that need PCRE-only features
//! (look-around, back-references, possessive quantifiers, conditionals) are hand-written
//! scanners in the modules that use them.

use regex::bytes::{Captures, Regex, RegexBuilder};

/// Compile a PCRE-compatible pattern in byte mode (no Unicode).
pub fn re(pattern: &str) -> Regex {
    RegexBuilder::new(pattern)
        .unicode(false)
        .size_limit(1 << 26)
        .dfa_size_limit(1 << 26)
        .build()
        .unwrap_or_else(|e| panic!("invalid regex {pattern:?}: {e}"))
}

/// Declare a lazily compiled byte regex.
#[macro_export]
#[doc(hidden)]
macro_rules! lazy_re {
    ($name:ident, $pat:expr) => {
        static $name: once_cell::sync::Lazy<regex::bytes::Regex> =
            once_cell::sync::Lazy::new(|| $crate::preg::re($pat));
    };
}

/// Bytes → String (lossy only if the operation produced invalid UTF-8, like PHP could).
pub fn to_string(b: Vec<u8>) -> String {
    match String::from_utf8(b) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

/// Expand a PHP replacement template (`$1`, `${1}`, `\1`, `$0`) for one match.
pub fn expand(caps: &Captures, template: &str, out: &mut Vec<u8>) {
    let t = template.as_bytes();
    let mut i = 0;
    let mut walk_last = 0u8;
    while i < t.len() {
        let c = t[i];
        if (c == b'$' || c == b'\\') && walk_last == b'\\' {
            // PHP: an escaped `\` or `$` replaces the preceding backslash.
            out.pop();
            out.push(c);
            walk_last = 0;
            i += 1;
            continue;
        }
        if (c == b'$' || c == b'\\') && i + 1 < t.len() {
            // ${n}
            if c == b'$' && t[i + 1] == b'{' {
                let mut j = i + 2;
                let mut n = 0usize;
                let mut digits = 0;
                while j < t.len() && t[j].is_ascii_digit() && digits < 2 {
                    n = n * 10 + (t[j] - b'0') as usize;
                    j += 1;
                    digits += 1;
                }
                if digits > 0 && j < t.len() && t[j] == b'}' {
                    if let Some(m) = caps.get(n) {
                        out.extend_from_slice(m.as_bytes());
                    }
                    i = j + 1;
                    walk_last = b'}';
                    continue;
                }
            } else if t[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                let mut n = 0usize;
                let mut digits = 0;
                while j < t.len() && t[j].is_ascii_digit() && digits < 2 {
                    n = n * 10 + (t[j] - b'0') as usize;
                    j += 1;
                    digits += 1;
                }
                if let Some(m) = caps.get(n) {
                    out.extend_from_slice(m.as_bytes());
                }
                i = j;
                walk_last = t[j - 1];
                continue;
            }
        }
        out.push(c);
        walk_last = c;
        i += 1;
    }
}

/// `preg_replace( $re, $template, $subject )`.
pub fn replace(re: &Regex, subject: &str, template: &str) -> String {
    replace_bytes(re, subject.as_bytes(), template)
        .map(to_string)
        .unwrap_or_else(|| subject.to_string())
}

/// `preg_replace()` on bytes; `None` when nothing matched.
pub fn replace_bytes(re: &Regex, subject: &[u8], template: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(subject.len());
    let mut last = 0;
    let mut any = false;
    for caps in re.captures_iter(subject) {
        let m = caps.get(0).expect("group 0");
        any = true;
        out.extend_from_slice(&subject[last..m.start()]);
        expand(&caps, template, &mut out);
        last = m.end();
    }
    if !any {
        return None;
    }
    out.extend_from_slice(&subject[last..]);
    Some(out)
}

/// `preg_replace()` returning the number of replacements too.
pub fn replace_count(re: &Regex, subject: &str, template: &str) -> (String, usize) {
    let mut n = 0;
    let s = replace_callback(re, subject, |caps| {
        n += 1;
        let mut out = Vec::new();
        expand(caps, template, &mut out);
        out
    });
    (s, n)
}

/// `preg_replace_callback()`; the callback returns the replacement bytes.
pub fn replace_callback<F>(re: &Regex, subject: &str, mut f: F) -> String
where
    F: FnMut(&Captures) -> Vec<u8>,
{
    let sb = subject.as_bytes();
    let mut out = Vec::with_capacity(sb.len());
    let mut last = 0;
    let mut any = false;
    for caps in re.captures_iter(sb) {
        let m = caps.get(0).expect("group 0");
        any = true;
        out.extend_from_slice(&sb[last..m.start()]);
        out.extend_from_slice(&f(&caps));
        last = m.end();
    }
    if !any {
        return subject.to_string();
    }
    out.extend_from_slice(&sb[last..]);
    to_string(out)
}

/// `preg_match()`.
pub fn is_match(re: &Regex, subject: &str) -> bool {
    re.is_match(subject.as_bytes())
}

/// Capture group `n` of the first match as a String.
pub fn first_group(re: &Regex, subject: &str, n: usize) -> Option<String> {
    re.captures(subject.as_bytes())
        .and_then(|c| c.get(n).map(|m| to_string(m.as_bytes().to_vec())))
}

/// Group `n` of a capture as `&str` (lossy for invalid UTF-8 boundaries).
pub fn group(caps: &Captures, n: usize) -> String {
    caps.get(n)
        .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned())
        .unwrap_or_default()
}

/// Whether group `n` participated with a non-empty value (`! empty( $m[n] )` minus the "0" rule).
pub fn group_nonempty(caps: &Captures, n: usize) -> bool {
    caps.get(n).is_some_and(|m| !m.as_bytes().is_empty())
}

/// `preg_split()`. `delim_capture` = `PREG_SPLIT_DELIM_CAPTURE`, `no_empty` = `PREG_SPLIT_NO_EMPTY`.
/// `limit` follows PHP (`-1`/`0` = no limit).
pub fn split(
    re: &Regex,
    subject: &str,
    limit: i64,
    delim_capture: bool,
    no_empty: bool,
) -> Vec<String> {
    let sb = subject.as_bytes();
    let mut out: Vec<String> = Vec::new();
    let mut limit_val: i64 = if limit <= 0 { -1 } else { limit };
    let mut last = 0usize;
    let push = |out: &mut Vec<String>, b: &[u8]| {
        if !(no_empty && b.is_empty()) {
            out.push(String::from_utf8_lossy(b).into_owned());
        }
    };
    for caps in re.captures_iter(sb) {
        if limit_val != -1 && limit_val <= 1 {
            break;
        }
        let m = caps.get(0).expect("group 0");
        if !no_empty || m.start() != last {
            out.push(String::from_utf8_lossy(&sb[last..m.start()]).into_owned());
            if limit_val != -1 {
                limit_val -= 1;
            }
        }
        if delim_capture {
            // PHP adds groups 1..(highest participating group)
            let mut highest = 0;
            for i in 1..caps.len() {
                if caps.get(i).is_some() {
                    highest = i;
                }
            }
            for i in 1..=highest {
                let g = caps.get(i).map(|m| m.as_bytes()).unwrap_or(b"");
                push(&mut out, g);
            }
        }
        last = m.end();
    }
    let rest = &sb[last..];
    push(&mut out, rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates() {
        let r = re(r"(a)(b)?");
        assert_eq!(replace(&r, "xaby a", "[$1|${2}|\\1]"), "x[a|b|a]y [a||a]");
    }
    #[test]
    fn splitting() {
        let r = re(r"(<[^>]*>)");
        assert_eq!(split(&r, "a<b>c", -1, true, false), vec!["a", "<b>", "c"]);
        assert_eq!(split(&r, "<b>c", -1, true, true), vec!["<b>", "c"]);
        let r = re(r"[\n\r\t ]+");
        assert_eq!(split(&r, "a b c d", 3, false, true), vec!["a", "b", "c d"]);
    }
}
