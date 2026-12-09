<?php
// Test-only prepend for the differential PHP server (rf-admin tests):
// no cron spawning, no external HTTP (offline behaviour), deterministic.
define( 'DISABLE_WP_CRON', true );
define( 'WP_HTTP_BLOCK_EXTERNAL', true );
define( 'AUTOMATIC_UPDATER_DISABLED', true );
// Extra constants for a test (JSON object in RF_DEFINES), e.g. DISALLOW_FILE_EDIT.
if ( getenv( 'RF_DEFINES' ) ) {
	foreach ( (array) json_decode( getenv( 'RF_DEFINES' ), true ) as $rf_k => $rf_v ) {
		define( $rf_k, $rf_v );
	}
}
