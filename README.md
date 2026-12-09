<p align="center"><img src="branding/rustfolio-logo.png" alt="RustFolio" width="420"></p>

<p align="center">
  <b>A WordPress-compatible CMS written in Rust.</b><br>
  Same database, same URLs, same admin and block editor, same REST API, no PHP.
</p>

<p align="center">
  <a href="https://github.com/AntonieGeerts/RustFolio/actions/workflows/ci.yml"><img src="https://github.com/AntonieGeerts/RustFolio/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-GPL--2.0--or--later-blue" alt="Licence: GPL-2.0-or-later"></a>
  <img src="https://img.shields.io/badge/status-0.0.1%20experimental-orange" alt="Status: 0.0.1 experimental">
</p>

---

RustFolio re-implements **WordPress 7.1.5** in Rust. It reads and writes the WordPress database
schema unchanged, answers the same URLs (front end, `wp-admin`, `wp-login.php`, `/wp-json/`,
`xmlrpc.php`, feeds, sitemaps), renders block themes, and serves WordPress' own JavaScript and CSS,
so the block editor, the site editor and the admin screens look and behave like WordPress. No PHP
is installed or executed: the server is one Rust binary.

Why: a WordPress site that is faster and uses less memory than PHP-FPM, with a smaller attack
surface (memory-safe code, no PHP, `unsafe` forbidden in the whole workspace), while existing
WordPress databases, themes and clients (REST API, XML-RPC, mobile apps, application passwords)
keep working.

<p align="center"><img src="branding/rustfolio-one-renders/screenshot-source-1200x900.png" alt="The RustFolio One block theme" width="720"></p>

