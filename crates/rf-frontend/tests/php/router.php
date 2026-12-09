<?php
/**
 * Router for `php -S` that emulates Apache + WordPress' .htaccess (or nginx
 * `try_files $uri $uri/ /index.php?$args`):
 *  - existing files (static or .php) are served/executed as-is;
 *  - existing directories without a trailing slash get a 301 to the slashed URL (mod_dir);
 *  - existing directories with an index.php run it;
 *  - everything else goes to the front controller /index.php (pretty permalinks,
 *    wp-sitemap.xml, robots.txt, favicon.ico, missing uploads ...).
 */
$root = rtrim( $_SERVER['DOCUMENT_ROOT'], '/' );
// rf-frontend tests: block masking (an auto_prepend_file only runs for a worker's first request).
require __DIR__ . '/prepend.php';
$uri  = $_SERVER['REQUEST_URI'];
$path = rawurldecode( (string) parse_url( $uri, PHP_URL_PATH ) );
if ( '' === $path ) {
	$path = '/';
}
if ( str_contains( $path, "\0" ) || preg_match( '#(^|/)\.\.(/|$)#', $path ) ) {
	http_response_code( 400 );
	return true;
}
$full = $root . $path;
if ( is_dir( $full ) ) {
	if ( ! str_ends_with( $path, '/' ) ) {
		$qs = parse_url( $uri, PHP_URL_QUERY );
		header( 'Location: http://' . $_SERVER['HTTP_HOST'] . parse_url( $uri, PHP_URL_PATH ) . '/' . ( null !== $qs ? '?' . $qs : '' ), true, 301 );
		return true;
	}
	if ( is_file( $full . 'index.php' ) ) {
		return false;
	}
} elseif ( is_file( $full ) ) {
	return false;
}
// Front controller.
$_SERVER['SCRIPT_NAME']     = '/index.php';
$_SERVER['PHP_SELF']        = '/index.php';
$_SERVER['SCRIPT_FILENAME'] = $root . '/index.php';
chdir( $root );
require $root . '/index.php';
