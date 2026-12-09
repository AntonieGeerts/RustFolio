//! A port of `wptexturize()` and its helpers from `wp-includes/formatting.php`, plus
//! `convert_chars()`, `convert_invalid_entities()`, `capital_P_dangit()` and
//! `wp_spaces_regexp()`.
//!
//! WordPress builds its texturize patterns with PCRE lookbehinds, conditionals and
//! possessive quantifiers. They are emulated here with hand-written byte scanners
//! that reproduce PCRE's (non-UTF mode) match semantics; the `$spaces` alternation
//! (`wp_spaces_regexp()`) is matched through [`crate::spaces::Spaces`].

use crate::phpfn;
use crate::shortcodes::shortcode_tag_names;
use crate::spaces::Spaces;
use crate::util::{_x, string_list_value, value_to_string_list};
use rf_core::hooks::{apply_filters, apply_filters_str, current_filter};
use rf_core::{Ctx, Value, json};

/// Default value of `wp_spaces_regexp()`.
pub const DEFAULT_SPACES_REGEXP: &str = r"[\r\n\t ]|\xC2\xA0|&nbsp;";

/// `wp_spaces_regexp()`: the (filtered) regex alternation matching spaces.
///
/// A filtered value is honoured by `wptexturize()`, `wptexturize_primes()`,
/// `shortcode_unautop()` and `smilies_init()` (see [`crate::spaces::Spaces`]).
pub fn wp_spaces_regexp(ctx: &Ctx) -> String {
    apply_filters_str(ctx, "wp_spaces_regexp", DEFAULT_SPACES_REGEXP, &[])
}

/// Optional `$wp_cockneyreplace` global: an ordered list of (search, replacement)
/// pairs installed at boot (`b.ext.insert(WpCockneyReplace(...))`).
#[derive(Clone, Debug, Default)]
pub struct WpCockneyReplace(pub Vec<(String, String)>);

// --- byte-level helpers emulating the `$spaces` alternation ---------------------------

/// PCRE `\Z` at `i` (end, or before a final newline).
fn at_big_z(b: &[u8], i: usize) -> bool {
    i == b.len() || (i + 1 == b.len() && b[i] == b'\n')
}

/// `(?=\Z|[.,:;!?)}\-\]]|&gt;|$spaces)` at `i`.
fn closing_lookahead(sp: &Spaces, b: &[u8], i: usize) -> bool {
    at_big_z(b, i)
        || matches!(
            b.get(i),
            Some(b'.' | b',' | b':' | b';' | b'!' | b'?' | b')' | b'}' | b'-' | b']')
        )
        || b[i..].starts_with(b"&gt;")
        || sp.at(b, i).is_some()
}

/// Generic global replace driven by a matcher returning `(match_len, replacement)`.
fn scan_replace(
    b: &[u8],
    mut matcher: impl FnMut(&[u8], usize) -> Option<(usize, Vec<u8>)>,
) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(b.len() + 16);
    let mut count = 0;
    let mut i = 0;
    let mut last = 0;
    while i <= b.len() {
        if let Some((len, rep)) = matcher(b, i) {
            out.extend_from_slice(&b[last..i]);
            out.extend_from_slice(&rep);
            count += 1;
            if len == 0 {
                // Empty match: PCRE advances one character after copying it.
                if i < b.len() {
                    out.push(b[i]);
                }
                i += 1;
                last = i.min(b.len());
            } else {
                i += len;
                last = i;
            }
            continue;
        }
        i += 1;
    }
    if last < b.len() {
        out.extend_from_slice(&b[last..]);
    }
    (out, count)
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn digit_run(b: &[u8], mut i: usize, extra: &[u8]) -> usize {
    while i < b.len() && (b[i].is_ascii_digit() || extra.contains(&b[i])) {
        i += 1;
    }
    i
}

/// `preg_replace( '/&(?!#(?:\d+|x[a-f0-9]+);|[a-z1-4]{1,8};)/i', '&#038;', $text )`.
pub fn texturize_ampersands(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let b = text.as_bytes();
    let (out, _) = scan_replace(b, |b, i| {
        if b.get(i) != Some(&b'&') {
            return None;
        }
        if looks_like_entity(b, i + 1) {
            None
        } else {
            Some((1, b"&#038;".to_vec()))
        }
    });
    crate::preg::to_string(out)
}

