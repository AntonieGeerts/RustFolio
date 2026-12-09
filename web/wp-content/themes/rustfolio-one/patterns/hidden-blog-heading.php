<?php
/**
 * Title: Blog heading
 * Slug: rustfolio-one/hidden-blog-heading
 * Inserter: no
 * Description: Heading for the blog index and home templates.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"align":"wide","style":{"spacing":{"padding":{"top":"var:preset|spacing|60","bottom":"var:preset|spacing|50"},"blockGap":"var:preset|spacing|20"}},"layout":{"type":"constrained","contentSize":"760px","justifyContent":"left"}} -->
<div class="wp-block-group alignwide" style="padding-top:var(--wp--preset--spacing--60);padding-bottom:var(--wp--preset--spacing--50)">
	<!-- wp:paragraph {"className":"is-style-kicker"} -->
<p class="is-style-kicker"><?php esc_html_e( 'Journal', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
	<!-- wp:heading {"level":1,"className":"is-style-display"} -->
	<h1 class="wp-block-heading is-style-display"><?php esc_html_e( 'Notes from the workbench', 'rustfolio-one' ); ?></h1>
	<!-- /wp:heading -->
	<!-- wp:paragraph {"className":"is-style-lead"} -->
<p class="is-style-lead"><?php esc_html_e( 'Ideas, updates and longer reads, newest first.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
</div>
<!-- /wp:group -->
