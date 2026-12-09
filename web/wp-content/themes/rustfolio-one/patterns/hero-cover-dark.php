<?php
/**
 * Title: Dark cover hero
 * Slug: rustfolio-one/hero-cover-dark
 * Categories: banner, featured
 * Keywords: hero, cover, dark, background image
 * Viewport width: 1400
 * Description: Full-width dark cover with a glowing forge background, a large headline and a call to action.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:cover {"url":"<?php echo esc_url( get_template_directory_uri() ); ?>/assets/images/forge-glow.webp","dimRatio":30,"customOverlayColor":"#16181B","isUserOverlayColor":true,"minHeight":640,"minHeightUnit":"px","contentPosition":"bottom left","isDark":true,"align":"full","style":{"spacing":{"padding":{"top":"var:preset|spacing|70","bottom":"var:preset|spacing|70","left":"var:preset|spacing|50","right":"var:preset|spacing|50"},"margin":{"top":"0","bottom":"0"}}},"layout":{"type":"constrained"}} -->
<div class="wp-block-cover alignfull has-custom-content-position is-position-bottom-left" style="margin-top:0;margin-bottom:0;padding-top:var(--wp--preset--spacing--70);padding-right:var(--wp--preset--spacing--50);padding-bottom:var(--wp--preset--spacing--70);padding-left:var(--wp--preset--spacing--50);min-height:640px"><span aria-hidden="true" class="wp-block-cover__background has-background-dim-30 has-background-dim" style="background-color:#16181B"></span><img class="wp-block-cover__image-background" alt="" src="<?php echo esc_url( get_template_directory_uri() ); ?>/assets/images/forge-glow.webp" data-object-fit="cover"/><div class="wp-block-cover__inner-container">
<!-- wp:group {"align":"wide","style":{"spacing":{"blockGap":"var:preset|spacing|30"}},"layout":{"type":"constrained","contentSize":"820px","justifyContent":"left"}} -->
<div class="wp-block-group alignwide">
<!-- wp:paragraph {"className":"is-style-kicker","style":{"color":{"text":"#F08A3C"}}} -->
<p class="is-style-kicker has-text-color" style="color:#F08A3C"><?php esc_html_e( 'Forged in Rust', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:heading {"level":1,"className":"is-style-display","style":{"color":{"text":"#FBF8F5"}}} -->
<h1 class="wp-block-heading is-style-display has-text-color" style="color:#FBF8F5"><?php esc_html_e( 'Pages that arrive before you finish clicking.', 'rustfolio-one' ); ?></h1>
<!-- /wp:heading -->
<!-- wp:paragraph {"style":{"color":{"text":"#F4EEE8"}},"fontSize":"large"} -->
<p class="has-text-color has-large-font-size" style="color:#F4EEE8"><?php esc_html_e( 'Every template is rendered ahead of time and served by a compiled core, so your readers spend their time reading, not waiting.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:spacer {"height":"var:preset|spacing|10"} -->
<div style="height:var(--wp--preset--spacing--10)" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->
<!-- wp:buttons -->
<div class="wp-block-buttons"><!-- wp:button {"style":{"color":{"background":"#F08A3C","text":"#16181B"}}} -->
<div class="wp-block-button"><a class="wp-block-button__link has-text-color has-background wp-element-button" href="#" style="color:#16181B;background-color:#F08A3C"><?php esc_html_e( 'Take a look', 'rustfolio-one' ); ?></a></div>
<!-- /wp:button --></div>
<!-- /wp:buttons -->
</div>
<!-- /wp:group -->
</div></div>
<!-- /wp:cover -->