/// `#(?:\d+|x[a-f0-9]+);|[a-z1-4]{1,8};` (case-insensitive) at `j`.
fn looks_like_entity(b: &[u8], j: usize) -> bool {
    if b.get(j) == Some(&b'#') {
        let k = digit_run(b, j + 1, b"");
        if k > j + 1 && b.get(k) == Some(&b';') {
            return true;
        }
        if matches!(b.get(j + 1), Some(b'x' | b'X')) {
            let mut k = j + 2;
            while k < b.len() && b[k].is_ascii_hexdigit() {
                k += 1;
            }
            if k > j + 2 && b.get(k) == Some(&b';') {
                return true;
            }
        }
        return false;
    }
    let mut k = j;
    while k < b.len() && (b[k].is_ascii_alphabetic() || (b'1'..=b'4').contains(&b[k])) {
        k += 1;
    }
    let n = k - j;
    (1..=8).contains(&n) && b.get(k) == Some(&b';')
}

// --- the texturize configuration -----------------------------------------------------

const OPEN_Q_FLAG: &str = "<!--oq-->";
const OPEN_SQ_FLAG: &str = "<!--osq-->";
const APOS_FLAG: &str = "<!--apos-->";

struct Texturizer {
    opening_quote: String,
    closing_quote: String,
    apos: String,
    prime: String,
    double_prime: String,
    opening_single_quote: String,
    closing_single_quote: String,
    en_dash: String,
    em_dash: String,
    static_pairs: Vec<(String, String)>,
    spaces: Spaces,
}

impl Texturizer {
    fn new(ctx: &Ctx) -> Self {
        let opening_quote = _x(ctx, "&#8220;", "opening curly double quote");
        let closing_quote = _x(ctx, "&#8221;", "closing curly double quote");
        let apos = _x(ctx, "&#8217;", "apostrophe");
        let prime = _x(ctx, "&#8242;", "prime");
        let double_prime = _x(ctx, "&#8243;", "double prime");
        let opening_single_quote = _x(ctx, "&#8216;", "opening curly single quote");
        let closing_single_quote = _x(ctx, "&#8217;", "closing curly single quote");
        let en_dash = _x(ctx, "&#8211;", "en dash");
        let em_dash = _x(ctx, "&#8212;", "em dash");

        let (cockney, cockneyreplace): (Vec<String>, Vec<String>) = match ctx.reg::<WpCockneyReplace>() {
            Some(c) => c.0.iter().cloned().unzip(),
            None => (
                _x(
                    ctx,
                    "'tain't,'twere,'twas,'tis,'twill,'til,'bout,'nuff,'round,'cause,'em",
                    "Comma-separated list of words to texturize in your language",
                )
                .split(',')
                .map(str::to_string)
                .collect(),
                _x(
                    ctx,
                    "&#8217;tain&#8217;t,&#8217;twere,&#8217;twas,&#8217;tis,&#8217;twill,&#8217;til,&#8217;bout,&#8217;nuff,&#8217;round,&#8217;cause,&#8217;em",
                    "Comma-separated list of replacement words in your language",
                )
                .split(',')
                .map(str::to_string)
                .collect(),
            ),
        };
        let mut static_pairs = vec![
            ("...".to_string(), "&#8230;".to_string()),
            ("``".to_string(), opening_quote.clone()),
            ("''".to_string(), closing_quote.clone()),
            (" (tm)".to_string(), " &#8482;".to_string()),
        ];
        // str_replace() with a shorter replacement array uses '' for missing entries.
        for (i, c) in cockney.iter().enumerate() {
            static_pairs.push((
                c.clone(),
                cockneyreplace.get(i).cloned().unwrap_or_default(),
            ));
        }
        Texturizer {
            opening_quote,
            closing_quote,
            apos,
            prime,
            double_prime,
            opening_single_quote,
            closing_single_quote,
            en_dash,
            em_dash,
            static_pairs,
            spaces: Spaces::new(ctx),
        }
    }

