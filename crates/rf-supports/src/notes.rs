//! Inline note markers (`wp_strip_inline_note_markers()`, wp-includes/comment.php, 7.1.0).
//!
//! Hooked on `render_block` (priority 10) in default-filters.php right after
//! `wp_render_typography_support` and before every block-supports `render_block` filter, so it
//! is registered here to keep the PHP callback order.

use rf_html::{TagProcessor, TagQuery, TextReplacement};

/// `wp_strip_inline_note_markers( $block_content )` — unwraps every `<mark class="wp-note">`
/// (opener and its matching closer) while keeping the text it wraps. Other `<mark>`
/// elements, comments and attribute values are left untouched.
pub fn wp_strip_inline_note_markers(block_content: &str) -> String {
    if !block_content.contains("wp-note") {
        return block_content.to_string();
    }

    let mut processor = TagProcessor::new(block_content);
    // Walk every `<mark>`, tracking note nesting on a stack so each note opener pairs with
    // its own closer, and unwrap only the note markers.
    let mut mark_stack: Vec<bool> = Vec::new();
    while processor.next_tag(TagQuery::new().tag_name("MARK").visit_closers()) {
        let is_note = if processor.is_tag_closer() {
            mark_stack.pop().unwrap_or(false)
        } else {
            let is_note = processor.has_class("wp-note") == Some(true);
            mark_stack.push(is_note);
            is_note
        };

        if is_note {
            // remove_token(): replace the current token's bookmark span with nothing.
            if processor.set_bookmark("here")
                && let Some(span) = processor.get_bookmark("here")
            {
                processor.add_lexical_update(TextReplacement {
                    start: span.start,
                    length: span.length,
                    text: String::new(),
                });
            }
        }
    }

    processor.get_updated_html()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_note_marks_only() {
        assert_eq!(wp_strip_inline_note_markers("<p>plain</p>"), "<p>plain</p>");
        assert_eq!(
            wp_strip_inline_note_markers(
                r#"<p>a <mark class="wp-note" data-id="1">b <mark>c</mark></mark> d</p>"#
            ),
            "<p>a b <mark>c</mark> d</p>"
        );
        assert_eq!(
            wp_strip_inline_note_markers(
                r#"<p><!-- </mark> --><mark class="x wp-note">n</mark></mark></p>"#
            ),
            "<p><!-- </mark> -->n</mark></p>"
        );
        assert_eq!(
            wp_strip_inline_note_markers(
                r#"<p><mark class="wp-note">a<mark class="wp-note">b</mark>c</mark>x <span class=wp-note>s</span></p>"#
            ),
            "<p>abcx <span class=wp-note>s</span></p>"
        );
    }
}
