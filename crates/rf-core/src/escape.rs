//! Minimal escaping helpers for crates that only depend on rf-core.
//! The canonical, WordPress-exact implementations (`esc_html`, `esc_attr`, `esc_url`,
//! `esc_js`, `esc_textarea`, kses ...) live in `rf-formatting`; prefer those.

/// Encode `& < > " '` like `htmlspecialchars($s, ENT_QUOTES)`, without double-encoding
/// existing valid entities (WordPress `_wp_specialchars` with `double_encode = false`).
pub fn specialchars(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let b = s.as_bytes();
    let mut i = 0;
    while i < s.len() {
        let c = b[i];
        match c {
            b'&' => {
                if let Some(len) = entity_len(&s[i..]) {
                    out.push_str(&s[i..i + len]);
                    i += len;
                    continue;
                }
                out.push_str("&amp;");
            }
            b'<' => out.push_str("&lt;"),
            b'>' => out.push_str("&gt;"),
            b'"' => out.push_str("&quot;"),
            b'\'' => out.push_str("&#039;"),
            _ => {
                let ch_len = utf8_len(c);
                out.push_str(&s[i..i + ch_len]);
                i += ch_len;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

/// If `s` starts with a syntactically valid entity (`&name;`, `&#123;`, `&#x1F;`), its length.
fn entity_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() < 3 || b[0] != b'&' {
        return None;
    }
    let mut j = 1;
    if b[1] == b'#' {
        j = 2;
        let hex = b.get(2).is_some_and(|c| *c == b'x' || *c == b'X');
        if hex {
            j = 3;
        }
        let start = j;
        while j < b.len() && (if hex { b[j].is_ascii_hexdigit() } else { b[j].is_ascii_digit() }) {
            j += 1;
        }
        if j == start || j >= b.len() || b[j] != b';' {
            return None;
        }
        return Some(j + 1);
    }
    while j < b.len() && b[j].is_ascii_alphanumeric() {
        j += 1;
    }
    if j == 1 || j >= b.len() || b[j] != b';' || !b[1].is_ascii_alphabetic() {
        return None;
    }
    Some(j + 1)
}

/// Basic `esc_html()`.
pub fn esc_html(s: &str) -> String {
    specialchars(s)
}
/// Basic `esc_attr()`.
pub fn esc_attr(s: &str) -> String {
    specialchars(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_double_encode() {
        assert_eq!(esc_html("a & b &amp; <c> \"d\" 'e' &#8217; &x"), "a &amp; b &amp; &lt;c&gt; &quot;d&quot; &#039;e&#039; &#8217; &amp;x");
    }
}
