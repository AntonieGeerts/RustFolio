# RustFolio vs PHP WordPress — benchmark

A reproducible benchmark of **RustFolio** (the Rust rewrite of WordPress 7.1.5 in this repository) against
**PHP WordPress 7.1.5** in a production-style PHP stack, on the same machine, the same MySQL server and
byte-identical data. Everything (setup, measurement, reporting, teardown) is scripted. The machine description
and software versions are captured automatically with every run.

**Status:** RustFolio is not feature-complete yet. Front-end pages (home, single post, archives, feeds, search)
are not served before the wave-3 front controller lands, so they are skipped automatically for now (see
[Endpoints](#endpoints)). Results only cover what both sides serve today, and the correctness gate excludes or
flags pages whose output differs.

## Quick start

```bash
cd /var/www/wprust/rustfolio/bench
scripts/setup.sh            # build RustFolio (release), create both docroots/configs, both DBs + content (~2 min)
scripts/run.sh              # one full run (~1.5–2 h with the defaults); refuses if the machine is busy
scripts/teardown.sh         # stop everything, drop rf_bench_php / rf_bench_rs (DBs + MySQL users), delete .run/
```

Useful variants:

```bash
scripts/run.sh --quick --preliminary --force      # ~40 min harness validation on a busy machine (labelled)
scripts/run.sh --only rest-posts,xmlrpc-listmethods
BENCH_DURATION=30 BENCH_REPS=5 scripts/run.sh     # any bench.env value can be overridden from the environment
BENCH_PHP_JIT=tracing scripts/setup.sh --skip-build --skip-db && scripts/run.sh --label "PHP JIT tracing"
scripts/stack.sh start all                        # just run both servers (:8097 PHP, :8098 RustFolio)
python3 scripts/report.py results/<timestamp>     # re-render SUMMARY.md / charts / the table below
```

Requirements: bash, `python3` (3.11+, stdlib only), `mysql`/`mysqldump` clients, `php` CLI 8.3,
`/usr/sbin/php-fpm8.3`, `/usr/sbin/apache2` (Ubuntu packages; **no root needed**, everything runs as the
current user), the Rust toolchain (`~/.cargo/env`), and [oha](https://github.com/hatoo/oha)
(`cargo install --locked oha`). The MySQL server at `127.0.0.1:3307` (root, no password) must be running
(`/var/www/wprust/.devdb/start.sh`).

## What is compared

| | PHP WordPress 7.1.5 | RustFolio |
|---|---|---|
| Server | Apache 2.4 (`mpm_event`, `mod_rewrite` + WordPress `.htaccess`, `mod_proxy_fcgi`) → php-fpm 8.3 | the `rustfolio` binary (axum/hyper, tokio; dynamic requests on the blocking pool) |
| Port | `127.0.0.1:8097` | `127.0.0.1:8098` |
| Workers | php-fpm `pm = static`, `pm.max_children` = CPU count (14), never recycled | tokio defaults (1 worker thread per CPU, blocking pool), MySQL pool up to 64 connections |
| Code cache | OPcache on, `validate_timestamps=0`, 256 MiB, 20k files, JIT **off** (`BENCH_PHP_JIT=tracing` for a JIT run) | release build (`cargo build --release -p rustfolio`, workspace profile defaults) |
| php.ini | Ubuntu's `php.ini-production` + `templates/php-bench.ini.tmpl` (memory_limit 256M, realpath cache 4 MiB) | – |
| DB connections | one new MySQL connection per request (WordPress default, no persistent connections) | pooled (architecture difference; reported, not "fixed") |
| Object cache | none (no `object-cache.php`) | none (per-request cache only) |
| Logging | Apache error log only (access log off: `BENCH_APACHE_ACCESS_LOG`), PHP errors to a file | `RUST_LOG=warn` (no per-request log) |
| Compression | none (`mod_deflate` not loaded) | `tower-http` compression layer present, but the load generator sends no `Accept-Encoding` |
| Data | DB `rf_bench_php` | DB `rf_bench_rs` = clone of `rf_bench_php`, URLs rewritten `:8097` → `:8098` |

Both `wp-config.php` files are identical except `DB_NAME` and `DB_USER` (each side connects as its own MySQL
user, named like its database, with privileges on that database only, so `performance_schema` can count each
side's SQL statements separately): same salts, `WP_DEBUG` off, `DISABLE_WP_CRON`,
`WP_HTTP_BLOCK_EXTERNAL` (no outbound HTTP for update checks / browser and PHP version nags) and
`AUTOMATIC_UPDATER_DISABLED`. Both sites use pretty permalinks (`/%postname%/`, `BENCH_PERMALINKS`), theme
Twenty Twenty-Five, no plugins.

### Data

`scripts/setup.sh` dumps the pristine `wp_ref` database (read-only), loads it as `rf_bench_php`, sets the
permalink structure, and runs `scripts/gen-content.php` inside PHP WordPress. It generates, deterministically
(own xorshift PRNG seeded with `BENCH_SEED`, fixed dates, one fixed password hash): 25 users across all roles,
25 categories (some nested), 150 tags, 400 posts in block-editor markup (paragraphs, headings, lists, quotes;
3–10 blocks each; 1–3 categories, 0–6 tags, 2 meta fields, some excerpts, 3 sticky, 8 drafts), 40 pages (some
nested), 2,000 comments (skewed towards a few busy posts, 30 % threaded replies, ~90 % approved, rest pending or
spam). Term and comment counts are recomputed and the rewrite rules flushed. The result is snapshotted to
`.run/base.sql` (its hash is recorded in each run) and cloned to `rf_bench_rs`. **Before every run** both
databases are restored from the snapshot and both servers are restarted, because requests mutate the database
(login sessions, transients) and RustFolio caches boot-time state.

## Methodology

For each run, `scripts/run.sh`:

1. **Noise guard.** It refuses to start when the 1-minute load average is above `BENCH_MAX_LOAD` (2.0) unless
   `--force` is given; forced runs are labelled in the report. During every measurement it also records the CPU
   time used by *other* processes (`/proc/stat` busy time minus the stack, `mysqld`, oha and the harness), which
   is a better noise indicator than the load average, because the benchmark itself drives the load average up.
   Load averages before/after each measurement are stored too. Before each measurement the harness samples
   the idle machine for 1 s and waits (up to `BENCH_QUIET_WAIT` = 120 s) until other processes use less than
   `BENCH_MAX_FOREIGN_CORES` (1.0) cores; measurements during which other processes still exceeded that limit are
   flagged `noisy` in `raw/*.json` and marked † in the report tables.
2. **Fresh state:** restores both DBs from the snapshot, (re)starts both stacks.
3. **System capture** (`system.json`): CPU model and count, RAM, kernel (WSL2 detection), OS, versions of
   php-fpm, Apache, MySQL, rustc/cargo, oha, Python; MySQL settings; RustFolio binary hash and build time;
   stack configuration; data hash and counts. After the measurements, the OPcache status of the running
   php-fpm (enabled, hit rate, JIT) is captured through `bench-opcache.php` (only in the benchmark's docroot).
4. **Login:** `admin`/`admin` through `POST /wp-login.php` once per side; the cookies are reused for the
   logged-in endpoints.
5. **Correctness gate** (`correctness.json`): every endpoint is requested once on both sides. Different
   status codes → excluded. RustFolio placeholder page → skipped ("not implemented yet"). Body sizes are logged
   and a size difference above 5 % (`size_tolerance` in `endpoints.toml`) is flagged in the report, because the
   two sides are then not doing the same work. Three more requests per side give the number of SQL statements per
   request (from `performance_schema.events_statements_summary_by_user_by_event_name`). Bodies are compared after replacing the port (admin pages differ by
   nonces, so they are never byte-identical). The bodies of the last run are kept in `.run/bodies/`.
6. **Measurements** with `oha` (HTTP/1.1, keep-alive, no compression, `-w` so requests in flight at the
   deadline are completed instead of aborted), for each measured endpoint and each concurrency
   `1` (latency) and `8 32 64` (throughput): warm-up `BENCH_WARMUP` s at the same concurrency, then
   `BENCH_DURATION` s measured, `BENCH_REPS` repetitions. The order of the sides alternates per repetition
   (PHP→Rust, Rust→PHP, …) so slow drifts affect both equally. Reported values are **medians over
   repetitions** (min–max of req/s is shown too). A request counts as an error if its status differs from the
   status seen in the correctness gate, or on a transport error.
7. **Resources**, sampled every 250 ms from `/proc` during each measurement:
   * CPU time of every process of the stack (Apache parent + children, php-fpm master + workers; or the
     RustFolio process), including children reaped during the run, and of `mysqld`, divided by successful
     requests → *CPU ms per request* (application) and *mysqld ms per request* (how much work the queries cost),
     plus queries per request (text statements + prepared-statement executions), DB commands per request (all
     round trips: also pings, prepares, closes) and server-side statement time (`performance_schema`, per-side
     user), and the number of connections MySQL refused (`max_connections`) during the measurement.
   * Peak memory, summed over the stack's processes: **PSS** (shared pages such as the OPcache segment and
     libraries divided among the processes sharing them; the fair number) and RSS (double-counts them).
8. **Cold start** (`coldstart.json`): `BENCH_COLD_START_REPS` times per side (alternating): stop, launch, poll
   `GET /wp-login.php` every 5 ms; time from launch to the first HTTP 200 (PHP: php-fpm spawns 14 workers,
   Apache starts, the first request compiles into an empty OPcache; RustFolio: process start including its boot),
   then the latency of the second request, and idle RSS/PSS.
9. **Report:** `scripts/report.py` writes `SUMMARY.md`, `speedup.svg` (RustFolio/PHP throughput ratio per
   endpoint, log scale), `throughput.svg`, `latency.svg` (the static-file baseline is left out of the absolute
   charts) and replaces the table below. The charts are plain SVG written by the script (no plotting dependency).

### Endpoints

Configured in [`endpoints.toml`](endpoints.toml) (path placeholders such as `{post_id}` come from
`.run/fixtures.json`, written by the content generator: the "median" commented post, a nested page, a
category, a tag, an author):

| name | request |
|---|---|
| static-css | `GET /wp-includes/css/dashicons.min.css` (baseline: static file, no WordPress) |
| login-page | `GET /wp-login.php` |
| rest-posts / rest-posts-pretty | `GET /?rest_route=/wp/v2/posts`, `GET /wp-json/wp/v2/posts` |
| rest-post-single | `GET /?rest_route=/wp/v2/posts/{post_id}` |
| rest-categories | `GET /?rest_route=/wp/v2/categories` |
| rest-index | `GET /wp-json/` |
| xmlrpc-listmethods | `POST /xmlrpc.php` `system.listMethods` |
| admin-dashboard, admin-options-general | `GET /wp-admin/`, `GET /wp-admin/options-general.php` (logged in) |
| robots-query, robots-txt | `GET /?robots=1`, `GET /robots.txt` |
| front-* | `/`, single post, page, category, tag, author, year archive, search, feeds, sitemap — **skipped automatically while RustFolio answers with its "no front controller registered yet" placeholder** |

To add an endpoint, append an `[[endpoint]]` entry; nothing else needs to change.

## Caveats (read before quoting numbers)

* **Same machine for load generator and servers.** oha runs with `BENCH_OHA_THREADS` (4) threads on the same
  14 logical CPUs; at high concurrency both servers compete with it. This affects both sides alike, but
  absolute req/s are lower than on a dedicated client/server setup.
* **WSL2.** The reference machine runs Linux under WSL2 (Hyper-V); timer, scheduler and I/O behaviour differ
  from bare metal. No CPU pinning, no frequency governor control (not available in WSL).
* **Shared, untuned MySQL.** Both sides use the same MySQL 8 dev server (started with `--no-defaults`:
  128 MiB buffer pool, binary log on, `max_connections` 151); the working set fits in memory. Measurements are
  sequential, so the sides never load it at the same time, but other engineers' test suites use the same server:
  in the preliminary runs it reached `max_connections` and PHP answered some requests with HTTP 500
  ("Error establishing a database connection"). Refused connections are now counted per measurement and such
  measurements are flagged noisy. RustFolio's pool keeps up to 64 connections open, also while PHP is measured.
* **Architecture differences are part of the result**, not normalised away: PHP opens a MySQL connection per
  request, RustFolio pools them; php-fpm has a fixed number of workers, RustFolio a thread pool.
* **Both stacks stay up for the whole run** (fresh start per run, not per endpoint). RustFolio's peak memory
  therefore reflects everything measured before in that run. It grows with the number of tokio blocking-pool
  threads (observed: ~15 → 150–200 threads at concurrency 64, ~5–9 MiB per thread, ~1–1.4 GiB in total; it
  plateaus and is not a leak). php-fpm's memory is bounded by its 14 workers.
* **RustFolio is incomplete.** Only endpoints both sides serve are measured; a "size differs" flag means
  RustFolio does less (or more) work than WordPress for that URL — e.g. `/wp-json/` while not every REST route
  is registered yet — so its numbers are not like-for-like.
* **CPU accounting** uses `/proc` clock ticks (10 ms granularity, summed over many requests); php-fpm workers
  and Apache children are long-lived, children that exit during a run are accounted via their parent's
  `cutime`. CPU of the kernel's network stack outside the processes is not attributed.
* **The Apache proxy pitfall.** Ubuntu's stock `php8.3-fpm.conf` form (`SetHandler "proxy:unix:…|fcgi://localhost"`
  with no explicit `<Proxy>` worker) added ~10 ms of serialized latency per PHP request on this machine and capped
  even a hello-world script at ~100 req/s. The benchmark defines the worker explicitly (`templates/httpd.conf.tmpl`),
  which removes the cap; a stock configuration would make PHP look far worse than it is.
* **Closed ports drop SYNs on this WSL2 kernel** (no RST): a client connecting before a server listens waits for
  the 1 s SYN retransmission. The cold-start probe therefore uses 20 ms connect timeouts; an earlier version of
  the harness reported ~1 s RustFolio cold starts because of this.
* No TLS, no HTTP/2, no compression, no page cache, no object cache on either side: this measures the
  application, not a caching layer. A Redis/Memcached object-cache variant is not included (RustFolio has no
  persistent object-cache backend yet).
* Preliminary results (labelled as such) were taken while other engineers were compiling on the same
  machine; only runs without `--force` and with a low "other processes" CPU figure should be quoted.

## Files

```
bench/
  README.md            this file (the results table below is rewritten by scripts/report.py)
  bench.env            all settings (ports, DB names, content volume, durations, concurrency, thresholds)
  endpoints.toml       the endpoint list
  scripts/common.sh    shared shell helpers (reads bench.env; environment overrides it)
  scripts/setup.sh     build + docroots + configs + databases/content (+ --reset-db)
  scripts/stack.sh     start|stop|restart|status|pids php|rs|all (pid files; never pattern-based kills)
  scripts/run.sh       one complete run → results/<timestamp>/
  scripts/teardown.sh  stop servers, drop the benchmark DBs and their MySQL users, delete .run/
  scripts/gen-content.php  deterministic content generator (runs inside PHP WordPress)
  scripts/bench.py     orchestrator: system capture, login, correctness gate, oha runs, /proc sampling, cold start
  scripts/report.py    SUMMARY.md, SVG charts, README table
  templates/           httpd.conf, php-fpm.conf, php ini overrides, WordPress .htaccess, bench-opcache.php
  results/<timestamp>/ SUMMARY.md, results.json, correctness.json, coldstart.json, system.json, raw/*.json, *.svg
  .run/                scratch (gitignored): PHP docroot copy, RustFolio web root, configs, pid files, logs, DB snapshot
```

The RustFolio binary is built into `../target-bench/` (`BENCH_CARGO_TARGET_DIR`), separate from the other
engineers' target directories.

## Results

<!-- RESULTS:BEGIN -->
### Latest results — PRELIMINARY (noisy machine, harness validation only)

Run `20261208-230038` (2026-12-08), 14 CPUs / 39.2 GiB, kernel 6.18.33.2-microsoft-standard-WSL2; load average at start 45.68, other processes used a median of 1.5665 cores. Full report: [`results/20261208-230038/SUMMARY.md`](results/20261208-230038/SUMMARY.md).

| endpoint | p50 ms @c1 PHP | p50 ms @c1 RF | speedup | req/s @c32 PHP | req/s @c32 RF | speedup | CPU ms/req PHP | CPU ms/req RF |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| static-css † | 0.42 | 0.57 | 0.75× | 18,223 | 24,455 | 1.34× | 0.23 | 0.22 |
| login-page † | 14.14 | 6.74 | 2.10× | 515.9 | 1,342 | 2.60× | 16.73 | 8.34 |
| rest-posts † | 60.27 | 70.15 | 0.86× | 144.0 | 124.9 | 0.87× | 64.36 | 89.31 |
| rest-posts-pretty † | 48.44 | 66.95 | 0.72× | 147.4 | 130.5 | 0.89× | 64.37 | 89.22 |
| rest-post-single † | 23.48 | 24.63 | 0.95× | 367.8 | 345.8 | 0.94× | 24.64 | 31.14 |
| rest-categories † | 20.72 | 22.38 | 0.93× | 362.5 | 344.6 | 0.95× | 26.12 | 32.95 |
| rest-index † | 16.82 | 19.13 | 0.88× | 385.8 | 392.0 | 1.02× | 22.45 | 31.73 |
| xmlrpc-listmethods † | 11.52 | 6.12 | 1.88× | 684.8 | 1,532 | 2.24× | 14.20 | 7.02 |
| admin-dashboard † | 55.18 | 60.97 | 0.91× | 145.6 | 147.1 | 1.01× | 65.00 | 80.47 |
| admin-options-general † | 45.50 | 127.54 | 0.36× | 171.3 | 59.2 | 0.35× | 60.22 | 223.83 |
| robots-query † | 15.36 | 10.02 | 1.53× | 485.4 | 874.6 | 1.80× | 16.61 | 12.10 |
| robots-txt † | 15.14 | 10.16 | 1.49× | 534.2 | 871.2 | 1.63× | 15.34 | 11.12 |

Cold start to first 200: PHP 424.4 ms, RustFolio 74.4 ms. Idle memory (PSS): PHP 60.1 MiB, RustFolio 36.1 MiB.

Not measured (see SUMMARY): front-home, front-single-post, front-page, front-category, front-tag, front-author, front-year-archive, front-search, front-feed, front-comments-feed, front-sitemap.

Response size differs by more than the tolerance (not like-for-like yet): rest-index.

† at least one repetition was measured while other processes used more than 1.0 CPU cores, or while the shared MySQL server refused connections.
<!-- RESULTS:END -->
