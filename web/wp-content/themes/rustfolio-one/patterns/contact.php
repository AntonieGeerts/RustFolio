<?php
/**
 * Title: Contact details with map
 * Slug: rustfolio-one/contact
 * Categories: contact
 * Keywords: contact, address, map, email, phone
 * Viewport width: 1400
 * Description: Contact details (email, phone, address, hours) next to an illustrated map.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"align":"full","style":{"spacing":{"padding":{"top":"var:preset|spacing|60","bottom":"var:preset|spacing|60"},"margin":{"top":"0","bottom":"0"}}},"layout":{"type":"constrained"}} -->
<div class="wp-block-group alignfull" style="margin-top:0;margin-bottom:0;padding-top:var(--wp--preset--spacing--60);padding-bottom:var(--wp--preset--spacing--60)">
<!-- wp:columns {"align":"wide","verticalAlignment":"center","style":{"spacing":{"blockGap":{"top":"var:preset|spacing|60","left":"var:preset|spacing|60"}}}} -->
<div class="wp-block-columns alignwide are-vertically-aligned-center">
<!-- wp:column {"verticalAlignment":"center","width":"45%"} -->
<div class="wp-block-column is-vertically-aligned-center" style="flex-basis:45%">
<!-- wp:paragraph {"className":"is-style-kicker"} -->
<p class="is-style-kicker"><?php esc_html_e( 'Contact', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:heading {"fontSize":"xx-large"} -->
<h2 class="wp-block-heading has-xx-large-font-size"><?php esc_html_e( 'Come say hello.', 'rustfolio-one' ); ?></h2>
<!-- /wp:heading -->
<!-- wp:paragraph {"className":"is-style-lead"} -->
<p class="is-style-lead"><?php esc_html_e( 'Drop by the studio, write us a line or call during office hours. We love hearing about new ideas.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:spacer {"height":"var:preset|spacing|20"} -->
<div style="height:var(--wp--preset--spacing--20)" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->
<!-- wp:paragraph {"textColor":"accent-1","fontSize":"x-small","fontFamily":"fira-code"} -->
<p class="has-accent-1-color has-text-color has-fira-code-font-family has-x-small-font-size"><?php esc_html_e( 'Email', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:paragraph {"fontSize":"large","style":{"spacing":{"margin":{"top":"0.25rem"}}}} -->
<p class="has-large-font-size" style="margin-top:0.25rem"><a href="mailto:hello@example.com">hello@example.com</a></p>
<!-- /wp:paragraph -->
<!-- wp:spacer {"height":"var:preset|spacing|10"} -->
<div style="height:var(--wp--preset--spacing--10)" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->
<!-- wp:paragraph {"textColor":"accent-1","fontSize":"x-small","fontFamily":"fira-code"} -->
<p class="has-accent-1-color has-text-color has-fira-code-font-family has-x-small-font-size"><?php esc_html_e( 'Phone', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:paragraph {"fontSize":"large","style":{"spacing":{"margin":{"top":"0.25rem"}}}} -->
<p class="has-large-font-size" style="margin-top:0.25rem"><a href="tel:+15550134">+1 555 0134</a></p>
<!-- /wp:paragraph -->
<!-- wp:spacer {"height":"var:preset|spacing|10"} -->
<div style="height:var(--wp--preset--spacing--10)" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->
<!-- wp:paragraph {"textColor":"accent-1","fontSize":"x-small","fontFamily":"fira-code"} -->
<p class="has-accent-1-color has-text-color has-fira-code-font-family has-x-small-font-size"><?php esc_html_e( 'Studio', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:paragraph {"fontSize":"large","style":{"spacing":{"margin":{"top":"0.25rem"}}}} -->
<p class="has-large-font-size" style="margin-top:0.25rem"><?php echo wp_kses_post( __( '12 Foundry Lane<br>Riverside, 40112', 'rustfolio-one' ) ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:spacer {"height":"var:preset|spacing|10"} -->
<div style="height:var(--wp--preset--spacing--10)" aria-hidden="true" class="wp-block-spacer"></div>
<!-- /wp:spacer -->
<!-- wp:paragraph {"textColor":"accent-1","fontSize":"x-small","fontFamily":"fira-code"} -->
<p class="has-accent-1-color has-text-color has-fira-code-font-family has-x-small-font-size"><?php esc_html_e( 'Hours', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:paragraph {"fontSize":"large","style":{"spacing":{"margin":{"top":"0.25rem"}}}} -->
<p class="has-large-font-size" style="margin-top:0.25rem"><?php esc_html_e( 'Monday to Friday, 9:00 to 17:30', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
</div>
<!-- /wp:column -->
<!-- wp:column {"verticalAlignment":"center","width":"55%"} -->
<div class="wp-block-column is-vertically-aligned-center" style="flex-basis:55%">
<!-- wp:image {"aspectRatio":"4/3","scale":"cover","sizeSlug":"full","linkDestination":"none"} -->
<figure class="wp-block-image size-full"><img src="<?php echo esc_url( get_template_directory_uri() ); ?>/assets/images/contact-map.webp" alt="<?php esc_attr_e( 'Stylised map with a route leading to a pin that marks the studio.', 'rustfolio-one' ); ?>" style="aspect-ratio:4/3;object-fit:cover"/></figure>
<!-- /wp:image -->
</div>
<!-- /wp:column -->
</div>
<!-- /wp:columns -->
</div>
<!-- /wp:group -->