    /// `$dynamic_characters['apos']` applied in order.
    fn apos(&self, b: Vec<u8>) -> Vec<u8> {
        let sp = &self.spaces;
        let apos_flag = APOS_FLAG.as_bytes();
        let osq = OPEN_SQ_FLAG.as_bytes();
        let csq = self.closing_single_quote.as_bytes();
        let cq = self.closing_quote.as_bytes();
        let mut b = b;
        // '99' and '99" (abbreviated year at the end of a quotation).
        if self.apos != "'" || self.closing_single_quote != "'" {
            b = scan_replace(&b, |b, i| {
                if b.get(i) == Some(&b'\'')
                    && b.get(i + 1).is_some_and(u8::is_ascii_digit)
                    && b.get(i + 2).is_some_and(u8::is_ascii_digit)
                    && b.get(i + 3) == Some(&b'\'')
                    && closing_lookahead(sp, b, i + 4)
                {
                    Some((4, cat(&[apos_flag, &b[i + 1..i + 3], csq])))
                } else {
                    None
                }
            })
            .0;
        }
        if self.apos != "'" || self.closing_quote != "\"" {
            b = scan_replace(&b, |b, i| {
                if b.get(i) == Some(&b'\'')
                    && b.get(i + 1).is_some_and(u8::is_ascii_digit)
                    && b.get(i + 2).is_some_and(u8::is_ascii_digit)
                    && b.get(i + 3) == Some(&b'"')
                    && closing_lookahead(sp, b, i + 4)
                {
                    Some((4, cat(&[apos_flag, &b[i + 1..i + 3], cq])))
                } else {
                    None
                }
            })
            .0;
        }
        // '99 '99s '99's — but never '9 or '99% or '999 or '99.0.
        if self.apos != "'" {
            b = scan_replace(&b, |b, i| {
                if b.get(i) == Some(&b'\'')
                    && b.get(i + 1).is_some_and(u8::is_ascii_digit)
                    && b.get(i + 2).is_some_and(u8::is_ascii_digit)
                {
                    let j = i + 3;
                    let bad = matches!(b.get(j), Some(c) if *c == b'%' || c.is_ascii_digit())
                        || (matches!(b.get(j), Some(b'.' | b','))
                            && b.get(j + 1).is_some_and(u8::is_ascii_digit));
                    if !bad {
                        return Some((1, apos_flag.to_vec()));
                    }
                }
                None
            })
            .0;
        }
        // Quoted numbers like '0.42'.
        if self.opening_single_quote != "'" && self.closing_single_quote != "'" {
            b = scan_replace(&b, |b, i| {
                if b.get(i) == Some(&b'\'')
                    && (i == 0 || sp.before(b, i))
                    && b.get(i + 1).is_some_and(u8::is_ascii_digit)
                {
                    let k = digit_run(b, i + 2, b".,");
                    if b.get(k) == Some(&b'\'') {
                        return Some((k + 1 - i, cat(&[osq, &b[i + 1..k], csq])));
                    }
                }
                None
            })
            .0;
        }
        // Single quote at start, or preceded by (, {, <, [, ", -, or spaces.
        if self.opening_single_quote != "'" {
            b = scan_replace(&b, |b, i| {
                if b.get(i) == Some(&b'\'')
                    && (i == 0
                        || matches!(b[i - 1], b'(' | b'[' | b'{' | b'"' | b'-')
                        || (i >= 4 && &b[i - 4..i] == b"&lt;")
                        || sp.before(b, i))
                {
                    Some((1, osq.to_vec()))
                } else {
                    None
                }
            })
            .0;
        }
        // Apostrophe in a word.
        if self.apos != "'" {
            b = scan_replace(&b, |b, i| {
                if b.get(i) != Some(&b'\'') || sp.before(b, i) {
                    return None;
                }
                let j = i + 1;
                let blocked = at_big_z(b, j)
                    || matches!(
                        b.get(j),
                        Some(
                            b'.' | b','
                                | b':'
                                | b';'
                                | b'!'
                                | b'?'
                                | b'"'
                                | b'\''
                                | b'('
                                | b')'
                                | b'{'
                                | b'}'
                                | b'['
                                | b']'
                                | b'-'
                        )
                    )
                    || b[j..].starts_with(b"&lt;")
                    || b[j..].starts_with(b"&gt;")
                    || sp.at(b, j).is_some();
                if blocked {
                    None
                } else {
                    Some((1, apos_flag.to_vec()))
                }
            })
            .0;
        }
        b
    }

