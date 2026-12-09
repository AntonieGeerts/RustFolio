<?php
/**
 * Title: Feature with code window
 * Slug: rustfolio-one/features-code
 * Categories: featured, about
 * Keywords: code, developer, terminal, features, checklist
 * Viewport width: 1400
 * Description: Headline, intro and checklist next to a code snippet framed as a browser window.
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

?>
<!-- wp:group {"align":"full","style":{"spacing":{"padding":{"top":"var:preset|spacing|60","bottom":"var:preset|spacing|60"},"margin":{"top":"0","bottom":"0"}}},"layout":{"type":"constrained"}} -->
<div class="wp-block-group alignfull" style="margin-top:0;margin-bottom:0;padding-top:var(--wp--preset--spacing--60);padding-bottom:var(--wp--preset--spacing--60)">
<!-- wp:columns {"align":"wide","verticalAlignment":"center","style":{"spacing":{"blockGap":{"top":"var:preset|spacing|60","left":"var:preset|spacing|60"}}}} -->
<div class="wp-block-columns alignwide are-vertically-aligned-center">
<!-- wp:column {"verticalAlignment":"center","width":"46%"} -->
<div class="wp-block-column is-vertically-aligned-center" style="flex-basis:46%">
<!-- wp:paragraph {"className":"is-style-kicker"} -->
<p class="is-style-kicker"><?php esc_html_e( 'Under the hood', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:heading {"fontSize":"xx-large"} -->
<h2 class="wp-block-heading has-xx-large-font-size"><?php esc_html_e( 'The same content, minus the waiting.', 'rustfolio-one' ); ?></h2>
<!-- /wp:heading -->
<!-- wp:paragraph {"className":"is-style-lead"} -->
<p class="is-style-lead"><?php esc_html_e( 'Your posts, pages and settings stay exactly where they are. What changes is how quickly they reach your readers.', 'rustfolio-one' ); ?></p>
<!-- /wp:paragraph -->
<!-- wp:list {"className":"is-style-checklist"} -->
<ul class="wp-block-list is-style-checklist"><!-- wp:list-item -->
<li><?php esc_html_e( 'Works with the database you already have', 'rustfolio-one' ); ?></li>
<!-- /wp:list-item -->
<!-- wp:list-item -->
<li><?php esc_html_e( 'Same links, same feeds, same editor', 'rustfolio-one' ); ?></li>
<!-- /wp:list-item -->
<!-- wp:list-item -->
<li><?php esc_html_e( 'Compiled for speed and memory safety', 'rustfolio-one' ); ?></li>
<!-- /wp:list-item --></ul>
<!-- /wp:list -->
</div>
<!-- /wp:column -->
<!-- wp:column {"verticalAlignment":"center","width":"54%"} -->
<div class="wp-block-column is-vertically-aligned-center" style="flex-basis:54%">
<!-- wp:group {"className":"is-style-window","style":{"spacing":{"padding":{"top":"0","bottom":"0","left":"0","right":"0"},"blockGap":"0"}},"layout":{"type":"default"}} -->
<div class="wp-block-group is-style-window" style="padding-top:0;padding-right:0;padding-bottom:0;padding-left:0"><!-- wp:code {"style":{"border":{"radius":{"topLeft":"0px","topRight":"0px","bottomLeft":"12px","bottomRight":"12px"}},"spacing":{"margin":{"top":"0","bottom":"0"}}}} -->
<pre class="wp-block-code" style="border-top-left-radius:0px;border-top-right-radius:0px;border-bottom-left-radius:12px;border-bottom-right-radius:12px;margin-top:0;margin-bottom:0"><code>$ rustfolio serve
  ✓ theme        rustfolio-one
  ✓ templates    10 loaded
  ✓ patterns     38 registered
  → listening on http://127.0.0.1:8090
  → first byte in 0.7 ms</code></pre>
<!-- /wp:code --></div>
<!-- /wp:group -->
</div>
<!-- /wp:column -->
</div>
<!-- /wp:columns -->
</div>
<!-- /wp:group -->