* [Status and limitations](#status-and-limitations)
* [Quick start with Docker](#quick-start-with-docker)
* [Installing from source](#installing-from-source)
* [Running as a service, HTTPS](#running-as-a-systemd-service)
* [Configuration reference](#configuration-reference)
* [Migrating an existing WordPress site](#migrating-an-existing-wordpress-site)
* [Architecture](#architecture) · [Testing](#how-correctness-is-tested) · [Benchmarks](#benchmarks)
* [Roadmap](#roadmap) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Licence](#licence)

## Status and limitations

**Version 0.0.1, experimental.** RustFolio runs real sites in testing, but it is young: expect
bugs, keep backups, and do not use it for a production site you cannot afford to break yet.

What works:

* Front end with block themes: the bundled **RustFolio One** theme (default) and Twenty
  Twenty-Five/-Four/-Three, templates and template parts, patterns, global styles, the core block
  library, the Interactivity API, archives, search, comments, feeds (RSS2/Atom/RDF), sitemaps,
  `robots.txt`, embeds, pretty permalinks.
* `wp-admin`: dashboard, block editor and site editor, posts, pages, media library (uploads,
  image sizes, editing), comments, users and profiles, roles and capabilities, settings, themes,
  widgets, export (WXR), Site Health.
* REST API (`/wp-json/wp/v2/…` and the block-editor endpoints), XML-RPC (`wp.*`, `metaWeblog.*`,
  `blogger.*`, pingbacks), application passwords, login, registration, lost password, cookies and
  nonces compatible with WordPress, scheduled tasks (WP-cron).
* The setup wizard (`setup-config.php` → `install.php`) and existing WordPress databases.

Limitations (honest list):

* **PHP plugins do not run.** RustFolio never executes PHP. Extensions are Rust crates for now; a
  WebAssembly plugin system is planned (see the [roadmap](docs/roadmap/00-ROADMAP.md)). Plugin
  data in the database is left untouched.
* **Classic PHP themes do not render.** Use a block theme (the theme's `theme.json`, templates
  and patterns are read as data; PHP files of a theme are never executed).
* **Multisite is not supported.**
* Not ported yet: the Customizer's menu items, the Font Library screen, the Connectors screen.
* Outgoing mail needs an SMTP server or a local `sendmail` (see [Mail](#mail)); otherwise
  messages are written to a log file.
* Uploading plugin or theme ZIP files through the admin is possible, but PHP code in them does
  nothing.

## Quick start with Docker

Requirements: Docker with the Compose plugin.

```bash
git clone https://github.com/AntonieGeerts/RustFolio.git
cd RustFolio
cp .env.example .env             # optional: set passwords and the port
docker compose up -d --build     # first build compiles RustFolio: ~5–15 minutes
```

Open `http://<server>:8080/`. The database is already configured through the environment, so
the installer only asks for the **site title and the admin account**. Log in at
`http://<server>:8080/wp-admin/`.

* Data lives in named volumes: `db-data` (MariaDB), `uploads` (media) and `config`
  (`/var/lib/rustfolio`: an optional `wp-config.php` and the mail log). `docker compose down`
  keeps them; `docker compose down -v` deletes the site.
* `docker compose up -d` without `--build` uses the published image
  `ghcr.io/antoniegeerts/rustfolio` when it is available.
* Logs: `docker compose logs -f rustfolio`.
* More settings (SMTP, `RUSTFOLIO_BRANDING`, `WP_HOME` …): copy the example config into the volume
  and edit it:

  ```bash
  docker compose exec rustfolio cp /opt/rustfolio/wp-config-docker.php /var/lib/rustfolio/wp-config.php
  docker compose exec rustfolio vi /var/lib/rustfolio/wp-config.php   # or mount your own file
  docker compose restart rustfolio
  ```

  Single constants can also be passed as PHP in `WORDPRESS_CONFIG_EXTRA` (read by that file), like
  the official WordPress image.

Without the `WORDPRESS_DB_*` variables (for example `docker run` with only the two volumes), the
container starts the full setup wizard instead, which asks for the database too and writes
`/var/lib/rustfolio/wp-config.php` into the config volume, where it is found again after a restart:

```bash
docker build -t rustfolio .
docker run -d --name rustfolio -p 8080:8080 \
  -v rustfolio-config:/var/lib/rustfolio \
  -v rustfolio-uploads:/opt/rustfolio/web/wp-content/uploads \
  rustfolio
```

## Installing from source

Requirements: Linux (x86_64 or aarch64), a recent stable Rust toolchain, a C compiler, `git`, and
**MySQL 8.0+ or MariaDB 10.6+**. The build needs about 3 GB of disk space and a few minutes.

```bash
# 1. Build dependencies (Debian/Ubuntu) and Rust
sudo apt install -y build-essential pkg-config git curl
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source ~/.cargo/env

# 2. Database
sudo apt install -y mariadb-server          # or mysql-server
sudo mysql -e "CREATE DATABASE rustfolio CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
               CREATE USER 'rustfolio'@'localhost' IDENTIFIED BY 'change-me';
               GRANT ALL PRIVILEGES ON rustfolio.* TO 'rustfolio'@'localhost';"

# 3. Build
git clone https://github.com/AntonieGeerts/RustFolio.git
cd RustFolio
cargo build --release -p rustfolio          # binary: target/release/rustfolio

# 4. Run (from the checkout; web/ is the web root)
RUSTFOLIO_LISTEN=0.0.0.0:8080 ./target/release/rustfolio
```

Open `http://<server>:8080/`. Without a `wp-config.php`, RustFolio starts the **setup wizard**:
enter the database name (`rustfolio`), user (`rustfolio`), password and host (`localhost`), then
the site title and the admin account. The wizard writes `web/wp-config.php` (mode 0640), so the
`web/` directory must be writable by the user running RustFolio; it then connects without a
restart.

The default listen address is `127.0.0.1:8090` (local only); set `RUSTFOLIO_LISTEN` to expose it.
Prebuilt binaries for x86_64 and aarch64 are attached to each
[GitHub release](https://github.com/AntonieGeerts/RustFolio/releases): extract the tarball and
run `./rustfolio` from that directory (it contains `web/`).

### Running as a systemd service

`scripts/install-systemd.sh` installs the binary and web root to `/opt/rustfolio`, creates a
`rustfolio` system user and the hardened unit [`packaging/systemd/rustfolio.service`](packaging/systemd/rustfolio.service),
and starts it on `127.0.0.1:8090`:

```bash
cargo build --release -p rustfolio          # (not needed in a release tarball)
sudo scripts/install-systemd.sh
journalctl -u rustfolio -f
```

The setup wizard then writes `/var/lib/rustfolio/wp-config.php` (`RUSTFOLIO_CONFIG`); uploads go to
`/opt/rustfolio/web/wp-content/uploads`; environment overrides go to `/etc/rustfolio/rustfolio.env`.
Re-run the script to upgrade (uploads and configuration are kept).

### HTTPS with nginx or Caddy

Run RustFolio on `127.0.0.1:8090` and terminate TLS in a reverse proxy:

* **Caddy** (automatic certificates): [`packaging/caddy/Caddyfile`](packaging/caddy/Caddyfile) is
  essentially `example.com { reverse_proxy 127.0.0.1:8090 }`.
* **nginx**: [`packaging/nginx/rustfolio.conf`](packaging/nginx/rustfolio.conf) (HTTP→HTTPS
  redirect, `client_max_body_size 64m`, `X-Forwarded-*` headers; use certbot for certificates).

RustFolio only honours `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host` from
addresses listed in **`RUSTFOLIO_TRUSTED_PROXIES`** (the systemd unit sets `127.0.0.1,::1`).
Without it, a proxied site would think it is served over plain HTTP and log the proxy's address
for every visitor. Then set the site address to `https://…` under **Settings → General** (or
`WP_HOME` / `WP_SITEURL` in `wp-config.php`).

## Configuration reference

RustFolio reads a standard **`wp-config.php`**. It is evaluated, never executed: `define()` with
literals, `getenv()`, `getenv_docker()`, `$_ENV[…]`, `?:`, `??`, `__DIR__`, `dirname(__FILE__)` and
string concatenation are understood, so configs written for the official WordPress Docker image
work. RustFolio refuses to start (instead of silently connecting somewhere else) when `DB_NAME`,
a database setting, `$table_prefix` or a secret key uses an expression it cannot evaluate.

### Environment variables

| Variable | Default | Meaning |
|---|---|---|
| `RUSTFOLIO_LISTEN` | `127.0.0.1:8090` | Address and port to listen on (`0.0.0.0:8080` in the container) |
| `RUSTFOLIO_WEB_ROOT` | `./web` | Web root: WordPress' static assets, `wp-content/` (themes, uploads) |
| `RUSTFOLIO_CONFIG` | `<web root>/wp-config.php`, or one directory up | Path of `wp-config.php`. If the file does not exist yet, the setup wizard writes it there |
| `RUSTFOLIO_DB_NAME`, `_USER`, `_PASSWORD`, `_HOST`, `_CHARSET`, `_COLLATE` | from `wp-config.php` | Database settings; **override** `wp-config.php` |
| `WORDPRESS_DB_NAME`, `_USER`, `_PASSWORD`, `_HOST`, `_CHARSET`, `_COLLATE` | – | Official-Docker-image names; **fill in** what `wp-config.php` does not define. Each also as `<NAME>_FILE` (Docker secrets) |
| `RUSTFOLIO_TABLE_PREFIX` | `$table_prefix` or `wp_` | Table prefix |
| `RUSTFOLIO_TRUSTED_PROXIES` | (none) | Comma-separated IPs/CIDRs whose `X-Forwarded-For/-Proto/-Host` headers are trusted |
| `RUSTFOLIO_WORKERS` | 2 × CPUs | Request worker threads; also the database connection pool size |
| `RUSTFOLIO_QUEUE` | 8 × workers | Requests waiting for a worker; beyond it RustFolio answers `503` + `Retry-After` |
| `RUSTFOLIO_MAX_CONNECTIONS` | 4096 | Open client connections |
| `RUSTFOLIO_HEADER_TIMEOUT` | 20 (s) | Time to receive the request headers |
| `RUSTFOLIO_BODY_TIMEOUT` | 60 (s) | Time to receive the request body (`408` after it) |
| `RUSTFOLIO_MAX_BODY` | `8M` | Request body limit (PHP's `post_max_size`) |
| `RUSTFOLIO_MAX_UPLOAD_BODY` | `64M` | Body limit for upload routes (media, imports) |
| `RUSTFOLIO_PARITY` | follows `RUSTFOLIO_BRANDING` | `true` = WordPress-identical behaviour (testing) |
| `RUST_LOG` | `info` | Log level/filter (`warn`, `debug`, `rustfolio=debug` …); logs go to stderr |

When the database is configured entirely through the environment, no `wp-config.php` is needed:
the authentication keys then come from the database (WordPress' own fallback when the constants
are missing), and the setup wizard skips straight to the site title and admin account.

### `wp-config.php` constants

All WordPress constants RustFolio implements behave as in WordPress (`WP_HOME`, `WP_SITEURL`,
`WP_DEBUG`, `DISABLE_WP_CRON`, `WP_HTTP_BLOCK_EXTERNAL`, `AUTOMATIC_UPDATER_DISABLED`,
`WP_CONTENT_DIR`, `FORCE_SSL_ADMIN`, the keys and salts …). RustFolio's own:

| Constant | Default | Meaning |
|---|---|---|
| `RUSTFOLIO_BRANDING` | `true` | Show RustFolio's name, logos and links. `false` restores WordPress-identical output (used by the compatibility tests) |
| `RUSTFOLIO_PARITY` | `!RUSTFOLIO_BRANDING` | Strict WordPress behaviour for RustFolio's hardening switches (the environment variable wins) |
| `RUSTFOLIO_SMTP_HOST`, `_PORT` (25), `_USER`, `_PASS`, `_SECURE` (`''`/`ssl`/`tls`) | – | Send mail over SMTP |
| `RUSTFOLIO_SENDMAIL` | `/usr/sbin/sendmail` | sendmail binary used when no SMTP host is set |
| `RUSTFOLIO_MAIL_LOG` | `<web root>/../rustfolio-mail.log` | Where undeliverable mail is logged (absolute, or relative to `wp-content/`) |
| `RUSTFOLIO_KEEP_FOREIGN_PLUGINS` | `true` | Keep PHP plugins listed as active in the database (so a PHP site sharing the database keeps them) |

### Mail

Without `RUSTFOLIO_SMTP_HOST` RustFolio pipes mail to `sendmail` (none in the container image).
When sending fails, the message (including password-reset links) is appended to the mail log,
which is created with mode 0600 outside the web root. Configure SMTP for real mail.

## Migrating an existing WordPress site

RustFolio uses the WordPress database as it is, so switching is a matter of pointing it at the
database:

1. **Back up** the database and `wp-content/` first. Check that the site uses a **block theme**
   and see which plugins it depends on (they will not run).
2. Give RustFolio the old `wp-config.php`: copy it to `web/wp-config.php` (source install),
   `/var/lib/rustfolio/wp-config.php` (systemd) or the `config` volume (Docker). Keep `DB_*`,
   `$table_prefix` and **the keys and salts** (then existing logins and password hashes keep
   working). The `require_once ABSPATH . 'wp-settings.php'` line and other PHP are ignored.
3. Copy `wp-content/uploads/` into RustFolio's uploads directory, and any custom **block theme**
   into `web/wp-content/themes/` (Docker: mount it into `/opt/rustfolio/web/wp-content/themes/<name>`).
4. Start RustFolio. If the domain changes, set `WP_HOME`/`WP_SITEURL` or update `siteurl`/`home`.

What carries over: posts, pages, revisions, media, comments, users, passwords, roles, application
passwords, categories/tags/custom taxonomies, menus and navigation, widgets, reusable blocks and
patterns, global styles and site-editor customisations, settings, scheduled events. What does not:
PHP plugins (their data stays in the database), classic PHP themes, multisite networks. A PHP
WordPress can keep running on the same database while you try RustFolio (RustFolio does not
deactivate plugins it cannot run, see `RUSTFOLIO_KEEP_FOREIGN_PLUGINS`).

## Architecture

A Cargo workspace of ~30 crates that mirror WordPress' own structure (WordPress' function, hook
and option names are kept, so the code is navigable for anyone who knows WordPress):

| Layer | Crates |
|---|---|
| Foundation | `rf-core` (App/request context, config, MySQL layer, hooks, options, PHP serialize, URLs) |
| Wave 1 | `rf-formatting` (formatting/kses/shortcodes), `rf-l10n` (i18n, dates), `rf-models` (posts, terms, comments, users, capabilities), `rf-auth` (passwords, cookies, nonces, app passwords), `rf-schema` (schema, install, upgrades), `rf-html` (HTML API, Interactivity API), `rf-blocks` (parser, registry, rendering), `rf-themejson` (theme.json, global styles), `rf-assets` (scripts/styles) |
| Wave 2 | `rf-query` (WP_Query, template hierarchy), `rf-rewrite`, `rf-theme`, `rf-supports` (block supports), `rf-rest` (REST server + core controllers), `rf-media`, `rf-login`, `rf-admin`, `rf-xmlrpc`, `rf-install` |
| Wave 3 | `rf-blocklib-*` (core block library), `rf-frontend` (front controller, templates), `rf-feeds`, `rf-rest-site`, `rf-admin-content`, `rf-admin-site`, `rf-widgets` |
| Binary | `rustfolio` (HTTP server on tokio/hyper/axum, bounded worker pool, static files, boot, routing) |
| Tools | `rf-difftest` (PHP-differential test harness) |

The browser side is WordPress' unmodified JavaScript and CSS, served from `web/`. PHP files
there are never served or executed; data-only PHP files (block metadata, asset manifests, theme
patterns) are read as data. See [ARCHITECTURE.md](ARCHITECTURE.md) for the contributor guide.

## How correctness is tested

* **PHP-differential harness** ([`crates/rf-difftest`](crates/rf-difftest/README.md)): PHP
  WordPress 7.1.5 and RustFolio serve copies of the same generated site; the harness requests
  every URL on both (front end, feeds, sitemaps, REST, XML-RPC, login, admin-ajax, every admin
  screen, logged out and logged in), normalises volatile parts (nonces, timestamps) and compares
  status, headers and bodies. Latest run: **2,123 of 2,235 responses byte-identical (95 %)**:
  front end 759/761, feeds 232/232, sitemaps 13/13, REST 611/612, XML-RPC 61/61, login 35/35,
  admin-ajax 28/28, admin screens 366/475 (95 of those differ only by the AVIF-support notice of
  the reference machine's PHP).
* **About 1,100 unit and integration tests**, many with expected values captured from PHP
  WordPress through an oracle that runs PHP code inside a loaded WordPress. CI runs the ones that
  need no database; see [CONTRIBUTING.md](CONTRIBUTING.md) for the full local setup.
* Robustness corpus (deeply nested input, huge bodies, slowloris, XML-RPC attribute floods)
  against the real binary; `cargo clippy -D warnings`, `cargo deny`/`cargo audit` in CI.

## Benchmarks

**Preliminary** numbers from a development machine (14-thread CPU, WSL2, load generator on the
same machine), RustFolio 0.0.1 release build against PHP 8.3-FPM + OPcache behind Apache, same
MySQL and identical data (400 posts, 2,000 comments). Median latency at concurrency 1 and
throughput at concurrency 64, three alternating runs:

| Page | PHP p50 | RustFolio p50 | Speed-up | PHP req/s (c=64) | RustFolio req/s (c=64) |
|---|---|---|---|---|---|
| Front page `/` | 64.6 ms | 44.9 ms | 1.44× | 125 | 200 |
| Single post | 64.7 ms | 42.9 ms | 1.51× | 124 | 213 |
| REST `/wp/v2/posts` | 48.6 ms | 36.2 ms | 1.34× | 169 | 248 |
| `wp-admin/options-general.php` | 41.5 ms | 29.4 ms | 1.41× | 189 | 305 |

Startup takes ~40 ms; the per-request bootstrap is ~3 ms (logged out). Peak memory at c=64 was
497 MiB RSS for RustFolio versus 876 MiB summed over 18 PHP-FPM workers (RSS over-counts PHP's
shared OPcache). The harness, methodology and caveats are in [`bench/`](bench/README.md); a
clean run on dedicated hardware is still to be done.

## Roadmap

[`docs/roadmap/00-ROADMAP.md`](docs/roadmap/00-ROADMAP.md) (with design documents 01–05):
security hardening and request limits, object and full-page caching (on by default), structural
performance work, a `rustfolio doctor` compatibility check and CLI, native modules for the most
common plugin needs (SEO, forms, redirects, SMTP, backups), then a WebAssembly plugin system.

## Security

Please report vulnerabilities privately; see [SECURITY.md](SECURITY.md).

## Licence

RustFolio is free software under the **GNU General Public License, version 2 or later**, the same
licence as WordPress; see [LICENSE](LICENSE). It is a derivative work of WordPress: its behaviour
and markup are ported from the WordPress source code, and `web/` contains WordPress 7.1.5's
static assets and default themes. Thanks to the WordPress contributors.

WordPress is a trademark of the WordPress Foundation. RustFolio is an independent project and is
not affiliated with or endorsed by the WordPress Foundation or Automattic.