    /// `$dynamic_characters['quote']` applied in order.
    fn quote(&self, b: Vec<u8>) -> Vec<u8> {
        let sp = &self.spaces;
        let oq = OPEN_Q_FLAG.as_bytes();
        let cq = self.closing_quote.as_bytes();
        let mut b = b;
        if self.opening_quote != "\"" && self.closing_quote != "\"" {
            b = scan_replace(&b, |b, i| {
                if b.get(i) == Some(&b'"')
                    && (i == 0 || sp.before(b, i))
                    && b.get(i + 1).is_some_and(u8::is_ascii_digit)
                {
                    let k = digit_run(b, i + 2, b".,");
                    if b.get(k) == Some(&b'"') {
                        return Some((k + 1 - i, cat(&[oq, &b[i + 1..k], cq])));
                    }
                }
                None
            })
            .0;
        }
        if self.opening_quote != "\"" {
            b = scan_replace(&b, |b, i| {
                if b.get(i) == Some(&b'"')
                    && (i == 0
                        || matches!(b[i - 1], b'(' | b'[' | b'{' | b'-')
                        || (i >= 4 && &b[i - 4..i] == b"&lt;")
                        || sp.before(b, i))
                    && sp.at(b, i + 1).is_none()
                {
                    Some((1, oq.to_vec()))
                } else {
                    None
                }
            })
            .0;
        }
        b
    }

    /// `$dynamic_characters['dash']` applied in order.
    fn dash(&self, b: Vec<u8>) -> Vec<u8> {
        let sp = &self.spaces;
        let em = self.em_dash.as_bytes();
        let en = self.en_dash.as_bytes();
        // PCRE `$` without /m: end of subject or before a final newline.
        let dollar = |b: &[u8], i: usize| at_big_z(b, i);
        let b = scan_replace(&b, |b, i| {
            if b[i..].starts_with(b"---") {
                Some((3, em.to_vec()))
            } else {
                None
            }
        })
        .0;
        let b = scan_replace(&b, |b, i| {
            if b[i..].starts_with(b"--")
                && (i == 0 || sp.before(b, i))
                && (dollar(b, i + 2) || sp.at(b, i + 2).is_some())
            {
                Some((2, em.to_vec()))
            } else {
                None
            }
        })
        .0;
        let b = scan_replace(&b, |b, i| {
            if b[i..].starts_with(b"--") && !(i >= 2 && &b[i - 2..i] == b"xn") {
                Some((2, en.to_vec()))
            } else {
                None
            }
        })
        .0;
        scan_replace(&b, |b, i| {
            if b.get(i) == Some(&b'-')
                && (i == 0 || sp.before(b, i))
                && (dollar(b, i + 1) || sp.at(b, i + 1).is_some())
            {
                Some((1, en.to_vec()))
            } else {
                None
            }
        })
        .0
    }
}

/// `preg_replace( '/\b(\d(?(?<=0)[\d\.,]+|[\d\.,]*))x(\d[\d\.,]*)\b/', '$1&#215;$2', $text )`.
fn texturize_times(b: &[u8]) -> Vec<u8> {
    let wb = |b: &[u8], i: usize| {
        let before = i > 0 && phpfn::is_word(b[i - 1]);
        let after = i < b.len() && phpfn::is_word(b[i]);
        before != after
    };
    scan_replace(b, |b, i| {
        if !b.get(i).is_some_and(u8::is_ascii_digit) || !wb(b, i) {
            return None;
        }
        let g1_end = digit_run(b, i + 1, b".,");
        if b[i] == b'0' && g1_end == i + 1 {
            return None;
        }
        if b.get(g1_end) != Some(&b'x') || !b.get(g1_end + 1).is_some_and(u8::is_ascii_digit) {
            return None;
        }
        let g2_start = g1_end + 1;
        let run_end = digit_run(b, g2_start + 1, b".,");
        let mut k = run_end;
        while k > g2_start {
            if wb(b, k) {
                return Some((k - i, cat(&[&b[i..g1_end], b"&#215;", &b[g2_start..k]])));
            }
            k -= 1;
        }
        None
    })
    .0
}

