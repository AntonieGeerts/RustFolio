<?php
// prepend.php + application passwords available over plain HTTP (rf-xmlrpc tests).
require __DIR__ . '/prepend.php';
$GLOBALS['wp_filter'] = array(
	'wp_is_application_passwords_available' => array(
		10 => array(
			array(
				'function'      => '__return_true',
				'accepted_args' => 1,
			),
		),
	),
);
