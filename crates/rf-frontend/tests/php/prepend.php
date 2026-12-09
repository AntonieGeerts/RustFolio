<?php
// Test-only prepend for the reference PHP server (rf-frontend tests).
// RF_MASK_BLOCKS (comma-separated block names): render those blocks as '' through
// `pre_render_block` (the dynamic blocks RustFolio does not render yet, so that the page shell
// can be compared byte for byte), and undo the file-level hooks of their block-library files.
$rf_mask = getenv( 'RF_MASK_BLOCKS' );
if ( $rf_mask ) {
	$GLOBALS['__rf_mask'] = array_flip( explode( ',', $rf_mask ) );
	$GLOBALS['wp_filter']['pre_render_block'][100][] = array(
		'function'      => function ( $pre, $parsed ) {
			return isset( $GLOBALS['__rf_mask'][ $parsed['blockName'] ?? '' ] ) ? '' : $pre;
		},
		'accepted_args' => 2,
	);
	$GLOBALS['wp_filter']['plugins_loaded'][10][] = array(
		'function'      => function () {
			$m = $GLOBALS['__rf_mask'];
			if ( isset( $m['core/site-logo'] ) ) {
				remove_filter( 'theme_mod_custom_logo', '_override_custom_logo_theme_mod' );
			}
			if ( isset( $m['core/comments'] ) ) {
				remove_filter( 'comment_form_defaults', 'comments_block_form_defaults' );
			}
		},
		'accepted_args' => 0,
	);
}
// `?rf_test_comments=MODE`: print comment-template.php output instead of the page
// (template_redirect@1000), mirrored by the Rust test app (tests/common/mod.rs).
if ( isset( $_GET['rf_test_comments'] ) ) {
	$GLOBALS['wp_filter']['template_redirect'][1000][] = array(
		'function'      => function () {
			$mode = $_GET['rf_test_comments'];
			echo "<!--rf-test-comments-->\n";
			if ( 'tags' === $mode ) {
				echo get_comments_number_text() . '|' . get_comments_number_text( 'none', 'one', '% replies' ) . '|';
				echo get_comments_link() . '|' . get_post_reply_link() . '|' . get_comment_id_fields() . '|';
				echo get_cancel_comment_reply_link() . '|';
				comment_form_title();
				exit;
			}
			comments_template();
			if ( 'xhtml' === $mode ) {
				echo wp_list_comments( array( 'format' => 'xhtml', 'style' => 'div', 'short_ping' => true, 'echo' => false ) );
				echo wp_list_comments( array( 'style' => 'ol', 'max_depth' => 2, 'reverse_top_level' => true, 'per_page' => 3, 'page' => 2, 'echo' => false ) );
				comment_form( array( 'format' => 'xhtml' ) );
			}
			exit;
		},
		'accepted_args' => 0,
	);
}
// `?rf_test_hooks=tag1,tag2`: print `tag priority callback` lines of the request's hooks at
// template_redirect@1000 (tests/hook_order.rs).
if ( isset( $_GET['rf_test_hooks'] ) ) {
	$GLOBALS['wp_filter']['template_redirect'][1000][] = array(
		'function'      => function () {
			foreach ( explode( ',', $_GET['rf_test_hooks'] ) as $t ) {
				if ( ! isset( $GLOBALS['wp_filter'][ $t ] ) ) {
					continue;
				}
				foreach ( $GLOBALS['wp_filter'][ $t ]->callbacks as $p => $cbs ) {
					foreach ( $cbs as $cb ) {
						$f = $cb['function'];
						if ( is_array( $f ) ) {
							$f = ( is_object( $f[0] ) ? get_class( $f[0] ) : $f[0] ) . '::' . $f[1];
						} elseif ( $f instanceof Closure ) {
							$f = 'closure';
						}
						echo "$t $p $f\n";
					}
				}
			}
			exit;
		},
		'accepted_args' => 0,
	);
}
// `?rf_no_themes=1`: `wp_using_themes` → false (template-loader.php without themes).
if ( isset( $_GET['rf_no_themes'] ) ) {
	$GLOBALS['wp_filter']['wp_using_themes'][10][] = array(
		'function'      => '__return_false',
		'accepted_args' => 1,
	);
}
