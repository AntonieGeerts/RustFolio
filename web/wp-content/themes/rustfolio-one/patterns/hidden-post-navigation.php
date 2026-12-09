<?php
/**
 * Title: Post navigation
 * Slug: rustfolio-one/hidden-post-navigation
 * Inserter: no
 * Description: Previous and next post links.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"tagName":"nav","ariaLabel":"<?php esc_attr_e( 'Post navigation', 'rustfolio-one' ); ?>","style":{"spacing":{"padding":{"top":"var:preset|spacing|40","bottom":"var:preset|spacing|40"}},"border":{"top":{"color":"var:preset|color|accent-6","width":"1px","style":"solid"},"bottom":{"color":"var:preset|color|accent-6","width":"1px","style":"solid"}}},"layout":{"type":"flex","justifyContent":"space-between","flexWrap":"wrap"}} -->
<nav class="wp-block-group" aria-label="<?php esc_attr_e( 'Post navigation', 'rustfolio-one' ); ?>" style="border-top-color:var(--wp--preset--color--accent-6);border-top-style:solid;border-top-width:1px;border-bottom-color:var(--wp--preset--color--accent-6);border-bottom-style:solid;border-bottom-width:1px;padding-top:var(--wp--preset--spacing--40);padding-bottom:var(--wp--preset--spacing--40)">
	<!-- wp:post-navigation-link {"type":"previous","showTitle":true,"arrow":"arrow"} /-->
	<!-- wp:post-navigation-link {"showTitle":true,"arrow":"arrow"} /-->
</nav>
<!-- /wp:group -->
