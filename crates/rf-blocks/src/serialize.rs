//! Block serialization (wp-includes/blocks.php): `serialize_block_attributes()`,
//! `strip_core_block_namespace()`, `get_comment_delimited_block_content()`,
//! `serialize_block()`, `serialize_blocks()`, `traverse_and_serialize_block(s)()`,
//! `remove_serialized_parent_block()`, `extract_serialized_parent_block()`,
//! `has_blocks()`, `has_block()`, `block_version()`.

use crate::parser::ParsedBlock;
use crate::php_json::{php_empty_str, php_json_encode, PhpJsonFlags};
use rf_core::Value;

/// `serialize_block_attributes( $block_attributes )` — JSON-encodes attributes
/// (`JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE`) and then substitutes characters
/// that could interfere with embedding the result in an HTML comment.
pub fn serialize_block_attributes(block_attributes: &Value) -> String {
    let encoded = php_json_encode(block_attributes, PhpJsonFlags::UNESCAPED_SLASHES_UNICODE);
    // strtr() with: '\\' => '\u005c', '--' => '\u002d\u002d', '<' => '\u003c',
    // '>' => '\u003e', '&' => '\u0026', '\"' => '\u0022'. strtr() replaces the longest
    // match at each position, left to right, never rescanning replaced text.
    let b = encoded.as_bytes();
    let mut out = String::with_capacity(encoded.len() + 16);
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        let rep: Option<(&str, usize)> = match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'\\') => Some(("\\u005c", 2)),
            b'\\' if b.get(i + 1) == Some(&b'"') => Some(("\\u0022", 2)),
            b'-' if b.get(i + 1) == Some(&b'-') => Some(("\\u002d\\u002d", 2)),
            b'<' => Some(("\\u003c", 1)),
            b'>' => Some(("\\u003e", 1)),
            b'&' => Some(("\\u0026", 1)),
            _ => None,
        };
        match rep {
            Some((r, len)) => {
                out.push_str(&encoded[last..i]);
                out.push_str(r);
                i += len;
                last = i;
            }
            None => i += 1,
        }
    }
    out.push_str(&encoded[last..]);
    out
}

/// `strip_core_block_namespace( $block_name )` — removes the default `core/` namespace.
pub fn strip_core_block_namespace(block_name: Option<&str>) -> Option<String> {
    block_name.map(|n| n.strip_prefix("core/").unwrap_or(n).to_string())
}

/// Whether attributes are "empty" in the PHP sense (`empty( $block_attributes )`).
fn attrs_are_empty(attrs: &Value) -> bool {
    match attrs {
        Value::Object(m) => m.is_empty(),
        Value::Array(a) => a.is_empty(),
        other => crate::php_json::php_empty(other),
    }
}

/// `get_comment_delimited_block_content( $block_name, $block_attributes, $block_content )`.
pub fn get_comment_delimited_block_content(block_name: Option<&str>, block_attributes: &Value, block_content: &str) -> String {
    let Some(name) = block_name else {
        return block_content.to_string();
    };
    let serialized_block_name = strip_core_block_namespace(Some(name)).unwrap_or_default();
    let serialized_attributes =
        if attrs_are_empty(block_attributes) { String::new() } else { format!("{} ", serialize_block_attributes(block_attributes)) };
    if php_empty_str(block_content) {
        return format!("<!-- wp:{serialized_block_name} {serialized_attributes}/-->");
    }
    format!("<!-- wp:{serialized_block_name} {serialized_attributes}-->{block_content}<!-- /wp:{serialized_block_name} -->")
}

/// Attributes as serialized: non-arrays become an empty array.
fn serializable_attrs(block: &ParsedBlock) -> Value {
    match &block.attrs {
        Value::Object(_) | Value::Array(_) => block.attrs.clone(),
        _ => Value::Object(Default::default()),
    }
}

/// `serialize_block( $block )` — the content of a block, including comment delimiters,
/// serializing all attributes from the given parsed block.
pub fn serialize_block(block: &ParsedBlock) -> String {
    // Recursive over inner blocks: grow the stack on demand (deep trees built in code are
    // not bounded by the parser's nesting cap).
    stacker::maybe_grow(64 * 1024, 4 * 1024 * 1024, || serialize_block_impl(block))
}

