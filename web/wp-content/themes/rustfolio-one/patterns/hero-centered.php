<?php
/**
 * Title: Centered hero
 * Slug: rustfolio-one/hero-centered
 * Categories: banner, featured
 * Keywords: hero, centered, landing, gradient
 * Viewport width: 1400
 * Description: Centered headline with buttons on a soft peach gradient, followed by a wide illustration.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"align":"full","style":{"spacing":{"padding":{"top":"var:preset|spacing|70","bottom":"var:preset|spacing|60"},"margin":{"top":"0","bottom":"0"}}},"gradient":"peach-haze","layout":{"type":"constrained","contentSize":"860px"}} -->
<div class="wp-block-group alignfull has-peach-haze-gradient-background has-background" style="margin-top:0;margin-bottom:0;padding-top:var(--wp--preset--spacing--70);padding-bottom:var(--wp--preset--spacing--60)">
<!-- wp:paragraph {"align":"center","className":"is-style-kicker"} -->
<p class="has-text-align-center is-style-kicker"><?php esc_html_e( 'Hello there', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:heading {"level":1,"textAlign":"center","className":"is-style-display"} -->
<h1 class="wp-block-heading has-text-align-center is-style-display"><?php esc_html_e( 'Well-forged websites, warm by design.', 'rustfolio-one' ); ?></h1>
<!-- /wp:heading -->
<!-- wp:paragraph {"align":"center","className":"is-style-lead"} -->
<p class="has-text-align-center is-style-lead"><?php esc_html_e( 'A clean canvas for writers, makers and small studios. Pick a pattern, add your words, and let the details take care of themselves.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:spacer {"height":"var:preset|spacing|20"} -->
<div style="height:var(--wp--preset--spacing--20)" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->
<!-- wp:buttons {"layout":{"type":"flex","justifyContent":"center"}} -->
<div class="wp-block-buttons"><!-- wp:button -->
<div class="wp-block-button"><a class="wp-block-button__link wp-element-button" href="#"><?php esc_html_e( 'Get started', 'rustfolio-one' ); ?></a></div>
<!-- /wp:button -->
<!-- wp:button {"className":"is-style-outline"} -->
<div class="wp-block-button is-style-outline"><a class="wp-block-button__link wp-element-button" href="#"><?php esc_html_e( 'Browse patterns', 'rustfolio-one' ); ?></a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->
<!-- wp:spacer {"height":"var:preset|spacing|50"} -->
<div style="height:var(--wp--preset--spacing--50)" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->
<!-- wp:image {"aspectRatio":"21/9","scale":"cover","sizeSlug":"full","linkDestination":"none","align":"wide"} -->
<figure class="wp-block-image alignwide size-full"><img src="<?php echo esc_url( get_template_directory_uri() ); ?>/assets/images/portfolio-4.webp" alt="<?php esc_attr_e( 'Abstract sunset over layered rust-colored mountains.', 'rustfolio-one' ); ?>" style="aspect-ratio:21/9;object-fit:cover"/></figure>
<!-- /wp:image -->
</div>
<!-- /wp:group -->
