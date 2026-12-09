//! The `$spaces` alternation of `wp_spaces_regexp()` as used inside the PCRE patterns of
//! `wptexturize()`, `wptexturize_primes()`, `shortcode_unautop()` and `smilies_init()`.
//!
//! The default value (`[\r\n\t ]|\xC2\xA0|&nbsp;`) is matched by hand; a value changed with
//! the `wp_spaces_regexp` filter is compiled as a byte regex (PCRE non-UTF semantics) and
//! used for the same "match at" / "lookbehind ending at" checks.

use crate::texturize::{DEFAULT_SPACES_REGEXP, wp_spaces_regexp};
use regex::bytes::{Regex, RegexBuilder};
use rf_core::Ctx;

/// Longest lookbehind (in bytes) tried for a custom `$spaces` pattern. PCRE requires each
/// lookbehind alternative to have a fixed length, so real patterns stay far below this.
const MAX_LOOKBEHIND: usize = 64;

#[derive(Debug, Clone)]
struct Custom {
    /// `^(?:$spaces)` — leftmost-first match at a position.
    anchored: Regex,
    /// `^(?:$spaces)$` — whether a slice is exactly one match (lookbehind checks).
    exact: Regex,
}

/// A compiled `$spaces` alternation.
#[derive(Debug, Clone, Default)]
pub struct Spaces(Option<Custom>);

impl Spaces {
    /// The default `wp_spaces_regexp()` value.
    pub const DEFAULT: Spaces = Spaces(None);

    /// The (filtered) `wp_spaces_regexp()` of this request.
    pub fn new(ctx: &Ctx) -> Spaces {
        Spaces::from_pattern(&wp_spaces_regexp(ctx))
    }

    /// Compile a `$spaces` alternation. A pattern the regex engine cannot compile falls
    /// back to the default (PHP's `preg_*` calls would fail and return `null`).
    pub fn from_pattern(pattern: &str) -> Spaces {
        if pattern == DEFAULT_SPACES_REGEXP {
            return Spaces::DEFAULT;
        }
        let build = |p: String| RegexBuilder::new(&p).unicode(false).build();
        match (
            build(format!("^(?:{pattern})")),
            build(format!("^(?:{pattern})$")),
        ) {
            (Ok(anchored), Ok(exact)) => Spaces(Some(Custom { anchored, exact })),
            (Err(e), _) | (_, Err(e)) => {
                tracing::warn!("wp_spaces_regexp: unsupported pattern {pattern:?}: {e}");
                Spaces::DEFAULT
            }
        }
    }

    /// Length of the `$spaces` match starting at byte `i`, if any.
    pub fn at(&self, b: &[u8], i: usize) -> Option<usize> {
        match &self.0 {
            None => match b.get(i) {
                Some(b'\r' | b'\n' | b'\t' | b' ') => Some(1),
                Some(0xC2) if b.get(i + 1) == Some(&0xA0) => Some(2),
                Some(b'&') if b[i..].starts_with(b"&nbsp;") => Some(6),
                _ => None,
            },
            Some(c) => c
                .anchored
                .find(b.get(i..).unwrap_or_default())
                .map(|m| m.end()),
        }
    }

    /// Whether `(?<=$spaces)` holds at byte `i`.
    pub fn before(&self, b: &[u8], i: usize) -> bool {
        match &self.0 {
            None => {
                (i >= 1 && matches!(b[i - 1], b'\r' | b'\n' | b'\t' | b' '))
                    || (i >= 2 && &b[i - 2..i] == b"\xC2\xA0")
                    || (i >= 6 && &b[i - 6..i] == b"&nbsp;")
            }
            Some(c) => (0..=i.min(MAX_LOOKBEHIND)).any(|k| c.exact.is_match(&b[i - k..i])),
        }
    }

    /// `(?:$spaces)*+` starting at `i`: the offset after the run.
    pub fn skip(&self, b: &[u8], mut i: usize) -> usize {
        while let Some(n) = self.at(b, i) {
            if n == 0 {
                break;
            }
            i += n;
        }
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_custom() {
        let d = Spaces::DEFAULT;
        assert_eq!(d.at(b"&nbsp;x", 0), Some(6));
        assert!(d.before(b"a\xC2\xA0'", 3));
        let c = Spaces::from_pattern(r"[\r\n\t ]|\xC2\xA0|&nbsp;|&#160;|_");
        assert_eq!(c.at(b"x&#160;", 1), Some(6));
        assert!(c.before(b"a_'", 2));
        assert!(!c.before(b"ab'", 2));
        assert_eq!(c.skip(b"__ &#160;x", 0), 9);
    }
}
