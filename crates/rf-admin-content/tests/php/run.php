<?php
// Differential test runner: executes one wp-admin entry script of the reference WordPress
// (/var/www/wprust/reference/wp-eval, database from RF_WP_DB) as if it were a web request.
// Input: JSON on stdin {script, method, get, post, cookies, host, uri}
// Output: JSON on stdout {status, headers, redirect, body}
$in = json_decode( stream_get_contents( STDIN ), true );
$script = $in['script'];
$host = $in['host'] ?? '127.0.0.1:8081';
$_SERVER['HTTP_HOST'] = $host;
$_SERVER['SERVER_NAME'] = '127.0.0.1';
$_SERVER['SERVER_PORT'] = '8081';
$_SERVER['REQUEST_METHOD'] = $in['method'] ?? 'GET';
$qs = $in['query'] ?? '';
$_SERVER['QUERY_STRING'] = $qs;
$_SERVER['REQUEST_URI'] = '/' . $script . ( '' !== $qs ? '?' . $qs : '' );
$_SERVER['PHP_SELF'] = '/' . $script;
$_SERVER['SCRIPT_NAME'] = '/' . $script;
$_SERVER['SCRIPT_FILENAME'] = '/var/www/wprust/reference/wp-eval/' . $script;
$_SERVER['REMOTE_ADDR'] = '127.0.0.1';
$_SERVER['HTTP_USER_AGENT'] = $in['ua'] ?? 'Mozilla/5.0 (X11; Linux x86_64) RustFolioTest';
if ( ! empty( $in['referer'] ) ) {
	$_SERVER['HTTP_REFERER'] = $in['referer'];
}
foreach ( ( $in['headers'] ?? array() ) as $k => $v ) {
	$_SERVER[ 'HTTP_' . strtoupper( str_replace( '-', '_', $k ) ) ] = $v;
}
parse_str( $qs, $_GET );
$_POST = array();
if ( isset( $in['post'] ) && '' !== $in['post'] ) {
	parse_str( $in['post'], $_POST );
	$_SERVER['CONTENT_TYPE'] = 'application/x-www-form-urlencoded';
}
$_COOKIE = $in['cookies'] ?? array();
$_REQUEST = array_merge( $_GET, $_POST );
// wp_magic_quotes() adds slashes to these at load; that matches a real request.
$GLOBALS['__rf_redirect'] = null;
$GLOBALS['wp_filter'] = array(
	'wp_redirect' => array(
		PHP_INT_MAX => array(
			array(
				'function'      => function ( $loc, $status = 302 ) {
					$GLOBALS['__rf_redirect'] = array( $loc, $status );
					return $loc;
				},
				'accepted_args' => 2,
			),
		),
	),
);
if ( ! empty( $in['time'] ) ) {
	$_SERVER['REQUEST_TIME'] = (int) $in['time'];
}
ob_start();
register_shutdown_function(
	function () {
		$body = '';
		while ( ob_get_level() > 0 ) {
			$body = ob_get_clean() . $body;
		}
		$out = array(
			'status'   => http_response_code() ?: 200,
			'headers'  => headers_list(),
			'redirect' => $GLOBALS['__rf_redirect'],
			'body'     => $body,
		);
		fwrite( STDOUT, json_encode( $out ) );
	}
);
chdir( dirname( '/var/www/wprust/reference/wp-eval/' . $script ) );
require '/var/www/wprust/reference/wp-eval/' . $script;
