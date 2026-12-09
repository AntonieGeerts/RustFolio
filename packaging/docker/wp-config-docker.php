<?php
/**
 * wp-config.php for the RustFolio container image (optional).
 *
 * The image does not need a wp-config.php when the database is configured through the
 * environment (WORDPRESS_DB_* or RUSTFOLIO_DB_*, see docker-compose.yml). Use this file when
 * you want to set more constants (RustFolio settings, WP_HOME, SMTP, ...):
 *
 *   docker compose exec rustfolio cp /opt/rustfolio/wp-config-docker.php /var/lib/rustfolio/wp-config.php
 *   docker compose restart rustfolio
 *
 * then edit /var/lib/rustfolio/wp-config.php in the `rustfolio-config` volume (or mount
 * your own file there). RustFolio reads this file, it never executes it: define() with
 * literals, getenv(), getenv_docker(), ?:, ??, __DIR__ and string concatenation are
 * understood, and so is the eval( WORDPRESS_CONFIG_EXTRA ) line at the end, exactly like the
 * official WordPress image's wp-config-docker.php.
 */

// The official WordPress image's helper (RustFolio implements it natively; the definition is
// kept so the file stays valid PHP for tools such as wp-cli).
if ( ! function_exists( 'getenv_docker' ) ) {
	function getenv_docker( $env, $default ) {
		if ( $fileEnv = getenv( $env . '_FILE' ) ) {
			return rtrim( file_get_contents( $fileEnv ), "\r\n" );
		} elseif ( ( $val = getenv( $env ) ) !== false ) {
			return $val;
		} else {
			return $default;
		}
	}
}

// ** Database settings ** //
define( 'DB_NAME', getenv_docker( 'WORDPRESS_DB_NAME', 'rustfolio' ) );
define( 'DB_USER', getenv_docker( 'WORDPRESS_DB_USER', 'rustfolio' ) );
define( 'DB_PASSWORD', getenv_docker( 'WORDPRESS_DB_PASSWORD', '' ) );
define( 'DB_HOST', getenv_docker( 'WORDPRESS_DB_HOST', 'db' ) );
define( 'DB_CHARSET', getenv_docker( 'WORDPRESS_DB_CHARSET', 'utf8mb4' ) );
define( 'DB_COLLATE', getenv_docker( 'WORDPRESS_DB_COLLATE', '' ) );

// ** Authentication keys and salts ** //
// Leave them unset to use random keys stored in the database (WordPress' fallback), or
// generate your own: https://api.wordpress.org/secret-key/1.1/salt/
define( 'AUTH_KEY',         getenv_docker( 'WORDPRESS_AUTH_KEY',         'put your unique phrase here' ) );
define( 'SECURE_AUTH_KEY',  getenv_docker( 'WORDPRESS_SECURE_AUTH_KEY',  'put your unique phrase here' ) );
define( 'LOGGED_IN_KEY',    getenv_docker( 'WORDPRESS_LOGGED_IN_KEY',    'put your unique phrase here' ) );
define( 'NONCE_KEY',        getenv_docker( 'WORDPRESS_NONCE_KEY',        'put your unique phrase here' ) );
define( 'AUTH_SALT',        getenv_docker( 'WORDPRESS_AUTH_SALT',        'put your unique phrase here' ) );
define( 'SECURE_AUTH_SALT', getenv_docker( 'WORDPRESS_SECURE_AUTH_SALT', 'put your unique phrase here' ) );
define( 'LOGGED_IN_SALT',   getenv_docker( 'WORDPRESS_LOGGED_IN_SALT',   'put your unique phrase here' ) );
define( 'NONCE_SALT',       getenv_docker( 'WORDPRESS_NONCE_SALT',       'put your unique phrase here' ) );

$table_prefix = getenv_docker( 'WORDPRESS_TABLE_PREFIX', 'wp_' );

define( 'WP_DEBUG', !! getenv_docker( 'WORDPRESS_DEBUG', '' ) );

// ** RustFolio settings ** (see README.md, "Configuration")
// define( 'RUSTFOLIO_BRANDING', false );          // WordPress-identical output
// define( 'RUSTFOLIO_SMTP_HOST', 'smtp.example.com' );
// define( 'RUSTFOLIO_SMTP_PORT', 587 );
// define( 'RUSTFOLIO_SMTP_USER', 'user@example.com' );
// define( 'RUSTFOLIO_SMTP_PASS', getenv_docker( 'RUSTFOLIO_SMTP_PASS', '' ) );
// define( 'RUSTFOLIO_SMTP_SECURE', 'tls' );       // '', 'ssl' or 'tls'
// define( 'WP_HOME', 'https://example.com' );
// define( 'WP_SITEURL', 'https://example.com' );

// Extra PHP-style definitions from the environment, e.g.
// WORDPRESS_CONFIG_EXTRA="define( 'RUSTFOLIO_BRANDING', false );"
if ( $configExtra = getenv_docker( 'WORDPRESS_CONFIG_EXTRA', '' ) ) {
	eval( $configExtra );
}

/* That's all, stop editing! Happy publishing. */