/// `wptexturize_primes( $haystack, $needle, $prime, $open_quote, $close_quote )`:
/// implements a logic tree to determine whether or not "7'." represents seven feet,
/// then converts the special char into either a prime char or a closing quote char.
pub fn wptexturize_primes(
    ctx: &Ctx,
    haystack: &str,
    needle: &str,
    prime: &str,
    open_quote: &str,
    close_quote: &str,
) -> String {
    let sp = &Spaces::new(ctx);
    let flag = "<!--wp-prime-or-quote-->";
    let nb = needle.as_bytes();
    // "/$needle(?=\Z|[.,:;!?)}\-\]]|&gt;|$spaces)/"
    let quote_pattern = |s: &str, rep: &str| -> (String, usize) {
        let (out, n) = scan_replace(s.as_bytes(), |b, i| {
            if b[i..].starts_with(nb) && closing_lookahead(sp, b, i + nb.len()) {
                Some((nb.len(), rep.as_bytes().to_vec()))
            } else {
                None
            }
        });
        (crate::preg::to_string(out), n)
    };
    // "/(?<=\d)$needle/"
    let after_digit = |s: &str, what: &str, rep: &str| -> String {
        let wb = what.as_bytes();
        crate::preg::to_string(
            scan_replace(s.as_bytes(), |b, i| {
                if i > 0 && b[i - 1].is_ascii_digit() && b[i..].starts_with(wb) {
                    Some((wb.len(), rep.as_bytes().to_vec()))
                } else {
                    None
                }
            })
            .0,
        )
    };
    let no_digit = |s: &str, what: &str, rep: &str| -> (String, usize) {
        let wb = what.as_bytes();
        let (out, n) = scan_replace(s.as_bytes(), |b, i| {
            if !(i > 0 && b[i - 1].is_ascii_digit()) && b[i..].starts_with(wb) {
                Some((wb.len(), rep.as_bytes().to_vec()))
            } else {
                None
            }
        });
        (crate::preg::to_string(out), n)
    };

    let mut sentences: Vec<String> = haystack.split(open_quote).map(str::to_string).collect();
    for (key, sentence) in sentences.iter_mut().enumerate() {
        if !sentence.contains(needle) {
            continue;
        } else if key != 0 && (close_quote.is_empty() || !sentence.contains(close_quote)) {
            let (s, count) = quote_pattern(sentence, flag);
            *sentence = s;
            if count > 1 {
                // This sentence appears to have multiple closing quotes. Attempt Vulcan logic.
                let (s, count2) = no_digit(sentence, flag, close_quote);
                *sentence = s;
                if count2 == 0 {
                    let with_period = format!("{flag}.");
                    let pos = if sentence.contains(&with_period) {
                        sentence.rfind(&with_period)
                    } else {
                        sentence.rfind(flag)
                    };
                    if let Some(pos) = pos {
                        sentence.replace_range(pos..pos + flag.len(), close_quote);
                    }
                }
                *sentence = after_digit(sentence, needle, prime);
                *sentence = after_digit(sentence, flag, prime);
                *sentence = sentence.replace(flag, close_quote);
            } else if count == 1 {
                *sentence = sentence.replace(flag, close_quote);
                *sentence = after_digit(sentence, needle, prime);
            } else {
                *sentence = after_digit(sentence, needle, prime);
            }
        } else {
            *sentence = after_digit(sentence, needle, prime);
            *sentence = quote_pattern(sentence, close_quote).0;
        }
        if needle == "\"" && sentence.contains('"') {
            *sentence = sentence.replace('"', close_quote);
        }
    }
    sentences.join(open_quote)
}

/// `_wptexturize_pushpop_element( $text, &$stack, $disabled_elements )`: searches for
/// disabled element tags and pushes/pops them on the stack.
pub fn _wptexturize_pushpop_element(
    text: &str,
    stack: &mut Vec<String>,
    disabled_elements: &[String],
) {
    let b = text.as_bytes();
    let (opening_tag, name_offset) = if b.len() > 1 && b[1] != b'/' {
        (true, 1usize)
    } else if stack.is_empty() {
        return;
    } else {
        (false, 2usize)
    };
    let space: i64 = match text.find(' ') {
        None => -1,
        Some(p) => p as i64 - name_offset as i64,
    };
    let tag = php_substr(b, name_offset as i64, Some(space));
    let tag = String::from_utf8_lossy(&tag).into_owned();
    if disabled_elements.contains(&tag) {
        if opening_tag {
            stack.push(tag);
        } else if stack.last() == Some(&tag) {
            stack.pop();
        }
    }
}

/// PHP 8 `substr()` on bytes.
pub(crate) fn php_substr(s: &[u8], start: i64, length: Option<i64>) -> Vec<u8> {
    let len = s.len() as i64;
    let mut start = if start < 0 {
        (len + start).max(0)
    } else {
        start
    };
    if start > len {
        start = len;
    }
    let end = match length {
        None => len,
        Some(l) if l < 0 => (len + l).max(start),
        Some(l) => (start + l).min(len),
    };
    if end <= start {
        return Vec::new();
    }
    s[start as usize..end as usize].to_vec()
}

