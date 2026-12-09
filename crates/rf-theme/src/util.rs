//! Small PHP/WordPress helpers used throughout the crate (filesystem functions with PHP
//! semantics, `wp_parse_list()`, `wp_normalize_path()`, `strnatcasecmp()` ...).

use std::cmp::Ordering;
use std::path::Path;

/// PHP `file_exists()`.
pub fn file_exists(path: &str) -> bool {
    !path.is_empty() && Path::new(path).exists()
}

/// PHP `is_dir()`.
pub fn is_dir(path: &str) -> bool {
    !path.is_empty() && Path::new(path).is_dir()
}

/// PHP `is_file()`.
pub fn is_file(path: &str) -> bool {
    !path.is_empty() && Path::new(path).is_file()
}

/// PHP `is_readable()`.
pub fn is_readable(path: &str) -> bool {
    !path.is_empty() && std::fs::metadata(path).is_ok() && (Path::new(path).is_dir() || std::fs::File::open(path).is_ok())
}

/// PHP `realpath()`.
pub fn realpath(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    std::fs::canonicalize(path).ok().map(|p| p.to_string_lossy().into_owned())
}

/// PHP `dirname()` (single level, `/`-separated paths).
pub fn dirname(path: &str) -> String {
    let t = path.trim_end_matches('/');
    if t.is_empty() {
        return if path.starts_with('/') { "/".into() } else { ".".into() };
    }
    match t.rfind('/') {
        None => ".".into(),
        Some(i) => {
            let d = t[..i].trim_end_matches('/');
            if d.is_empty() { "/".into() } else { d.to_string() }
        }
    }
}

/// PHP `basename()`.
pub fn basename(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(i) => trimmed[i + 1..].to_string(),
        None => trimmed.to_string(),
    }
}

/// `wp_is_stream( $path )` for the stream wrappers PHP registers by default.
fn stream_wrapper_len(path: &str) -> Option<usize> {
    let i = path.find("://")?;
    const WRAPPERS: &[&str] = &["https", "ftps", "compress.zlib", "php", "file", "glob", "data", "http", "ftp", "phar"];
    WRAPPERS.contains(&&path[..i]).then_some(i + 3)
}

/// `wp_normalize_path( $path )`.
pub fn wp_normalize_path(path: &str) -> String {
    let (wrapper, path) = match stream_wrapper_len(path) {
        Some(n) => path.split_at(n),
        None => ("", path),
    };
    let path = path.replace('\\', "/");
    // preg_replace( '|(?<=.)/+|', '/', $path ): collapse slash runs after the first character.
    let mut out = String::with_capacity(path.len());
    let mut chars = path.chars();
    if let Some(first) = chars.next() {
        out.push(first);
    }
    let mut prev_slash = false;
    for c in chars {
        if c == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(c);
            prev_slash = false;
        }
    }
    // Windows paths should uppercase the drive letter.
    if out.as_bytes().get(1) == Some(&b':') {
        out = rf_core::util::ucfirst(&out);
    }
    format!("{wrapper}{out}")
}