fn serialize_block_impl(block: &ParsedBlock) -> String {
    let mut block_content = String::new();
    let mut index = 0;
    for chunk in &block.inner_content {
        match chunk {
            Some(s) => block_content.push_str(s),
            None => {
                if let Some(inner) = block.inner_blocks.get(index) {
                    block_content.push_str(&serialize_block(inner));
                }
                index += 1;
            }
        }
    }
    get_comment_delimited_block_content(block.block_name.as_deref(), &serializable_attrs(block), &block_content)
}

/// `serialize_blocks( $blocks )`.
pub fn serialize_blocks(blocks: &[ParsedBlock]) -> String {
    blocks.iter().map(serialize_block).collect()
}

/// A traversal callback: `( &$block, &$parent_block, $prev_or_next_block )` → markup.
pub type BlockVisitorFn<'a> = Box<dyn FnMut(&mut ParsedBlock, Option<&mut ParsedBlock>, Option<&ParsedBlock>) -> String + 'a>;

/// The `$pre_callback` / `$post_callback` pair of `traverse_and_serialize_block(s)()`.
#[derive(Default)]
pub struct BlockVisitors<'a> {
    /// Called before a block is traversed; returned markup is prepended.
    pub pre: Option<BlockVisitorFn<'a>>,
    /// Called (before traversal of the block, like WordPress) with the next sibling;
    /// returned markup is appended after the block.
    pub post: Option<BlockVisitorFn<'a>>,
}

/// `traverse_and_serialize_block( $block, $pre_callback, $post_callback )`.
pub fn traverse_and_serialize_block(block: ParsedBlock, visitors: &mut BlockVisitors<'_>) -> String {
    let mut block = block;
    let mut block_content = String::new();
    let mut block_index = 0usize;
    let mut post_markup: Option<String> = None;
    let chunks = block.inner_content.clone();
    for chunk in chunks {
        match chunk {
            Some(s) => block_content.push_str(&s),
            None => {
                let Some(mut inner_block) = block.inner_blocks.get(block_index).cloned() else {
                    block_index += 1;
                    continue;
                };
                if let Some(pre) = visitors.pre.as_mut() {
                    let prev = if block_index == 0 { None } else { block.inner_blocks.get(block_index - 1).cloned() };
                    block_content.push_str(&pre(&mut inner_block, Some(&mut block), prev.as_ref()));
                }
                if let Some(post) = visitors.post.as_mut() {
                    let next = if block.inner_blocks.len().wrapping_sub(1) == block_index {
                        None
                    } else {
                        block.inner_blocks.get(block_index + 1).cloned()
                    };
                    post_markup = Some(post(&mut inner_block, Some(&mut block), next.as_ref()));
                }
                block_content.push_str(&traverse_and_serialize_block(inner_block, visitors));
                block_content.push_str(post_markup.as_deref().unwrap_or(""));
                block_index += 1;
            }
        }
    }
    get_comment_delimited_block_content(block.block_name.as_deref(), &serializable_attrs(&block), &block_content)
}

/// `traverse_and_serialize_blocks( $blocks, $pre_callback, $post_callback )`.
pub fn traverse_and_serialize_blocks(blocks: &[ParsedBlock], visitors: &mut BlockVisitors<'_>) -> String {
    let mut result = String::new();
    let mut post_markup: Option<String> = None;
    for (index, block) in blocks.iter().enumerate() {
        let mut block = block.clone();
        if let Some(pre) = visitors.pre.as_mut() {
            let prev = if index == 0 { None } else { blocks.get(index - 1) };
            result.push_str(&pre(&mut block, None, prev));
        }
        if let Some(post) = visitors.post.as_mut() {
            let next = if blocks.len() - 1 == index { None } else { blocks.get(index + 1) };
            post_markup = Some(post(&mut block, None, next));
        }
        result.push_str(&traverse_and_serialize_block(block, visitors));
        result.push_str(post_markup.as_deref().unwrap_or(""));
    }
    result
}

/// PHP `substr( $s, $start, $length )` on bytes, clamped to char boundaries.
fn php_substr(s: &str, start: i64, length: Option<i64>) -> String {
    let n = s.len() as i64;
    let mut st = if start < 0 { (n + start).max(0) } else { start };
    if st > n {
        return String::new();
    }
    let mut end = match length {
        None => n,
        Some(l) if l < 0 => n + l,
        Some(l) => (st + l).min(n),
    };
    if end < st {
        return String::new();
    }
    while st < n && !s.is_char_boundary(st as usize) {
        st += 1;
    }
    while end > st && !s.is_char_boundary(end as usize) {
        end -= 1;
    }
    s[st as usize..end as usize].to_string()
}

