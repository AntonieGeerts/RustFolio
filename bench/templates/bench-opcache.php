<?php
// bench-opcache.php — copied into the benchmark's PHP docroot only; reports OPcache state as JSON so each
// run records that OPcache (and JIT, if enabled) was really active in php-fpm.
header( 'Content-Type: application/json' );
$s = function_exists( 'opcache_get_status' ) ? opcache_get_status( false ) : false;
$c = function_exists( 'opcache_get_configuration' ) ? opcache_get_configuration() : false;
echo json_encode( array(
	'sapi'                => PHP_SAPI,
	'php_version'         => PHP_VERSION,
	'opcache_enabled'     => $s ? $s['opcache_enabled'] : false,
	'cached_scripts'      => $s ? $s['opcache_statistics']['num_cached_scripts'] : null,
	'hits'                => $s ? $s['opcache_statistics']['hits'] : null,
	'misses'              => $s ? $s['opcache_statistics']['misses'] : null,
	'hit_rate'            => $s ? round( $s['opcache_statistics']['opcache_hit_rate'], 3 ) : null,
	'memory_used_mib'     => $s ? round( $s['memory_usage']['used_memory'] / 1048576, 1 ) : null,
	'jit'                 => $s && isset( $s['jit'] ) ? array( 'enabled' => $s['jit']['enabled'], 'on' => $s['jit']['on'], 'buffer_size' => $s['jit']['buffer_size'] ) : null,
	'validate_timestamps' => $c ? $c['directives']['opcache.validate_timestamps'] : null,
	'memory_limit'        => ini_get( 'memory_limit' ),
) );
