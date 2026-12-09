<?php
// Differential test runner for rf-widgets: loads the reference WordPress
// (/var/www/wprust/reference/wp-eval, database from RF_WP_DB — a test copy of wp_ref) as a
// request for `uri` and runs PHP snippets, capturing their output.
// Input (stdin JSON): {mode: "eval"|"cases", code, uri, user, wp, admin, prelude, cases: [php code...]}
// Output (stdout): "\n@@JSON@@" + JSON {out} (eval) or {cases: [output...]} (cases).
$in  = json_decode( stream_get_contents( STDIN ), true );
$uri = $in['uri'] ?? '/';
$_SERVER['HTTP_HOST']       = '127.0.0.1:8081';
$_SERVER['SERVER_NAME']     = '127.0.0.1';
$_SERVER['SERVER_PORT']     = '8081';
$_SERVER['REQUEST_METHOD']  = 'GET';
$_SERVER['REQUEST_URI']     = $uri;
$script                     = empty( $in['admin'] ) ? '/index.php' : '/wp-admin/widgets.php';
$_SERVER['PHP_SELF']        = $script;
$_SERVER['SCRIPT_NAME']     = $script;
$_SERVER['SCRIPT_FILENAME'] = '/var/www/wprust/reference/wp-eval' . $script;
$_SERVER['REMOTE_ADDR']     = '127.0.0.1';
$_SERVER['HTTP_USER_AGENT'] = 'Mozilla/5.0 (X11; Linux x86_64) RustFolioTest';
$qs                         = (string) parse_url( $uri, PHP_URL_QUERY );
$_SERVER['QUERY_STRING']    = $qs;
parse_str( $qs, $_GET );
$_POST    = array();
$_COOKIE  = array();
$_REQUEST = $_GET;
define( 'WP_USE_THEMES', false );
if ( ! empty( $in['admin'] ) ) {
	// is_admin() requests (wp-admin/widgets.php) without running admin.php itself.
	define( 'WP_ADMIN', true );
}
require '/var/www/wprust/reference/wp-eval/wp-load.php';
if ( ! empty( $in['user'] ) ) {
	wp_set_current_user( (int) $in['user'] );
}
if ( 'eval' === ( $in['mode'] ?? 'cases' ) ) {
	ob_start();
	eval( $in['code'] );
	$out = ob_get_clean();
	echo "\n@@JSON@@" . json_encode( array( 'out' => $out ) );
	return;
}
if ( ! empty( $in['wp'] ) ) {
	wp();
	if ( have_posts() ) {
		the_post();
	}
}
if ( ! empty( $in['prelude'] ) ) {
	eval( $in['prelude'] );
}
$cases = array();
foreach ( $in['cases'] as $c ) {
	ob_start();
	eval( $c );
	$cases[] = ob_get_clean();
}
echo "\n@@JSON@@" . json_encode( array( 'cases' => $cases ) );
