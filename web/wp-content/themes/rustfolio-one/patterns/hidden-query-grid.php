<?php
/**
 * Title: Posts grid (template)
 * Slug: rustfolio-one/hidden-query-grid
 * Inserter: no
 * Description: Three-column grid of posts used by the index, home and archive templates.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:query {"query":{"perPage":9,"pages":0,"offset":0,"postType":"post","order":"desc","orderBy":"date","author":"","search":"","exclude":[],"sticky":"","inherit":true,"taxQuery":null,"parents":[]},"align":"wide","layout":{"type":"default"}} -->
<div class="wp-block-query alignwide">
	<!-- wp:post-template {"style":{"spacing":{"blockGap":"var:preset|spacing|50"}},"layout":{"type":"grid","columnCount":3,"minimumColumnWidth":"18rem"}} -->
		<!-- wp:group {"style":{"spacing":{"blockGap":"var:preset|spacing|20"}},"layout":{"type":"default"}} -->
		<div class="wp-block-group">
			<!-- wp:post-featured-image {"isLink":true,"aspectRatio":"4/3","style":{"spacing":{"margin":{"bottom":"var:preset|spacing|20"}}}} /-->
			<!-- wp:post-terms {"term":"category"} /-->
			<!-- wp:post-title {"isLink":true,"fontSize":"large"} /-->
			<!-- wp:post-excerpt {"excerptLength":24} /-->
			<!-- wp:post-date {"isLink":true} /-->
		</div>
		<!-- /wp:group -->
	<!-- /wp:post-template -->
	<!-- wp:group {"style":{"spacing":{"padding":{"top":"var:preset|spacing|60","bottom":"var:preset|spacing|70"}}},"layout":{"type":"default"}} -->
	<div class="wp-block-group" style="padding-top:var(--wp--preset--spacing--60);padding-bottom:var(--wp--preset--spacing--70)">
		<!-- wp:query-pagination {"paginationArrow":"arrow","layout":{"type":"flex","justifyContent":"space-between"}} -->
			<!-- wp:query-pagination-previous {"label":"<?php esc_html_e( 'Newer posts', 'rustfolio-one' ); ?>"} /-->
			<!-- wp:query-pagination-numbers /-->
			<!-- wp:query-pagination-next {"label":"<?php esc_html_e( 'Older posts', 'rustfolio-one' ); ?>"} /-->
		<!-- /wp:query-pagination -->
	</div>
	<!-- /wp:group -->
	<!-- wp:query-no-results -->
		<!-- wp:paragraph -->
<p><?php esc_html_e( 'Nothing here yet. Try a search with different keywords.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
		<!-- wp:pattern {"slug":"rustfolio-one/hidden-search"} /-->
	<!-- /wp:query-no-results -->
</div>
<!-- /wp:query -->
