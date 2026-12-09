<?php
// Test-only prepend for the rf-blocklib-site differential runner: no cron spawning, no
// external HTTP (offline behaviour), deterministic.
define( 'DISABLE_WP_CRON', true );
define( 'WP_HTTP_BLOCK_EXTERNAL', true );
define( 'AUTOMATIC_UPDATER_DISABLED', true );
