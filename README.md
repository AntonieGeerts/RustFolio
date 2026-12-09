<p align="center"><img src="branding/rustfolio-logo.png" alt="RustFolio" width="420"></p>

# RustFolio

**RustFolio is a WordPress-compatible CMS written in Rust.** It is a re-implementation of
WordPress 7.1.5: same database schema, same URLs, same admin, same block editor, same REST API and
XML-RPC, same block themes — but no PHP is ever executed.

> **Status: 0.0.1 developer preview.** This is an early, experimental build intended for testing.
> The packaged 0.0.1 release (Docker image, prebuilt binaries, full docs) is being finalised and
> will land in this repository shortly. Do not run it on a production site yet.

## What works

* Front end with block themes (ships with the original **RustFolio One** theme, plus Twenty Twenty-Five),
  feeds, sitemaps, search, archives, comments.
* wp-admin: dashboard, block editor / site editor, posts, pages, media, users, settings, themes, menus, widgets.
* REST API (`/wp-json/`), XML-RPC, application passwords, login / registration / password reset.
* Existing WordPress databases: point RustFolio at the database and it runs the site.
* Correctness is checked by a differential harness that requests ~2,200 URLs from PHP WordPress and
  from RustFolio and compares the responses: 95% are byte-identical (the rest are mostly
  admin-screen environment differences).

## Limitations

* **PHP plugins do not run.** Extensions are Rust crates (WASM plugins are planned).
* **Classic PHP themes do not render** — use block themes.
* Multisite is not supported.
* Not yet ported: Customizer menu items, Font Library screen, Connectors screen.

## Quick start (from source, Linux)

Requirements: a recent stable Rust toolchain (via [rustup](https://rustup.rs)), a C toolchain
(`build-essential`, `pkg-config`), and MySQL 8 or MariaDB 10.6+.

```bash
# 1. Toolchain and build deps (Debian/Ubuntu)
sudo apt install -y build-essential pkg-config git
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source ~/.cargo/env

# 2. Database
sudo apt install -y mariadb-server        # or mysql-server
sudo mysql -e "CREATE DATABASE rustfolio CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
               CREATE USER 'rustfolio'@'localhost' IDENTIFIED BY 'change-me';
               GRANT ALL ON rustfolio.* TO 'rustfolio'@'localhost';"

# 3. Build (takes a few minutes)
git clone https://github.com/AntonieGeerts/RustFolio.git
cd RustFolio
cargo build --release -p rustfolio

# 4. Run
RUSTFOLIO_LISTEN=0.0.0.0:8080 RUSTFOLIO_WEB_ROOT=web ./target/release/rustfolio
```

Open `http://<server>:8080/`. With no `web/wp-config.php` yet, RustFolio starts the **setup wizard**:
enter the database details (name `rustfolio`, user `rustfolio`, password, host `localhost`), then the
site title and admin account. The wizard writes `web/wp-config.php`, so the `web/` directory must be
writable by the user running RustFolio.

The default listen address is `127.0.0.1:8090`; set `RUSTFOLIO_LISTEN` to expose it.

### Using an existing WordPress database

Create `web/wp-config.php` pointing at the existing database (copy `DB_NAME`, `DB_USER`,
`DB_PASSWORD`, `DB_HOST`, the salts and `$table_prefix` from the old site's `wp-config.php`), copy
the old `wp-content/uploads/` into `web/wp-content/uploads/`, and start RustFolio. Content, users,
settings, menus and block-theme customisations carry over; PHP plugins and classic themes do not.

### Configuration

| Setting | Default | Meaning |
|---|---|---|
| `RUSTFOLIO_LISTEN` | `127.0.0.1:8090` | Address and port to listen on |
| `RUSTFOLIO_WEB_ROOT` | `./web` | Web root (static assets + `wp-config.php` + `wp-content/`) |
| `RUSTFOLIO_DB_NAME`, `RUSTFOLIO_DB_USER`, `RUSTFOLIO_DB_PASSWORD`, `RUSTFOLIO_DB_HOST` | — | Override the database settings from `wp-config.php` (`WORDPRESS_DB_*` are also accepted, Docker-style) |
| `RUSTFOLIO_TABLE_PREFIX` | `wp_` | Table prefix |
| `RUSTFOLIO_TRUSTED_PROXIES` | empty | IPs/CIDRs of reverse proxies whose `X-Forwarded-*` headers are trusted |
| `RUSTFOLIO_BRANDING` | `true` | `false` restores WordPress-identical output (used by the compatibility tests) |

`wp-config.php` is read, not executed: `define()`, `getenv()`, `getenv_docker()`, `??`, `?:` and
string concatenation are supported, so Docker-style configs work.

### Running as a service (systemd)

```ini
# /etc/systemd/system/rustfolio.service
[Unit]
Description=RustFolio
After=network.target mariadb.service

[Service]
User=rustfolio
WorkingDirectory=/opt/rustfolio
Environment=RUSTFOLIO_LISTEN=127.0.0.1:8090
Environment=RUSTFOLIO_WEB_ROOT=/opt/rustfolio/web
ExecStart=/opt/rustfolio/target/release/rustfolio
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

Put nginx or Caddy in front for HTTPS and set `RUSTFOLIO_TRUSTED_PROXIES=127.0.0.1`.
Example Caddyfile: `example.com { reverse_proxy 127.0.0.1:8090 }`.

## Security and performance defaults

* Request limits (header/body timeouts, body size caps, input-variable and nesting caps), a bounded
  worker pool, `unsafe_code = "forbid"` across the workspace, `cargo audit` / `cargo deny` clean.
* jemalloc, no per-statement DB pings, primed caches; theme front pages render faster than
  PHP-FPM + OPcache on the same machine. See [`bench/`](bench/README.md) for the harness and numbers
  (preliminary, measured on a busy development machine).

## Repository layout

* `crates/` — the workspace (`rf-core`, `rf-models`, `rf-blocks`, `rf-rest`, `rf-admin`, … and the
  `rustfolio` server binary). See [ARCHITECTURE.md](ARCHITECTURE.md).
* `web/` — web root: WordPress 7.1.5 static assets (JS/CSS/images, served unchanged) and `wp-content/`
  with the RustFolio One theme.
* `crates/rf-difftest/` — the PHP-vs-RustFolio differential test harness.
* `bench/` — benchmark harness. `docs/roadmap/` — roadmap.

## Licence

GPL-2.0-or-later, like WordPress. See [LICENSE](LICENSE).

RustFolio is an independent project and is not affiliated with or endorsed by the WordPress
Foundation or Automattic. WordPress is a trademark of the WordPress Foundation.
