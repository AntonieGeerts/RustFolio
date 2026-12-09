<?php
// Runs Interactivity API directive-processing cases in the reference WordPress.
// env RF_CASES / RF_OUT. Each case: html, state{ns:{}}, config{ns:{}}, derived[{ns,path,returns|context_key|state_key}]
function rf_set_path( &$arr, $segments, $value ) {
	$k = array_shift( $segments );
	if ( empty( $segments ) ) { $arr[ $k ] = $value; return; }
	if ( ! isset( $arr[ $k ] ) || ! is_array( $arr[ $k ] ) ) { $arr[ $k ] = array(); }
	rf_set_path( $arr[ $k ], $segments, $value );
}
$cases = json_decode( file_get_contents( getenv( 'RF_CASES' ) ), true );
$out   = array();
foreach ( $cases as $case ) {
	global $wp_interactivity;
	$wp_interactivity = new WP_Interactivity_API();
	set_error_handler( function () { return true; } );
	$api = wp_interactivity();
	foreach ( ( $case['state'] ?? array() ) as $ns => $st ) { $api->state( $ns, $st ); }
	foreach ( ( $case['config'] ?? array() ) as $ns => $cf ) { $api->config( $ns, $cf ); }
	foreach ( ( $case['derived'] ?? array() ) as $d ) {
		if ( array_key_exists( 'returns', $d ) ) {
			$ret = $d['returns'];
			$fn  = function () use ( $ret ) { return $ret; };
		} elseif ( isset( $d['context_key'] ) ) {
			$key = $d['context_key'];
			$fn  = function () use ( $key ) { $c = wp_interactivity_get_context(); return $c[ $key ] ?? null; };
		} elseif ( isset( $d['state_key'] ) ) {
			$key = $d['state_key'];
			$fn  = function () use ( $key ) { $s = wp_interactivity_state(); return $s[ $key ] ?? null; };
		} else {
			$fn = function () { $e = wp_interactivity_get_element(); return $e['attributes']['id'] ?? null; };
		}
		$st = array();
		rf_set_path( $st, explode( '.', $d['path'] ), $fn );
		$api->state( $d['ns'], $st );
	}
	try {
		$html = $api->process_directives( $case['html'] );
		$data = $api->filter_script_module_interactivity_data( array() );
		$json = $data ? wp_json_encode( $data, JSON_HEX_TAG | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_LINE_TERMINATORS ) : '';
		$out[] = array( $html, $json );
	} catch ( Throwable $e ) {
		$out[] = array( 'EXCEPTION', $e->getMessage() );
	}
	restore_error_handler();
}
file_put_contents( getenv( 'RF_OUT' ), json_encode( $out, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT ) );
echo count( $out ), " cases\n";
