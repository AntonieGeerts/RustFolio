<?php
// Dump block_core_social_link_services() with msgids (no WordPress needed).
function _x( $t, $c ) { return $t; }
function apply_filters( $h, $v ) { return $v; }
$src = file_get_contents( '/var/www/wprust/wordpress/wp-includes/blocks/social-link.php' );
$start = strpos( $src, 'function block_core_social_link_services' );
$end = strpos( $src, "\n}\n", $start );
eval( substr( $src, $start, $end - $start + 3 ) );
$s = block_core_social_link_services();
$out = "//! Generated from wp-includes/blocks/social-link.php (`block_core_social_link_services()`).\n//! Do not edit: regenerate with `php tools/gen_social.php src/social_services.rs`.\n\n/// (service slug, name msgid for `_x( ..., 'social link block variation name' )`, SVG icon).\npub static SERVICES: &[(&str, &str, &str)] = &[\n";
foreach ( $s as $k => $v ) {
	$out .= sprintf( "    (%s, %s, %s),\n", json_encode( $k ), json_encode( $v['name'], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE ), json_encode( $v['icon'], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE ) );
}
$out .= "];\n";
file_put_contents( $argv[1], $out );
echo count( $s ), "\n";
