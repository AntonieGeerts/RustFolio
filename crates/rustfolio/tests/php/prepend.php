<?php
// Test-only prepend for the differential PHP server (rustfolio end-to-end tests):
// no cron spawning, no external HTTP, no automatic updates.
define( 'DISABLE_WP_CRON', true );
define( 'WP_HTTP_BLOCK_EXTERNAL', true );
define( 'AUTOMATIC_UPDATER_DISABLED', true );
