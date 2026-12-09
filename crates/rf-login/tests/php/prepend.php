<?php
// Test-only prepend for the differential PHP server (rf-login tests):
// no cron spawning, no external HTTP, no automatic updates.
define( 'DISABLE_WP_CRON', true );
define( 'WP_HTTP_BLOCK_EXTERNAL', true );
define( 'AUTOMATIC_UPDATER_DISABLED', true );
// Optional language directory (language-switcher tests).
if ( getenv( 'RF_LANG_DIR' ) ) {
	define( 'WP_LANG_DIR', getenv( 'RF_LANG_DIR' ) );
}
