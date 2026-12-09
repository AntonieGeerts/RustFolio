<?php
/**
 * Title: Frequently asked questions
 * Slug: rustfolio-one/faq
 * Categories: text, about
 * Keywords: faq, questions, answers, details, accordion
 * Viewport width: 1400
 * Description: Heading and intro next to a list of expandable questions and answers.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"align":"full","style":{"spacing":{"padding":{"top":"var:preset|spacing|60","bottom":"var:preset|spacing|60"},"margin":{"top":"0","bottom":"0"}}},"layout":{"type":"constrained"}} -->
<div class="wp-block-group alignfull" style="margin-top:0;margin-bottom:0;padding-top:var(--wp--preset--spacing--60);padding-bottom:var(--wp--preset--spacing--60)">
<!-- wp:columns {"align":"wide","style":{"spacing":{"blockGap":{"top":"var:preset|spacing|60","left":"var:preset|spacing|60"}}}} -->
<div class="wp-block-columns alignwide">
<!-- wp:column {"width":"36%"} -->
<div class="wp-block-column" style="flex-basis:36%">
<!-- wp:paragraph {"className":"is-style-kicker"} -->
<p class="is-style-kicker"><?php esc_html_e( 'FAQ', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:heading {"fontSize":"xx-large"} -->
<h2 class="wp-block-heading has-xx-large-font-size"><?php esc_html_e( 'Questions, answered.', 'rustfolio-one' ); ?></h2>
<!-- /wp:heading -->
<!-- wp:paragraph {"textColor":"contrast-2"} -->
<p class="has-contrast-2-color has-text-color"><?php echo wp_kses_post( __( 'Can’t find what you are looking for? <a href="#">Send us a note</a> and we will get back to you.', 'rustfolio-one' ) ); ?></p>
<!-- /wp:paragraph -->
</div>
<!-- /wp:column -->
<!-- wp:column {"width":"64%"} -->
<div class="wp-block-column" style="flex-basis:64%">
<!-- wp:details -->
<details class="wp-block-details"><summary><?php esc_html_e( 'How long does a typical project take?', 'rustfolio-one' ); ?></summary><!-- wp:paragraph {"placeholder":"<?php esc_attr_e( 'Type / to add a hidden block', 'rustfolio-one' ); ?>"} -->
<p><?php esc_html_e( 'Most sites launch within three to six weeks, depending on how much content is ready when we start.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph --></details>
<!-- /wp:details -->
<!-- wp:details -->
<details class="wp-block-details"><summary><?php esc_html_e( 'Can I edit the site myself afterwards?', 'rustfolio-one' ); ?></summary><!-- wp:paragraph {"placeholder":"<?php esc_attr_e( 'Type / to add a hidden block', 'rustfolio-one' ); ?>"} -->
<p><?php esc_html_e( 'Yes. Everything is built with blocks and patterns, so you can change text, images and layouts without touching code.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph --></details>
<!-- /wp:details -->
<!-- wp:details -->
<details class="wp-block-details"><summary><?php esc_html_e( 'Do you migrate existing content?', 'rustfolio-one' ); ?></summary><!-- wp:paragraph {"placeholder":"<?php esc_attr_e( 'Type / to add a hidden block', 'rustfolio-one' ); ?>"} -->
<p><?php esc_html_e( 'We move posts, pages, images and comments from your current site and keep your links working.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph --></details>
<!-- /wp:details -->
<!-- wp:details -->
<details class="wp-block-details"><summary><?php esc_html_e( 'What about accessibility?', 'rustfolio-one' ); ?></summary><!-- wp:paragraph {"placeholder":"<?php esc_attr_e( 'Type / to add a hidden block', 'rustfolio-one' ); ?>"} -->
<p><?php esc_html_e( 'Every pattern is checked for color contrast, keyboard navigation and screen reader labels before it ships.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph --></details>
<!-- /wp:details -->
<!-- wp:details -->
<details class="wp-block-details"><summary><?php esc_html_e( 'Is there a contract or minimum term?', 'rustfolio-one' ); ?></summary><!-- wp:paragraph {"placeholder":"<?php esc_attr_e( 'Type / to add a hidden block', 'rustfolio-one' ); ?>"} -->
<p><?php esc_html_e( 'No long contracts. Plans are monthly and you can cancel at any time.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph --></details>
<!-- /wp:details -->
</div>
<!-- /wp:column -->
</div>
<!-- /wp:columns -->
</div>
<!-- /wp:group -->