/// `wp_parse_list( $input_list )` for a string: `preg_split( '/[\s,]+/', ..., PREG_SPLIT_NO_EMPTY )`.
pub fn wp_parse_list(s: &str) -> Vec<String> {
    s.split([',', ' ', '\t', '\n', '\r', '\x0B', '\x0C'])
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

/// PHP `scandir( $path )` (alphabetically sorted, including `.` and `..`). `None` when the
/// directory cannot be read.
pub fn scandir(path: &str) -> Option<Vec<String>> {
    let rd = std::fs::read_dir(path).ok()?;
    let mut v: Vec<String> = vec![".".into(), "..".into()];
    for e in rd.flatten() {
        v.push(e.file_name().to_string_lossy().into_owned());
    }
    v.sort();
    Some(v)
}

/// Directory entries in raw `readdir()` order (what PHP's `DirectoryIterator` yields),
/// without `.` and `..`.
pub fn readdir(path: &str) -> Vec<String> {
    match std::fs::read_dir(path) {
        Ok(rd) => rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(_) => Vec::new(),
    }
}

/// PHP `strip_tags()`.
pub fn strip_tags(s: &str) -> String {
    rf_formatting::phpfn::strip_tags(s)
}

/// PHP `trim()` default character set.
pub fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// PHP `strnatcasecmp()`.
pub fn strnatcasecmp(a: &str, b: &str) -> Ordering {
    strnatcmp_ex(a.as_bytes(), b.as_bytes(), true)
}

/// PHP `strnatcmp()`.
pub fn strnatcmp(a: &str, b: &str) -> Ordering {
    strnatcmp_ex(a.as_bytes(), b.as_bytes(), false)
}

/// Port of PHP's `strnatcmp_ex()` (ext/standard/strnatcmp.c).
fn strnatcmp_ex(a: &[u8], b: &[u8], fold_case: bool) -> Ordering {
    let (alen, blen) = (a.len(), b.len());
    if alen == 0 || blen == 0 {
        return if alen == blen { Ordering::Equal } else if alen > blen { Ordering::Greater } else { Ordering::Less };
    }
    let (mut ai, mut bi) = (0usize, 0usize);
    loop {
        let mut ca = a.get(ai).copied().unwrap_or(0);
        let mut cb = b.get(bi).copied().unwrap_or(0);
        // Skip over leading spaces.
        while ca.is_ascii_whitespace() {
            ai += 1;
            ca = a.get(ai).copied().unwrap_or(0);
        }
        while cb.is_ascii_whitespace() {
            bi += 1;
            cb = b.get(bi).copied().unwrap_or(0);
        }
        // Process run of digits.
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let fractional = ca == b'0' || cb == b'0';
            let result = if fractional { compare_left(&a[ai..], &b[bi..]) } else { compare_right(&a[ai..], &b[bi..]) };
            match result {
                (Ordering::Equal, adv_a, adv_b) => {
                    ai += adv_a;
                    bi += adv_b;
                    if ai >= alen && bi >= blen {
                        return Ordering::Equal;
                    } else if ai >= alen {
                        return Ordering::Less;
                    } else if bi >= blen {
                        return Ordering::Greater;
                    }
                    continue;
                }
                (o, _, _) => return o,
            }
        }
        if fold_case {
            ca = ca.to_ascii_uppercase();
            cb = cb.to_ascii_uppercase();
        }
        if ca < cb {
            return Ordering::Less;
        } else if ca > cb {
            return Ordering::Greater;
        }
        ai += 1;
        bi += 1;
        if ai >= alen && bi >= blen {
            return Ordering::Equal;
        } else if ai >= alen {
            return Ordering::Less;
        } else if bi >= blen {
            return Ordering::Greater;
        }
    }
}

fn compare_right(a: &[u8], b: &[u8]) -> (Ordering, usize, usize) {
    let mut bias = Ordering::Equal;
    let mut i = 0;
    loop {
        let ca = a.get(i).copied().filter(u8::is_ascii_digit);
        let cb = b.get(i).copied().filter(u8::is_ascii_digit);
        match (ca, cb) {
            (None, None) => return (bias, i, i),
            (None, Some(_)) => return (Ordering::Less, i, i),
            (Some(_), None) => return (Ordering::Greater, i, i),
            (Some(x), Some(y)) => {
                if bias == Ordering::Equal {
                    bias = x.cmp(&y);
                }
            }
        }
        i += 1;
    }
}

