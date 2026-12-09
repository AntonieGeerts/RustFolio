<?php
// prepend.php + XML-RPC disabled through the `xmlrpc_enabled` filter (rf-xmlrpc tests).
require __DIR__ . '/prepend.php';
$GLOBALS['wp_filter'] = array(
	'xmlrpc_enabled' => array(
		10 => array(
			array(
				'function'      => '__return_false',
				'accepted_args' => 1,
			),
		),
	),
);
