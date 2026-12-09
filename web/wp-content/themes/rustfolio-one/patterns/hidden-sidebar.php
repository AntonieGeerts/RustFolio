<?php
/**
 * Title: Sidebar
 * Slug: rustfolio-one/hidden-sidebar
 * Inserter: no
 * Description: Sidebar with an about box, search, recent posts and categories.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"style":{"spacing":{"blockGap":"var:preset|spacing|50"}},"layout":{"type":"default"}} -->
<div class="wp-block-group">
	<!-- wp:group {"className":"is-style-section-sand","style":{"spacing":{"padding":{"top":"var:preset|spacing|30","bottom":"var:preset|spacing|30","left":"var:preset|spacing|30","right":"var:preset|spacing|30"},"blockGap":"var:preset|spacing|20"},"border":{"radius":"16px"}},"layout":{"type":"default"}} -->
	<div class="wp-block-group is-style-section-sand" style="border-radius:16px;padding-top:var(--wp--preset--spacing--30);padding-right:var(--wp--preset--spacing--30);padding-bottom:var(--wp--preset--spacing--30);padding-left:var(--wp--preset--spacing--30)">
		<!-- wp:heading {"fontSize":"large"} -->
<h2 class="wp-block-heading has-large-font-size"><?php esc_html_e( 'About this site', 'rustfolio-one' ); ?></h2>
<!-- /wp:heading -->
		<!-- wp:paragraph {"fontSize":"small"} -->
<p class="has-small-font-size"><?php esc_html_e( 'A home for writing, projects and experiments. Notes go up when there is something worth sharing.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
	</div>
	<!-- /wp:group -->
	<!-- wp:pattern {"slug":"rustfolio-one/hidden-search"} /-->
	<!-- wp:group {"style":{"spacing":{"blockGap":"var:preset|spacing|20"}},"layout":{"type":"default"}} -->
	<div class="wp-block-group">
		<!-- wp:heading {"className":"is-style-kicker"} -->
		<h2 class="wp-block-heading is-style-kicker"><?php esc_html_e( 'Recent posts', 'rustfolio-one' ); ?></h2>
		<!-- /wp:heading -->
		<!-- wp:latest-posts {"postsToShow":4,"displayPostDate":true,"fontSize":"small"} /-->
	</div>
	<!-- /wp:group -->
	<!-- wp:group {"style":{"spacing":{"blockGap":"var:preset|spacing|20"}},"layout":{"type":"default"}} -->
	<div class="wp-block-group">
		<!-- wp:heading {"className":"is-style-kicker"} -->
		<h2 class="wp-block-heading is-style-kicker"><?php esc_html_e( 'Categories', 'rustfolio-one' ); ?></h2>
		<!-- /wp:heading -->
		<!-- wp:categories {"showPostCounts":true,"fontSize":"small"} /-->
	</div>
	<!-- /wp:group -->
</div>
<!-- /wp:group -->
