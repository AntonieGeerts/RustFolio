//! libxml2 text serialization as seen through PHP's SimpleXML (`addChild()` + `asXML()`),
//! used by `_oembed_create_xml()` and the sitemap renderer.

/// What libxml2 2.9 writes for the text given to `addChild( $name, $value )`
/// (`xmlStringGetNodeList()`, then `asXML()` of a UTF-8 document):
///
/// * `&#NN;` / `&#xHH;` (lowercase `x` only) become the character; a reference with an
///   invalid digit is dropped up to that digit (`&#X41;` → `X41;`), and value `0` or
///   anything above U+10FFFF writes nothing;
/// * `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;` are resolved, any other `&name;` becomes
///   an entity reference node (`xmlNewReference()` drops one leading `&` of the name), `&;`
///   disappears, and an `&` without a `;` ends the value: only the nodes created so far
///   are kept (the text after the last reference node is lost);
/// * the text is escaped like libxml2 (`&`, `<`, `>` and `\r`); everything else, control
///   characters included, is written raw. With `ascii` (a document without an encoding
///   declaration, e.g. `new SimpleXMLElement( '<oembed></oembed>' )`), `\r` is `&#xD;` and
///   every non-ASCII character a hex character reference (`&#x201C;`).
///
/// A surrogate reference (`&#xD800;`) makes libxml2 write the invalid UTF-8 bytes; here it
/// is U+FFFD (the body is a Rust string).
pub fn simplexml_text(value: &str, ascii: bool) -> String {
    let esc = |out: &mut String, s: &str| {
        for c in s.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '\r' if ascii => out.push_str("&#xD;"),
                '\r' => out.push_str("&#13;"),
                c if ascii && !c.is_ascii() => {
                    out.push_str(&format!("&#x{:X};", u32::from(c)));
                }
                c => out.push(c),
            }
        }
    };
    let b = value.as_bytes();
    let mut out = String::with_capacity(value.len() + 16);
    // `q`: start of the pending text, `cur`: scan position (byte offsets, always on char
    // boundaries when text is flushed: `&`, `;` and ASCII digits are single bytes).
    let (mut q, mut cur) = (0usize, 0usize);
    // Output length up to the last entity reference node (text before it was flushed into
    // a text node).
    let mut flushed = 0usize;
    while cur < b.len() {
        if b[cur] != b'&' {
            cur += 1;
            continue;
        }
        esc(&mut out, &value[q..cur]);
        let mut charval: u32 = 0;
        if b.get(cur + 1) == Some(&b'#') {
            let hex = b.get(cur + 2) == Some(&b'x');
            cur += if hex { 3 } else { 2 };
            loop {
                let Some(&t) = b.get(cur) else {
                    charval = 0;
                    break;
                };
                if t == b';' {
                    cur += 1;
                    break;
                }
                let d = match t {
                    b'0'..=b'9' => Some(u32::from(t - b'0')),
                    b'a'..=b'f' if hex => Some(u32::from(t - b'a') + 10),
                    b'A'..=b'F' if hex => Some(u32::from(t - b'A') + 10),
                    _ => None,
                };
                let Some(d) = d else {
                    charval = 0;
                    break;
                };
                charval = charval
                    .saturating_mul(if hex { 16 } else { 10 })
                    .saturating_add(d);
                cur += 1;
            }
            q = cur;
        } else {
            let start = cur + 1;
            let Some(len) = value[start..].find(';') else {
                // Unterminated entity reference: the pending text is dropped.
                out.truncate(flushed);
                return out;
            };
            let name = &value[start..start + len];
            match name {
                "" => {}
                "amp" => out.push_str("&amp;"),
                "lt" => out.push_str("&lt;"),
                "gt" => out.push_str("&gt;"),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                n => {
                    // An entity reference node, serialized as `&name;`.
                    out.push('&');
                    out.push_str(n.strip_prefix('&').unwrap_or(n));
                    out.push(';');
                    flushed = out.len();
                }
            }
            cur = start + len + 1;
            q = cur;
        }
        if charval != 0 && charval < 0x110000 {
            esc(
                &mut out,
                &char::from_u32(charval).unwrap_or('\u{FFFD}').to_string(),
            );
        }
    }
    esc(&mut out, &value[q..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_document() {
        // Captured from wp-php: _oembed_create_xml( [ 'a' => "x &#8220;y&#8221; &amp; z <b> &nbsp; \u{e9} \"q\" &#039;s\r\nl" ] ).
        assert_eq!(
            simplexml_text("x &#8220;y&#8221; &amp; z &lt;b&gt; &nbsp; \u{e9} &quot;q&quot; &#039;s\r\nl", true),
            "x &#x201C;y&#x201D; &amp; z &lt;b&gt; &nbsp; &#xE9; \"q\" 's&#xD;\nl"
        );
        assert_eq!(simplexml_text("&#x41;&#65; &hellip; &amp;#0; &amp;#1234567;", true), "AA &hellip; &amp;#0; &amp;#1234567;");
        assert_eq!(simplexml_text("a&#039;b&lt;c&gt;&nbsp;\r", false), "a'b&lt;c&gt;&nbsp;&#13;");
    }
}
