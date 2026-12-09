<?php
/**
 * Title: Footer
 * Slug: rustfolio-one/footer
 * Categories: footer
 * Keywords: footer, columns, links
 * Block Types: core/template-part/footer
 * Description: Dark footer with site identity, three link columns and a credit line.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"align":"full","className":"is-style-section-ink","style":{"spacing":{"padding":{"top":"var:preset|spacing|60","bottom":"var:preset|spacing|40"},"margin":{"top":"0","bottom":"0"}}},"layout":{"type":"constrained"}} -->
<div class="wp-block-group alignfull is-style-section-ink" style="margin-top:0;margin-bottom:0;padding-top:var(--wp--preset--spacing--60);padding-bottom:var(--wp--preset--spacing--40)">
	<!-- wp:columns {"align":"wide","style":{"spacing":{"blockGap":{"top":"var:preset|spacing|50","left":"var:preset|spacing|50"}}}} -->
	<div class="wp-block-columns alignwide">
		<!-- wp:column {"width":"40%"} -->
		<div class="wp-block-column" style="flex-basis:40%">
			<!-- wp:group {"style":{"spacing":{"blockGap":"0.65rem"}},"layout":{"type":"flex","flexWrap":"nowrap"}} -->
			<div class="wp-block-group">
				<!-- wp:site-logo {"width":36,"shouldSyncIcon":false} /-->
				<!-- wp:site-title {"level":2,"fontSize":"x-large"} /-->
			</div>
			<!-- /wp:group -->
			<!-- wp:site-tagline /-->
			<!-- wp:paragraph {"fontSize":"small"} -->
<p class="has-small-font-size"><?php esc_html_e( 'Built in the open, served at the speed of Rust. Pages, posts and patterns, without the waiting.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
		</div>
		<!-- /wp:column -->
		<!-- wp:column {"width":"20%"} -->
		<div class="wp-block-column" style="flex-basis:20%">
			<!-- wp:heading {"level":3,"className":"is-style-kicker"} -->
			<h3 class="wp-block-heading is-style-kicker"><?php esc_html_e( 'Explore', 'rustfolio-one' ); ?></h3>
			<!-- /wp:heading -->
			<!-- wp:navigation {"overlayMenu":"never","layout":{"type":"flex","orientation":"vertical"},"style":{"spacing":{"blockGap":"var:preset|spacing|10"}},"fontSize":"small"} -->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Blog', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Projects', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'About', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Contact', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- /wp:navigation -->
		</div>
		<!-- /wp:column -->
		<!-- wp:column {"width":"20%"} -->
		<div class="wp-block-column" style="flex-basis:20%">
			<!-- wp:heading {"level":3,"className":"is-style-kicker"} -->
			<h3 class="wp-block-heading is-style-kicker"><?php esc_html_e( 'Resources', 'rustfolio-one' ); ?></h3>
			<!-- /wp:heading -->
			<!-- wp:navigation {"overlayMenu":"never","layout":{"type":"flex","orientation":"vertical"},"style":{"spacing":{"blockGap":"var:preset|spacing|10"}},"fontSize":"small"} -->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Documentation', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Changelog', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Patterns', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Support', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- /wp:navigation -->
		</div>
		<!-- /wp:column -->
		<!-- wp:column {"width":"20%"} -->
		<div class="wp-block-column" style="flex-basis:20%">
			<!-- wp:heading {"level":3,"className":"is-style-kicker"} -->
			<h3 class="wp-block-heading is-style-kicker"><?php esc_html_e( 'Elsewhere', 'rustfolio-one' ); ?></h3>
			<!-- /wp:heading -->
			<!-- wp:navigation {"overlayMenu":"never","layout":{"type":"flex","orientation":"vertical"},"style":{"spacing":{"blockGap":"var:preset|spacing|10"}},"fontSize":"small"} -->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Newsletter', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'RSS feed', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'Mastodon', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- wp:navigation-link {"label":"<?php esc_html_e( 'GitHub', 'rustfolio-one' ); ?>","url":"#"} /-->
				<!-- /wp:navigation -->
		</div>
		<!-- /wp:column -->
	</div>
	<!-- /wp:columns -->
	<!-- wp:separator {"align":"wide","style":{"spacing":{"margin":{"top":"var:preset|spacing|50","bottom":"var:preset|spacing|30"}}}} -->
	<hr class="wp-block-separator alignwide has-alpha-channel-opacity" style="margin-top:var(--wp--preset--spacing--50);margin-bottom:var(--wp--preset--spacing--30)"/>
	<!-- /wp:separator -->
	<!-- wp:group {"align":"wide","style":{"spacing":{"blockGap":"var:preset|spacing|20"}},"layout":{"type":"flex","flexWrap":"wrap","justifyContent":"space-between"}} -->
	<div class="wp-block-group alignwide">
		<!-- wp:paragraph {"fontSize":"x-small","fontFamily":"fira-code"} -->
		<p class="has-fira-code-font-family has-x-small-font-size"><?php esc_html_e( 'RustFolio One', 'rustfolio-one' ); ?></p>
		<!-- /wp:paragraph -->
		<!-- wp:paragraph {"fontSize":"x-small","fontFamily":"fira-code"} -->
		<p class="has-fira-code-font-family has-x-small-font-size"><?php esc_html_e( 'Proudly powered by RustFolio', 'rustfolio-one' ); ?></p>
		<!-- /wp:paragraph -->
	</div>
	<!-- /wp:group -->
</div>
<!-- /wp:group -->