fn compare_left(a: &[u8], b: &[u8]) -> (Ordering, usize, usize) {
    let mut i = 0;
    loop {
        let ca = a.get(i).copied().filter(u8::is_ascii_digit);
        let cb = b.get(i).copied().filter(u8::is_ascii_digit);
        match (ca, cb) {
            (None, None) => return (Ordering::Equal, i, i),
            (None, Some(_)) => return (Ordering::Less, i, i),
            (Some(_), None) => return (Ordering::Greater, i, i),
            (Some(x), Some(y)) => {
                if x != y {
                    return (x.cmp(&y), i, i);
                }
            }
        }
        i += 1;
    }
}

/// `_doing_it_wrong( $function, $message, $version )`: fires `doing_it_wrong_run` and logs.
pub fn doing_it_wrong(ctx: &rf_core::Ctx, function: &str, message: &str, version: &str) {
    rf_l10n::doing_it_wrong(ctx, function, message, version);
}

/// `_deprecated_function( $function_name, $version, $replacement )`: fires
/// `deprecated_function_run` and logs when `WP_DEBUG` is on.
pub fn _deprecated_function(ctx: &rf_core::Ctx, function_name: &str, version: &str, replacement: &str) {
    let args = [rf_core::json!(function_name), rf_core::json!(replacement), rf_core::json!(version)];
    rf_core::hooks::do_action(ctx, "deprecated_function_run", &args);
    if ctx.cfg().debug() && rf_core::hooks::apply_filters_bool(ctx, "deprecated_function_trigger_error", true, &[]) {
        if replacement.is_empty() {
            tracing::warn!("Function {function_name} is deprecated since version {version} with no alternative available.");
        } else {
            tracing::warn!("Function {function_name} is deprecated since version {version}! Use {replacement} instead.");
        }
    }
}

/// `wp_trigger_error( $function, $message )`: logged as a warning (`E_USER_NOTICE`).
pub fn wp_trigger_error(ctx: &rf_core::Ctx, function: &str, message: &str) {
    let args = [rf_core::json!(function), rf_core::json!(message), rf_core::json!(1024)];
    rf_core::hooks::do_action(ctx, "wp_trigger_error_always_run", &args);
    if !rf_core::hooks::apply_filters_bool(ctx, "wp_trigger_error_trigger_error", true, &args) || !ctx.cfg().debug() {
        return;
    }
    rf_core::hooks::do_action(ctx, "wp_trigger_error_run", &args);
    tracing::warn!("{function}(): {message}");
}

/// The PHP version RustFolio reports for `is_php_version_compatible()`.
pub const PHP_VERSION: &str = "8.3.31";

/// `is_wp_version_compatible( $required )`.
pub fn is_wp_version_compatible(required: &str) -> bool {
    if required.is_empty() {
        return true;
    }
    // WordPress strips the development suffix of its own version.
    let wp = rf_core::WP_VERSION.split('-').next().unwrap_or(rf_core::WP_VERSION);
    rf_schema::util::version_compare(wp, required) >= 0
}

/// `is_php_version_compatible( $required )`.
pub fn is_php_version_compatible(required: &str) -> bool {
    required.is_empty() || rf_schema::util::version_compare(PHP_VERSION, required) >= 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(dirname("/a/b/c"), "/a/b");
        assert_eq!(dirname("theme"), ".");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(basename("/a/b/c/"), "c");
        assert_eq!(wp_normalize_path("C:\\a\\\\b//c"), "C:/a/b/c");
        assert_eq!(wp_normalize_path("//srv//x"), "//srv/x");
        assert_eq!(wp_normalize_path("///srv"), "//srv");
        assert_eq!(wp_parse_list("a, b,,c d"), vec!["a", "b", "c", "d"]);
        assert_eq!(strnatcasecmp("Twenty Twenty-Five", "Twenty Twenty-Four"), Ordering::Less);
        assert_eq!(strnatcasecmp("item2", "item10"), Ordering::Less);
        assert_eq!(strnatcasecmp("abc", "ABC"), Ordering::Equal);
        assert!(is_wp_version_compatible("6.7"));
        assert!(!is_wp_version_compatible("99.0"));
        assert!(is_php_version_compatible("7.2"));
    }
}
