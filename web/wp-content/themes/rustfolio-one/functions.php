<?php
/**
 * RustFolio One functions and definitions.
 *
 * This file only registers the theme's custom pattern category for PHP
 * WordPress. Nothing in the theme depends on it: RustFolio does not execute
 * PHP and registers the same category natively (see README.md).
 *
 * @package RustFolio_One
 * @since RustFolio One 1.0
 */

if ( ! function_exists( 'rustfolio_one_pattern_categories' ) ) :
	/**
	 * Registers the "Pages" pattern category (full-page layouts).
	 *
	 * @since RustFolio One 1.0
	 *
	 * @return void
	 */
	function rustfolio_one_pattern_categories() {
		register_block_pattern_category(
			'rustfolio-one_page',
			array(
				'label'       => __( 'Pages', 'rustfolio-one' ),
				'description' => __( 'Full page layouts for landing pages, portfolios and more.', 'rustfolio-one' ),
			)
		);
	}
endif;
add_action( 'init', 'rustfolio_one_pattern_categories' );
