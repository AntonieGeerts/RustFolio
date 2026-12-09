<?php
/**
 * Title: Post meta
 * Slug: rustfolio-one/hidden-post-meta
 * Inserter: no
 * Description: Post date and author shown under single post titles.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"style":{"spacing":{"blockGap":"0.5rem"}},"layout":{"type":"flex","flexWrap":"wrap"}} -->
<div class="wp-block-group">
	<!-- wp:post-date /-->
	<!-- wp:paragraph {"textColor":"contrast-2","fontSize":"x-small","fontFamily":"fira-code"} -->
	<p class="has-contrast-2-color has-text-color has-fira-code-font-family has-x-small-font-size"><?php echo esc_html_x( 'by', 'Prefix before the post author name', 'rustfolio-one' ); ?></p>
	<!-- /wp:paragraph -->
	<!-- wp:post-author-name {"isLink":true} /-->
</div>
<!-- /wp:group -->
