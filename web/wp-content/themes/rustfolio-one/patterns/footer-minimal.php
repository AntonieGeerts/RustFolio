<?php
/**
 * Title: Footer minimal
 * Slug: rustfolio-one/footer-minimal
 * Categories: footer
 * Keywords: footer, minimal, simple
 * Block Types: core/template-part/footer
 * Description: A single-row footer with site title, a few links and a credit line.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"align":"full","style":{"spacing":{"padding":{"top":"var:preset|spacing|40","bottom":"var:preset|spacing|40"},"margin":{"top":"0","bottom":"0"}},"border":{"top":{"color":"var:preset|color|accent-6","width":"1px","style":"solid"}}},"layout":{"type":"constrained"}} -->
<div class="wp-block-group alignfull" style="border-top-color:var(--wp--preset--color--accent-6);border-top-style:solid;border-top-width:1px;margin-top:0;margin-bottom:0;padding-top:var(--wp--preset--spacing--40);padding-bottom:var(--wp--preset--spacing--40)">
	<!-- wp:group {"align":"wide","style":{"spacing":{"blockGap":"var:preset|spacing|30"}},"layout":{"type":"flex","flexWrap":"wrap","justifyContent":"space-between"}} -->
	<div class="wp-block-group alignwide">
		<!-- wp:site-title {"level":0,"fontSize":"medium"} /-->
		<!-- wp:navigation {"overlayMenu":"never","layout":{"type":"flex","justifyContent":"center"},"style":{"spacing":{"blockGap":"var:preset|spacing|30"}}} -->
			<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Blog', 'rustfolio-one' ); ?>","url":"#"} /-->
			<!-- wp:navigation-link {"label":"<?php esc_html_e( 'About', 'rustfolio-one' ); ?>","url":"#"} /-->
			<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Contact', 'rustfolio-one' ); ?>","url":"#"} /-->
		<!-- /wp:navigation -->
		<!-- wp:paragraph {"fontSize":"x-small","fontFamily":"fira-code"} -->
		<p class="has-fira-code-font-family has-x-small-font-size"><?php esc_html_e( 'Proudly powered by RustFolio', 'rustfolio-one' ); ?></p>
		<!-- /wp:paragraph -->
	</div>
	<!-- /wp:group -->
</div>
<!-- /wp:group -->
