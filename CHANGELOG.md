# Changelog

All notable changes to RustFolio are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/) (0.0.x: anything may change).

RustFolio's own version is independent of the WordPress version it is compatible with
(`$wp_version`, `db_version` and asset versions stay those of WordPress 7.1.5).

## [0.0.1] - 2026-12-09

First public release. Experimental.

### Added

* A re-implementation of WordPress 7.1.5 in Rust: front end with block themes (templates,
  template parts, patterns, global styles, the core block library, Interactivity API), feeds,
  sitemaps, search, comments, embeds; `wp-admin` with the block and site editors, posts, pages,
  media, comments, users, settings, themes, widgets, export and Site Health; the REST API,
  XML-RPC, application passwords, login, registration and password reset; WP-cron.
* Works on existing WordPress databases (same schema, options, meta, serialized formats) and
  reads `wp-config.php` without executing it (literals, `getenv()`, `getenv_docker()`, `??`, `?:`,
  `__DIR__`, concatenation); refuses to start on unresolvable database settings or keys.
* The setup wizard (`setup-config.php`, `install.php`; new sites get pretty permalinks, which
  need no web server configuration), and configuration through the environment
  (`RUSTFOLIO_DB_*`, `WORDPRESS_DB_*`) without a `wp-config.php`.
* The **RustFolio One** block theme (default for new sites) and RustFolio branding (name, logos,
  about pages, emails), switchable off with `RUSTFOLIO_BRANDING` for WordPress-identical output.
* HTTP server with a bounded worker pool, request limits and timeouts (`RUSTFOLIO_WORKERS`,
  `_QUEUE`, `_MAX_CONNECTIONS`, `_HEADER_TIMEOUT`, `_BODY_TIMEOUT`, `_MAX_BODY`,
  `_MAX_UPLOAD_BODY`), trusted reverse proxies (`RUSTFOLIO_TRUSTED_PROXIES`), hardened static
  file delivery, gzip compression, jemalloc.
* Mail over SMTP or sendmail (`RUSTFOLIO_SMTP_*`, `RUSTFOLIO_SENDMAIL`); undeliverable mail is
  logged outside the web root with mode 0600.
* Packaging: Dockerfile and docker-compose.yml (with MariaDB 11), hardened systemd unit and
  installer script, nginx and Caddy examples, prebuilt Linux binaries (x86_64, aarch64) and a
  container image (`ghcr.io/antoniegeerts/rustfolio`) built by the release workflow.
* Testing: the PHP-differential harness `rf-difftest` (2,123 of 2,235 responses byte-identical
  to PHP WordPress), ~1,100 unit and integration tests, a robustness corpus, and a benchmark
  harness against PHP-FPM + OPcache.

### Known limitations

* PHP plugins and classic PHP themes do not run; multisite is not supported.
* Not ported yet: the Customizer's menu items, the Font Library screen, the Connectors screen.

[0.0.1]: https://github.com/AntonieGeerts/RustFolio/releases/tag/v0.0.1
