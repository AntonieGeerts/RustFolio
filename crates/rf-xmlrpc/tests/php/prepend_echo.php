<?php
// prepend.php + a plugin method `rf.echo` returning its arguments (rf-xmlrpc tests):
// round-trips every IXR value type through the parser and the encoder.
require __DIR__ . '/prepend.php';
function rf_echo( $args ) {
	return $args;
}
function rf_echo_methods( $methods ) {
	$methods['rf.echo'] = 'rf_echo';
	return $methods;
}
$GLOBALS['wp_filter'] = array(
	'xmlrpc_methods' => array(
		10 => array(
			array(
				'function'      => 'rf_echo_methods',
				'accepted_args' => 1,
			),
		),
	),
);