/// `remove_serialized_parent_block( $serialized_block )` — the serialized markup of the
/// inner blocks of a serialized block.
pub fn remove_serialized_parent_block(serialized_block: &str) -> String {
    let start = serialized_block.find("-->").map(|p| p as i64).unwrap_or(0) + 3;
    let end = serialized_block.rfind("<!--").map(|p| p as i64).unwrap_or(0);
    php_substr(serialized_block, start, Some(end - start))
}

/// `extract_serialized_parent_block( $serialized_block )` — the serialized markup of the
/// wrapper block without its inner blocks.
pub fn extract_serialized_parent_block(serialized_block: &str) -> String {
    let start = serialized_block.find("-->").map(|p| p as i64).unwrap_or(0) + 3;
    let end = serialized_block.rfind("<!--").map(|p| p as i64).unwrap_or(0);
    format!("{}{}", php_substr(serialized_block, 0, Some(start)), php_substr(serialized_block, end, None))
}

/// `has_blocks( $post )` for a content string: whether it contains `<!-- wp:`.
pub fn has_blocks(content: &str) -> bool {
    content.contains("<!-- wp:")
}

/// `has_block( $block_name, $post )` for a content string.
pub fn has_block(block_name: &str, content: &str) -> bool {
    if !has_blocks(content) {
        return false;
    }
    let block_name = if block_name.contains('/') { block_name.to_string() } else { format!("core/{block_name}") };
    let mut found = content.contains(&format!("<!-- wp:{block_name} "));
    if !found {
        let serialized = strip_core_block_namespace(Some(&block_name)).unwrap_or_default();
        if serialized != block_name {
            found = content.contains(&format!("<!-- wp:{serialized} "));
        }
    }
    found
}

/// `block_version( $content )` — 1 if the content contains blocks, 0 otherwise.
pub fn block_version(content: &str) -> i32 {
    if has_blocks(content) { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_blocks;
    use serde_json::json;

    #[test]
    fn attributes_escaping_matches_php() {
        // Captured from wp-php:
        // serialize_block_attributes(["a"=>"x\u{2028}y<>&\"\\--/é","b"=>1.0,"c"=>[]])
        let v = json!({"a":"x\u{2028}y<>&\"\\--/é","b":1.0,"c":[]});
        assert_eq!(serialize_block_attributes(&v), r#"{"a":"x\u2028y\u003c\u003e\u0026\u0022\u005c\u002d\u002d/é","b":1,"c":[]}"#);
    }

    #[test]
    fn delimiters() {
        assert_eq!(get_comment_delimited_block_content(None, &json!({}), "x"), "x");
        assert_eq!(get_comment_delimited_block_content(Some("core/p"), &json!({}), ""), "<!-- wp:p /-->");
        assert_eq!(get_comment_delimited_block_content(Some("my/b"), &json!({"a":1}), "c"), "<!-- wp:my/b {\"a\":1} -->c<!-- /wp:my/b -->");
        assert_eq!(get_comment_delimited_block_content(Some("core/p"), &json!({}), "0"), "<!-- wp:p /-->");
    }

    #[test]
    fn roundtrip() {
        let doc = "a<!-- wp:group {\"tagName\":\"main\"} --><div><!-- wp:paragraph --><p>x</p><!-- /wp:paragraph --><!-- wp:my/void {\"a\":[1,2]} /--></div><!-- /wp:group -->b";
        assert_eq!(serialize_blocks(&parse_blocks(doc)), doc);
        assert!(has_block("group", doc));
        assert!(has_block("core/group", doc));
        assert!(!has_block("core/my", doc));
        assert_eq!(block_version(doc), 1);
    }

    #[test]
    fn parent_block_helpers() {
        let s = "<!-- wp:post-content {\"a\":1} --><!-- wp:p /--><!-- /wp:post-content -->";
        assert_eq!(remove_serialized_parent_block(s), "<!-- wp:p /-->");
        assert_eq!(extract_serialized_parent_block(s), "<!-- wp:post-content {\"a\":1} --><!-- /wp:post-content -->");
    }
}