/// Collect `preg_match_all( '@\[/?([^<>&/\[\]\x00-\x20=]++)@', $text )` group 1.
fn bracket_names(b: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'[' {
            let mut j = i + 1;
            if b.get(j) == Some(&b'/') {
                j += 1;
            }
            let s = j;
            while j < b.len()
                && !matches!(
                    b[j],
                    b'<' | b'>' | b'&' | b'/' | b'[' | b']' | b'=' | 0..=0x20
                )
            {
                j += 1;
            }
            if j > s {
                names.push(String::from_utf8_lossy(&b[s..j]).into_owned());
                i = j;
                continue;
            }
        }
        i += 1;
    }
    names
}

/// The end of an HTML delimiter (`<...>` or comment) starting at `p` (`b[p] == '<'`).
fn html_delim_end(b: &[u8], p: usize) -> usize {
    if b[p + 1..].starts_with(b"!--") {
        // '!' (?:-(?!->)[^\-]*+)*+ (?:-->)?
        let mut q = p + 2;
        while q < b.len() && b[q] == b'-' && !b[q + 1..].starts_with(b"->") {
            q += 1;
            while q < b.len() && b[q] != b'-' {
                q += 1;
            }
        }
        if b[q..].starts_with(b"-->") {
            q += 3;
        }
        q
    } else {
        match b[p + 1..].iter().position(|&c| c == b'>') {
            Some(k) => p + 1 + k + 1,
            None => b.len(),
        }
    }
}

