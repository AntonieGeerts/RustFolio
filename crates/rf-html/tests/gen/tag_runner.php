<?php
// Differential-test runner: executes op scripts on WP_HTML_Tag_Processor / WP_HTML_Processor
// inside the reference WordPress and records every result.
// Usage: wp-php 'require "/var/www/wprust/rustfolio/crates/rf-html/tests/gen/tag_runner.php";' with
// env RF_CASES=<in.json> RF_OUT=<out.json>
function rf_val( $v ) {
	if ( $v instanceof Generator ) { return iterator_to_array( $v, false ); }
	if ( $v instanceof WP_HTML_Doctype_Info ) {
		return array( $v->name, $v->public_identifier, $v->system_identifier, $v->indicated_compatibility_mode );
	}
	return $v;
}
function rf_dump_token( $p ) {
	$attrs = array();
	$names = $p->get_attribute_names_with_prefix( '' );
	if ( is_array( $names ) ) {
		foreach ( $names as $n ) { $attrs[] = array( (string) $n, $p->get_attribute( (string) $n ) ); }
	}
	$row = array(
		$p->get_token_type(),
		$p->get_token_name(),
		$p->is_tag_closer(),
		$p->get_modifiable_text(),
		$p->get_comment_type(),
		$attrs,
		$p->has_self_closing_flag(),
		$p->get_full_comment_text(),
	);
	if ( $p instanceof WP_HTML_Processor ) {
		$row[] = $p->get_breadcrumbs();
		$row[] = $p->get_current_depth();
		$row[] = $p->get_namespace();
	}
	return $row;
}
function rf_run_case( $case ) {
	$kind = $case['kind'] ?? 'tag';
	if ( 'tag' === $kind ) {
		$p = new WP_HTML_Tag_Processor( $case['html'] );
	} elseif ( 'fragment' === $kind ) {
		$p = WP_HTML_Processor::create_fragment( $case['html'] );
	} elseif ( 'full' === $kind ) {
		$p = WP_HTML_Processor::create_full_parser( $case['html'] );
	} elseif ( 'normalize' === $kind ) {
		return array( WP_HTML_Processor::normalize( $case['html'] ) );
	}
	if ( null === $p ) { return array( 'NULL-PROCESSOR' ); }
	$out = array();
	foreach ( $case['ops'] as $op ) {
		$name = $op[0];
		$args = array_slice( $op, 1 );
		switch ( $name ) {
			case 'dump':
				$rows = array();
				while ( $p->next_token() ) { $rows[] = rf_dump_token( $p ); }
				$rows[] = array( 'END', $p->paused_at_incomplete_token(), $p instanceof WP_HTML_Processor ? $p->get_last_error() : null );
				$out[] = $rows;
				break;
			case 'token':
				$out[] = rf_dump_token( $p );
				break;
			case 'next_tag_loop':
				$rows = array();
				while ( $p->next_tag( $args[0] ?? null ) ) { $rows[] = rf_dump_token( $p ); }
				$out[] = $rows;
				break;
			default:
				$out[] = rf_val( call_user_func_array( array( $p, $name ), $args ) );
		}
	}
	if ( 'tag' === $kind || 'fragment' === $kind || 'full' === $kind ) {
		$out[] = $p->get_updated_html();
	}
	return $out;
}
$cases   = json_decode( file_get_contents( getenv( 'RF_CASES' ) ), true );
$results = array();
foreach ( $cases as $case ) {
	set_error_handler( function () { return true; } );
	try {
		$results[] = rf_run_case( $case );
	} catch ( Throwable $e ) {
		$results[] = array( 'EXCEPTION', get_class( $e ), $e->getMessage() );
	}
	restore_error_handler();
}
file_put_contents( getenv( 'RF_OUT' ), json_encode( $results, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT ) );
echo count( $results ), " cases\n";
