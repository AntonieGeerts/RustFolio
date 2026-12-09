//! `_wp_apply_block_content_filters()` (blocks.php), shared by `core/template-part`.

use rf_core::Ctx;

/// `_wp_apply_block_content_filters( $content, $context, $seen_ids, $id )`. `mark` / `unmark`
/// are the `$seen_ids[ $id ] = true` / `unset( $seen_ids[ $id ] )` steps around
/// `do_blocks()` (no-ops when the caller has no recursion guard).
pub fn _wp_apply_block_content_filters(ctx: &Ctx, content: &str, context: &str, mark: impl FnOnce(), unmark: impl FnOnce()) -> String {
    let mut content = rf_formatting::autop::shortcode_unautop(ctx, content);
    content = rf_formatting::shortcodes::do_shortcode(ctx, &content, false);
    mark();
    content = rf_blocks::do_blocks(ctx, &content);
    unmark();
    content = rf_formatting::texturize::wptexturize(ctx, &content);
    content = rf_formatting::smilies::convert_smilies(ctx, &content);
    content = rf_media::img::wp_filter_content_tags(ctx, &content, Some(context));
    rf_media::embed::autoembed(ctx, &content)
}
