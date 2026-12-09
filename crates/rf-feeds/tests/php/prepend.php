<?php
// Test-only prepend for the differential PHP server (rf-feeds tests), loaded by router.php
// (`php -S` does not apply auto_prepend_file to a router script): no cron spawning (the
// test copies' site URL is the reference site :8081, which must not receive wp-cron.php
// requests), no external HTTP, deterministic.
defined( 'DISABLE_WP_CRON' ) || define( 'DISABLE_WP_CRON', true );
defined( 'WP_HTTP_BLOCK_EXTERNAL' ) || define( 'WP_HTTP_BLOCK_EXTERNAL', true );
defined( 'AUTOMATIC_UPDATER_DISABLED' ) || define( 'AUTOMATIC_UPDATER_DISABLED', true );
// Test switch: `X-RF-Max-Urls: N` lowers `wp_sitemaps_max_urls` (pre-initialized hook, as
// plugin.php is not loaded yet). The Rust side installs the same filter.
if ( ! empty( $_SERVER['HTTP_X_RF_MAX_URLS'] ) && empty( $GLOBALS['rf_test_max_urls'] ) ) {
	$GLOBALS['rf_test_max_urls'] = true;
	$GLOBALS['wp_filter']['wp_sitemaps_max_urls'][10][] = array(
		'function'      => static function () {
			return (int) $_SERVER['HTTP_X_RF_MAX_URLS'];
		},
		'accepted_args' => 1,
	);
}
