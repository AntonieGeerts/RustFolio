<?php
/**
 * Title: RF Hero
 * Slug: rfchild/hero
 * Categories: banner, featured, rf-custom
 * Keywords: hero, intro
 * Block Types: core/cover
 * Post Types: page, wp_template
 * Viewport Width: 1200
 * Description: A hero section.
 */
?>
<!-- wp:heading -->
<h2 class="wp-block-heading"><?php esc_html_e( 'Welcome', 'rfchild' ); ?></h2>
<!-- /wp:heading -->
<!-- wp:image -->
<figure class="wp-block-image"><img src="<?php echo esc_url( get_stylesheet_directory_uri() ); ?>/a.png" alt="<?php echo esc_attr__( 'A "quoted" image', 'rfchild' ); ?>"/></figure>
<!-- /wp:image -->
<!-- wp:paragraph -->
<p><?php echo sprintf( esc_html__( 'Parent at %s', 'rfchild' ), esc_url( get_template_directory_uri() ) ); ?></p>
<!-- /wp:paragraph -->
