<?php
// Test-only prepend for the differential PHP server (rf-blocklib-content tests):
// no cron spawning, no external HTTP (offline behaviour), deterministic.
define( 'DISABLE_WP_CRON', true );
define( 'WP_HTTP_BLOCK_EXTERNAL', true );
define( 'AUTOMATIC_UPDATER_DISABLED', true );
