<?php
// Differential test runner for rf-blocklib-content: loads the reference WordPress
// (/var/www/wprust/reference/wp-eval, database from RF_WP_DB) as a front-end request and
// renders block markup.
// Input (stdin JSON): {mode: "eval"|"render", code, uri, user, prelude, cases: [markup...]}
// Output (stdout): JSON {out} (eval) or {cases: [html...], footer} (render).
$in  = json_decode( stream_get_contents( STDIN ), true );
$uri = $in['uri'] ?? '/';
$_SERVER['HTTP_HOST']       = '127.0.0.1:8081';
$_SERVER['SERVER_NAME']     = '127.0.0.1';
$_SERVER['SERVER_PORT']     = '8081';
$_SERVER['REQUEST_METHOD']  = 'GET';
$_SERVER['REQUEST_URI']     = $uri;
$_SERVER['PHP_SELF']        = '/index.php';
$_SERVER['SCRIPT_NAME']     = '/index.php';
$_SERVER['SCRIPT_FILENAME'] = '/var/www/wprust/reference/wp-eval/index.php';
$_SERVER['REMOTE_ADDR']     = '127.0.0.1';
$_SERVER['HTTP_USER_AGENT'] = 'Mozilla/5.0 (X11; Linux x86_64) RustFolioTest';
$qs                         = (string) parse_url( $uri, PHP_URL_QUERY );
$_SERVER['QUERY_STRING']    = $qs;
parse_str( $qs, $_GET );
$_POST    = array();
$_COOKIE  = $in['cookies'] ?? array();
$_REQUEST = $_GET;
define( 'WP_USE_THEMES', false );
require '/var/www/wprust/reference/wp-eval/wp-load.php';
if ( ! empty( $in['user'] ) ) {
	wp_set_current_user( (int) $in['user'] );
}
if ( 'eval' === ( $in['mode'] ?? 'render' ) ) {
	ob_start();
	eval( $in['code'] );
	$out = ob_get_clean();
	echo "\n@@JSON@@" . json_encode( array( 'out' => $out ) );
	return;
}
wp();
if ( have_posts() ) {
	the_post();
}
if ( ! empty( $in['prelude'] ) ) {
	eval( $in['prelude'] );
}
$cases = array();
foreach ( $in['cases'] as $c ) {
	$cases[] = do_blocks( $c );
}
$footer = '';
if ( has_action( 'wp_footer', 'block_core_image_print_lightbox_overlay' ) ) {
	ob_start();
	block_core_image_print_lightbox_overlay();
	$footer = ob_get_clean();
}
$state = wp_interactivity()->state( 'core/tabs' );
echo "\n@@JSON@@" . json_encode( array( 'cases' => $cases, 'footer' => $footer, 'tabs_state' => $state ) );
