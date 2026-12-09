<?php
require_once __DIR__ . '/prepend.php';
// Router for `php -S`: existing files (and directories with an index.php) are served as
// is; every other path goes through index.php like Apache's WordPress .htaccess
// (needed for pretty permalinks such as /wp-sitemap.xml or /feed/).
$rf_path = rawurldecode( (string) parse_url( $_SERVER['REQUEST_URI'], PHP_URL_PATH ) );
$rf_file = $_SERVER['DOCUMENT_ROOT'] . $rf_path;
if ( '/' !== $rf_path && is_file( $rf_file ) && ! str_ends_with( $rf_file, '.php' ) ) {
	return false; // Static file.
}
if ( '/' !== $rf_path && str_ends_with( $rf_file, '.php' ) && is_file( $rf_file ) ) {
	// A PHP entry script: run it here so the prepend above applies.
	$_SERVER['SCRIPT_NAME']     = $rf_path;
	$_SERVER['PHP_SELF']        = $rf_path;
	$_SERVER['SCRIPT_FILENAME'] = $rf_file;
	chdir( dirname( $rf_file ) );
	require $rf_file;
	return true;
}
$_SERVER['SCRIPT_NAME']     = '/index.php';
$_SERVER['PHP_SELF']        = '/index.php';
$_SERVER['SCRIPT_FILENAME'] = $_SERVER['DOCUMENT_ROOT'] . '/index.php';
chdir( $_SERVER['DOCUMENT_ROOT'] );
require $_SERVER['DOCUMENT_ROOT'] . '/index.php';