/// `_get_wptexturize_shortcode_regex()` matched at `p`; returns the possible match
/// ends (the `\]\]?` alternative first).
fn texturize_shortcode_at(
    b: &[u8],
    p: usize,
    tagnames: &[String],
) -> Option<(usize, Option<usize>)> {
    if b.get(p) != Some(&b'[') {
        return None;
    }
    let mut q = p + 1;
    if matches!(b.get(q), Some(b'/' | b'[')) {
        q += 1;
    }
    let name_ok = |q: usize| {
        tagnames.iter().find_map(|t| {
            let tb = t.as_bytes();
            if b[q..].starts_with(tb) && matches!(b.get(q + tb.len()), Some(c) if phpfn::is_pcre_space(*c) || *c == b']' || *c == b'/') {
                Some(q + tb.len())
            } else {
                None
            }
        })
    };
    let mut q = name_ok(q)?;
    loop {
        match b.get(q) {
            Some(c) if !matches!(c, b'[' | b']' | b'<' | b'>') => {
                while q < b.len() && !matches!(b[q], b'[' | b']' | b'<' | b'>') {
                    q += 1;
                }
            }
            Some(b'<') => {
                let mut k = q + 1;
                while k < b.len() && !matches!(b[k], b'[' | b']' | b'>') {
                    k += 1;
                }
                if b.get(k) == Some(&b'>') {
                    q = k + 1;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }
    if b.get(q) != Some(&b']') {
        return None;
    }
    let e1 = q + 1;
    if b.get(e1) == Some(&b']') {
        Some((e1 + 1, Some(e1)))
    } else {
        Some((e1, None))
    }
}

/// `preg_split( _get_wptexturize_split_regex( $shortcode_regex ), $text, -1,
/// PREG_SPLIT_DELIM_CAPTURE | PREG_SPLIT_NO_EMPTY )`.
fn texturize_split(text: &str, tagnames: &[String]) -> Vec<String> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut last = 0;
    let mut i = 0;
    let push = |out: &mut Vec<String>, s: &[u8]| {
        if !s.is_empty() {
            out.push(String::from_utf8_lossy(s).into_owned());
        }
    };
    while i < b.len() {
        let end = if b[i] == b'<' {
            Some(html_delim_end(b, i))
        } else if b[i] == b'[' && !tagnames.is_empty() {
            texturize_shortcode_at(b, i, tagnames).map(|(e, _)| e)
        } else {
            None
        };
        if let Some(e) = end {
            push(&mut out, &b[last..i]);
            push(&mut out, &b[i..e]);
            i = e;
            last = e;
            continue;
        }
        i += 1;
    }
    push(&mut out, &b[last..]);
    out
}

/// `1 === preg_match( '/^' . $shortcode_regex . '$/', $curl )`.
fn is_full_texturize_shortcode(curl: &str, tagnames: &[String]) -> bool {
    let b = curl.as_bytes();
    match texturize_shortcode_at(b, 0, tagnames) {
        None => false,
        Some((e, alt)) => {
            let ends = |e: usize| e == b.len() || (e + 1 == b.len() && b[e] == b'\n');
            ends(e) || alt.is_some_and(ends)
        }
    }
}

/// `wptexturize( $text )`: replaces common plain text characters with formatted
/// entities (smart quotes, dashes, ellipses, primes, the multiplication sign, ...),
/// skipping `no_texturize_tags` / `no_texturize_shortcodes` content.
pub fn wptexturize(ctx: &Ctx, text: &str) -> String {
    if text.is_empty() || text == "0" {
        return text.to_string();
    }
    let run = apply_filters(ctx, "run_wptexturize", Value::Bool(true), &[]);
    if run == Value::Bool(false) {
        return text.to_string();
    }
    let t = Texturizer::new(ctx);

    let no_texturize_tags = value_to_string_list(&apply_filters(
        ctx,
        "no_texturize_tags",
        string_list_value(&["pre", "code", "kbd", "style", "script", "tt"]),
        &[],
    ));
    let no_texturize_shortcodes = value_to_string_list(&apply_filters(
        ctx,
        "no_texturize_shortcodes",
        json!(["code"]),
        &[],
    ));
    let mut tags_stack: Vec<String> = Vec::new();
    let mut shortcodes_stack: Vec<String> = Vec::new();

    let found = bracket_names(text.as_bytes());
    let tagnames: Vec<String> = shortcode_tag_names(ctx)
        .into_iter()
        .filter(|t| found.contains(t))
        .collect();
    let found_shortcodes = !tagnames.is_empty();

    let static_pairs: Vec<(&str, &str)> = t
        .static_pairs
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();

    let mut textarr = texturize_split(text, &tagnames);
    for curl in textarr.iter_mut() {
        let first = curl.as_bytes()[0];
        if first == b'<' {
            if curl.starts_with("<!--") {
                continue;
            }
            *curl = texturize_ampersands(curl);
            _wptexturize_pushpop_element(curl, &mut tags_stack, &no_texturize_tags);
        } else if phpfn::trim(curl).is_empty() {
            continue;
        } else if first == b'[' && found_shortcodes && is_full_texturize_shortcode(curl, &tagnames)
        {
            if !curl.starts_with("[[") && !curl.ends_with("]]") {
                _wptexturize_pushpop_element(curl, &mut shortcodes_stack, &no_texturize_shortcodes);
            } else {
                continue;
            }
        } else if shortcodes_stack.is_empty() && tags_stack.is_empty() {
            let mut c = phpfn::str_replace_seq(curl, &static_pairs);
            if c.contains('\'') {
                c = crate::preg::to_string(t.apos(c.into_bytes()));
                c = wptexturize_primes(
                    ctx,
                    &c,
                    "'",
                    &t.prime,
                    OPEN_SQ_FLAG,
                    &t.closing_single_quote,
                );
                c = c.replace(APOS_FLAG, &t.apos);
                c = c.replace(OPEN_SQ_FLAG, &t.opening_single_quote);
            }
            if c.contains('"') {
                c = crate::preg::to_string(t.quote(c.into_bytes()));
                c = wptexturize_primes(
                    ctx,
                    &c,
                    "\"",
                    &t.double_prime,
                    OPEN_Q_FLAG,
                    &t.closing_quote,
                );
                c = c.replace(OPEN_Q_FLAG, &t.opening_quote);
            }
            if c.contains('-') {
                c = crate::preg::to_string(t.dash(c.into_bytes()));
            }
            let cb = c.as_bytes();
            if cb.windows(2).enumerate().any(|(k, w)| {
                k > 0 && cb[k - 1].is_ascii_digit() && w[0] == b'x' && w[1].is_ascii_digit()
            }) {
                c = crate::preg::to_string(texturize_times(cb));
            }
            *curl = texturize_ampersands(&c);
        }
    }
    textarr.concat()
}

/// `convert_chars( $content )`: converts lone `&` characters into `&#038;`.
pub fn convert_chars(content: &str) -> String {
    if !content.contains('&') {
        return content.to_string();
    }
    // preg_replace( '/&([^#])(?![a-z1-4]{1,8};)/i', '&#038;$1', $content )
    let b = content.as_bytes();
    let (out, _) = scan_replace(b, |b, i| {
        if b.get(i) != Some(&b'&') {
            return None;
        }
        let c = *b.get(i + 1)?;
        if c == b'#' {
            return None;
        }
        let mut k = i + 2;
        while k < b.len() && (b[k].is_ascii_alphabetic() || (b'1'..=b'4').contains(&b[k])) {
            k += 1;
        }
        let n = k - (i + 2);
        if (1..=8).contains(&n) && b.get(k) == Some(&b';') {
            return None;
        }
        Some((2, vec![b'&', b'#', b'0', b'3', b'8', b';', c]))
    });
    crate::preg::to_string(out)
}

/// `convert_invalid_entities( $content )`: converts invalid Windows-1252 numeric
/// references (`&#128;`–`&#159;`) into valid Unicode references.
pub fn convert_invalid_entities(content: &str) -> String {
    const WIN: &[(&str, &str)] = &[
        ("&#128;", "&#8364;"),
        ("&#129;", ""),
        ("&#130;", "&#8218;"),
        ("&#131;", "&#402;"),
        ("&#132;", "&#8222;"),
        ("&#133;", "&#8230;"),
        ("&#134;", "&#8224;"),
        ("&#135;", "&#8225;"),
        ("&#136;", "&#710;"),
        ("&#137;", "&#8240;"),
        ("&#138;", "&#352;"),
        ("&#139;", "&#8249;"),
        ("&#140;", "&#338;"),
        ("&#141;", ""),
        ("&#142;", "&#381;"),
        ("&#143;", ""),
        ("&#144;", ""),
        ("&#145;", "&#8216;"),
        ("&#146;", "&#8217;"),
        ("&#147;", "&#8220;"),
        ("&#148;", "&#8221;"),
        ("&#149;", "&#8226;"),
        ("&#150;", "&#8211;"),
        ("&#151;", "&#8212;"),
        ("&#152;", "&#732;"),
        ("&#153;", "&#8482;"),
        ("&#154;", "&#353;"),
        ("&#155;", "&#8250;"),
        ("&#156;", "&#339;"),
        ("&#157;", ""),
        ("&#158;", "&#382;"),
        ("&#159;", "&#376;"),
    ];
    if content.contains("&#1") {
        phpfn::strtr(content, WIN)
    } else {
        content.to_string()
    }
}

/// `capital_P_dangit( $text )`: forever eliminate "Wordpress" from the planet (or at
/// least the little bit we can influence).
#[allow(non_snake_case)]
pub fn capital_P_dangit(ctx: &Ctx, text: &str) -> String {
    let cf = current_filter(ctx);
    if cf.as_deref() == Some("the_title") || cf.as_deref() == Some("wp_title") {
        return text.replace("Wordpress", "WordPress");
    }
    let dblq = _x(ctx, "&#8220;", "opening curly double quote");
    let a = format!("{dblq}Wordpress");
    let r = format!("{dblq}WordPress");
    phpfn::str_replace_seq(
        text,
        &[
            (" Wordpress", " WordPress"),
            ("&#8216;Wordpress", "&#8216;WordPress"),
            (a.as_str(), r.as_str()),
            (">Wordpress", ">WordPress"),
            ("(Wordpress", "(WordPress"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushpop() {
        let dis = vec!["pre".to_string(), "code".to_string()];
        let mut st = Vec::new();
        _wptexturize_pushpop_element("<pre class=\"x\">", &mut st, &dis);
        assert_eq!(st, vec!["pre"]);
        _wptexturize_pushpop_element("</code>", &mut st, &dis);
        assert_eq!(st, vec!["pre"]);
        _wptexturize_pushpop_element("</pre>", &mut st, &dis);
        assert!(st.is_empty());
        _wptexturize_pushpop_element("[code lang=x]", &mut st, &dis);
        assert_eq!(st, vec!["code"]);
    }

    #[test]
    fn substr() {
        assert_eq!(php_substr(b"<pre>", 1, Some(-1)), b"pre");
        assert_eq!(php_substr(b"<", 2, Some(-1)), b"");
        assert_eq!(php_substr(b"abc", 1, Some(0)), b"");
    }

    #[test]
    fn chars() {
        assert_eq!(
            convert_chars("a & b &amp; &#1; &a; &&x"),
            "a &#038; b &amp; &#1; &#038;a; &#038;&x"
        );
        assert_eq!(convert_invalid_entities("&#128;&#129;&#1;"), "&#8364;&#1;");
    }
}
