# RustFolio vs PHP WordPress 7.1.5 — benchmark results (PRELIMINARY)

> **Preliminary / noisy run.** This run validated the harness and is *not* a definitive result. The 1-min load average was 45.68 at the start (threshold 2.0, overridden with --force); other processes used a median of 1.5665 and up to 10.951 CPU cores during the measurements. Treat the numbers as indicative.

* Run: 2026-12-08T23:00:56+0800 → 2026-12-09T00:04:59+0800 — preliminary harness validation (--quick) on a busy machine
* Machine: AMD Ryzen 7 5800X3D 8-Core Processor, 14 logical CPUs, 39.2 GiB RAM, kernel 6.18.33.2-microsoft-standard-WSL2 (WSL2), Ubuntu 24.04.2 LTS
* Software: PHP 8.3.31 (fpm-fcgi) (built: May 14 2026 16:00:09); Server version: Apache/2.4.58 (Ubuntu); MySQL 8.0.46-0ubuntu0.24.04.5; rustc 1.100.1 (20ddd0171 2026-11-25); oha 1.17.0
* RustFolio binary: sha256 `2b9b997dcd187ae6…`, built 2026-12-08T22:01:02
* PHP stack: Apache mpm_event → mod_proxy_fcgi → php-fpm pm=static × 14; OPcache on (hit rate 100%, validate_timestamps=0), JIT off; access log off
* Object cache: none on either side (no persistent object cache; WordPress' per-request cache only)
* Data: identical DB on both sides (sha `a5cec7417f3cde46`): 393 published posts, 41 pages, 2001 comments, 176 terms, 26 users
* Load: oha, 8 s per measurement after 2 s warm-up, median of 2 repetitions (sides alternated), oha threads 4, keep-alive, no compression
* **Speedup** = how many times faster RustFolio is (> 1 faster, < 1 slower).

## Correctness gate

| endpoint | request | PHP status / bytes | RustFolio status / bytes | Δ size | identical | SQL/req PHP | SQL/req RF | DB cmds/req PHP | DB cmds/req RF | decision |
|---|---|---|---|---:|:---:|---:|---:|---:|---:|---|
| static-css | `GET /wp-includes/css/dashicons.min.css` | 200 / 59004 | 200 / 59004 | +0.0% | yes | 0.0 | 0.0 | 0.0 | 0.0 | measured |
| login-page | `GET /wp-login.php` | 200 / 5713 | 200 / 5713 | +0.0% | yes | 11.0 | 8.0 | 12.0 | 16.0 | measured |
| rest-posts | `GET /?rest_route=/wp/v2/posts` | 200 / 40879 | 200 / 40879 | +0.0% | yes | 32.0 | 61.0 | 33.0 | 121.0 | measured |
| rest-posts-pretty | `GET /wp-json/wp/v2/posts` | 200 / 40879 | 200 / 40879 | +0.0% | yes | 32.0 | 61.0 | 33.0 | 121.0 | measured |
| rest-post-single | `GET /?rest_route=/wp/v2/posts/247` | 200 / 3860 | 200 / 3860 | +0.0% | yes | 22.0 | 20.0 | 23.0 | 40.0 | measured |
| rest-categories | `GET /?rest_route=/wp/v2/categories` | 200 / 7707 | 200 / 7707 | +0.0% | yes | 15.0 | 12.0 | 16.0 | 24.0 | measured |
| rest-index | `GET /wp-json/` | 200 / 195373 | 200 / 127779 | -34.6% | no | 12.0 | 8.0 | 13.0 | 16.0 | measured — **size differs** |
| xmlrpc-listmethods | `POST /xmlrpc.php` | 200 / 4272 | 200 / 4272 | +0.0% | yes | 8.0 | 5.0 | 9.0 | 10.0 | measured |
| admin-dashboard | `GET /wp-admin/` (admin) | 200 / 143579 | 200 / 143579 | +0.0% | no | 46.0 | 46.0 | 47.0 | 92.0 | measured |
| admin-options-general | `GET /wp-admin/options-general.php` (admin) | 200 / 198889 | 200 / 198914 | +0.0% | no | 31.0 | 34.0 | 32.0 | 68.0 | measured |
| robots-query | `GET /?robots=1` | 200 / 114 | 200 / 114 | +0.0% | yes | 14.0 | 11.0 | 15.0 | 21.0 | measured |
| robots-txt | `GET /robots.txt` | 200 / 114 | 200 / 114 | +0.0% | yes | 14.0 | 11.0 | 15.0 | 21.0 | measured |
| front-home | `GET /` | 200 / 131014 | 200 / 197 | – | – | 34.0 | 16.0 | 35.0 | 31.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-single-post | `GET /music-esse-cupidatat-library/` | 200 / 104633 | 200 / 226 | – | – | 49.0 | 10.0 | 50.0 | 20.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-page | `GET /do-garden/river-eiusmod-veniam-aliqua/` | 200 / 89445 | 200 / 235 | – | – | 27.0 | 10.0 | 28.0 | 20.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-category | `GET /category/quis-adipiscing-05/` | 200 / 124571 | 200 / 225 | – | – | 33.0 | 15.0 | 34.0 | 29.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-tag | `GET /tag/cillum-008/` | 200 / 104989 | 200 / 212 | – | – | 31.0 | 14.0 | 32.0 | 27.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-author | `GET /author/bench_user_01/` | 200 / 124651 | 200 / 218 | – | – | 29.0 | 13.0 | 30.0 | 25.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-year-archive | `GET /2022/` | 200 / 123415 | 200 / 202 | – | – | 30.0 | 12.0 | 31.0 | 23.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-search | `GET /?s=rust` | 200 / 135671 | 200 / 204 | – | – | 41.0 | 11.0 | 42.0 | 21.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-feed | `GET /feed/` | 200 / 31521 | 200 / 202 | – | – | 21.0 | 13.0 | 22.0 | 25.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-comments-feed | `GET /comments/feed/` | 200 / 12822 | 200 / 211 | – | – | 23.0 | 16.0 | 24.0 | 31.0 | skipped: not implemented in RustFolio yet (placeholder page) |
| front-sitemap | `GET /wp-sitemap.xml` | 200 / 615 | 200 / 211 | – | – | 25.0 | 11.0 | 26.0 | 21.0 | skipped: not implemented in RustFolio yet (placeholder page) |

"identical" compares bodies after replacing the port; admin pages differ by nonces, so "no" with Δ size 0 is expected there. SQL/req = queries per request (text statements + prepared-statement executions); DB cmds/req = all client commands = round trips to MySQL (adds pings, prepares, closes …). From performance_schema, each side connects as its own MySQL user; mean of 3 requests after the first.

## Latency at concurrency 1 (ms)

| endpoint | PHP p50 | PHP p90 | PHP p99 | PHP mean | RF p50 | RF p90 | RF p99 | RF mean | speedup (p50) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| static-css † | 0.42 | 0.53 | 2.67 | 0.51 | 0.57 | 0.69 | 2.34 | 0.63 | 0.75× |
| login-page † | 14.14 | 29.11 | 37.71 | 19.20 | 6.74 | 7.45 | 9.13 | 6.89 | 2.10× |
| rest-posts † | 60.27 | 89.56 | 134.95 | 65.51 | 70.15 | 72.36 | 82.48 | 70.67 | 0.86× |
| rest-posts-pretty † | 48.44 | 51.40 | 89.04 | 50.26 | 66.95 | 70.16 | 72.88 | 67.48 | 0.72× |
| rest-post-single † | 23.48 | 26.95 | 33.85 | 24.13 | 24.63 | 30.53 | 37.97 | 26.16 | 0.95× |
| rest-categories † | 20.72 | 22.73 | 27.17 | 21.16 | 22.38 | 25.36 | 37.10 | 23.19 | 0.93× |
| rest-index † | 16.82 | 17.80 | 19.21 | 16.91 | 19.13 | 21.69 | 27.44 | 19.73 | 0.88× |
| xmlrpc-listmethods † | 11.52 | 12.06 | 13.04 | 11.57 | 6.12 | 6.57 | 8.13 | 6.22 | 1.88× |
| admin-dashboard † | 55.18 | 60.81 | 66.26 | 55.68 | 60.97 | 68.19 | 77.51 | 62.12 | 0.91× |
| admin-options-general † | 45.50 | 48.26 | 74.73 | 45.66 | 127.54 | 140.28 | 181.78 | 131.04 | 0.36× |
| robots-query † | 15.36 | 17.41 | 20.75 | 15.72 | 10.02 | 10.62 | 12.24 | 10.13 | 1.53× |
| robots-txt † | 15.14 | 16.08 | 19.46 | 15.30 | 10.16 | 12.64 | 22.55 | 10.97 | 1.49× |

## Throughput at concurrency 8

| endpoint | PHP req/s | RF req/s | speedup | PHP p99 ms | RF p99 ms | PHP err | RF err | PHP req/s range | RF req/s range |
|---|---:|---:|---:|---:|---:|---:|---:|---|---|
| static-css † | 11,898 | 7,929 | 0.67× | 1.2 | 7.0 | 0.00% | 0.00% | 11,580–12,217 | 6,217–9,642 |
| login-page † | 291.1 | 828.4 | 2.85× | 57.7 | 18.7 | 0.00% | 0.00% | 182.0–400.2 | 821.5–835.4 |
| rest-posts † | 122.2 | 87.5 | 0.72× | 79.7 | 117.6 | 0.00% | 0.00% | 121.2–123.2 | 84.3–90.6 |
| rest-posts-pretty † | 126.0 | 91.7 | 0.73× | 85.0 | 109.2 | 0.00% | 0.00% | 123.4–128.6 | 91.4–92.0 |
| rest-post-single † | 244.8 | 205.7 | 0.84× | 58.8 | 80.1 | 0.00% | 0.00% | 241.7–247.8 | 166.5–245.0 |
| rest-categories † | 276.5 | 266.4 | 0.96× | 41.3 | 43.5 | 0.00% | 0.00% | 266.9–286.0 | 259.9–272.8 |
| rest-index † | 320.9 | 278.9 | 0.87× | 34.3 | 58.7 | 0.00% | 0.00% | 295.8–346.0 | 265.5–292.3 |
| xmlrpc-listmethods † | 488.5 | 1,050 | 2.15× | 23.8 | 11.5 | 0.00% | 0.00% | 459.8–517.3 | 1,024–1,076 |
| admin-dashboard † | 104.6 | 96.9 | 0.93× | 121.1 | 100.7 | 0.00% | 0.00% | 97.4–111.8 | 92.9–100.8 |
| admin-options-general † | 132.2 | 44.7 | 0.34× | 75.2 | 216.8 | 0.00% | 0.00% | 126.6–137.9 | 44.3–45.1 |
| robots-query † | 362.7 | 565.0 | 1.56× | 31.0 | 20.7 | 0.00% | 0.00% | 350.5–374.8 | 541.9–588.1 |
| robots-txt † | 406.9 | 618.3 | 1.52× | 24.7 | 19.2 | 0.00% | 0.00% | 387.4–426.4 | 604.0–632.6 |

## Throughput at concurrency 32

| endpoint | PHP req/s | RF req/s | speedup | PHP p99 ms | RF p99 ms | PHP err | RF err | PHP req/s range | RF req/s range |
|---|---:|---:|---:|---:|---:|---:|---:|---|---|
| static-css † | 18,223 | 24,455 | 1.34× | 7.1 | 4.2 | 0.00% | 0.00% | 16,932–19,513 | 23,843–25,067 |
| login-page † | 515.9 | 1,342 | 2.60× | 78.5 | 48.6 | 0.00% | 0.00% | 498.6–533.2 | 1,327–1,357 |
| rest-posts † | 144.0 | 124.9 | 0.87× | 335.2 | 374.3 | 0.00% | 0.00% | 142.1–145.8 | 111.2–138.7 |
| rest-posts-pretty † | 147.4 | 130.5 | 0.89× | 413.1 | 372.5 | 0.00% | 0.00% | 139.8–155.0 | 127.5–133.6 |
| rest-post-single † | 367.8 | 345.8 | 0.94× | 142.7 | 157.2 | 10.79% | 0.00% | 316.4–419.2 | 317.2–374.5 |
| rest-categories † | 362.5 | 344.6 | 0.95× | 112.2 | 372.9 | 0.00% | 0.00% | 337.1–388.0 | 317.9–371.2 |
| rest-index † | 385.8 | 392.0 | 1.02× | 111.7 | 136.9 | 0.00% | 0.00% | 375.1–396.5 | 388.2–395.7 |
| xmlrpc-listmethods † | 684.8 | 1,532 | 2.24× | 58.3 | 42.5 | 0.00% | 0.00% | 657.5–712.1 | 1,512–1,551 |
| admin-dashboard † | 145.6 | 147.1 | 1.01× | 267.7 | 304.8 | 0.00% | 0.00% | 141.4–149.7 | 141.0–153.1 |
| admin-options-general | 171.3 | 59.2 | 0.35× | 247.1 | 715.8 | 0.00% | 0.00% | 168.4–174.3 | 58.9–59.5 |
| robots-query † | 485.4 | 874.6 | 1.80× | 90.2 | 65.3 | 0.00% | 0.00% | 463.9–506.8 | 827.1–922.0 |
| robots-txt † | 534.2 | 871.2 | 1.63× | 80.4 | 68.5 | 0.00% | 0.00% | 519.7–548.7 | 825.0–917.4 |

## Throughput at concurrency 64

| endpoint | PHP req/s | RF req/s | speedup | PHP p99 ms | RF p99 ms | PHP err | RF err | PHP req/s range | RF req/s range |
|---|---:|---:|---:|---:|---:|---:|---:|---|---|
| static-css † | 20,231 | 29,581 | 1.46× | 10.1 | 6.3 | 6.67% | 0.00% | 17,354–23,107 | 28,960–30,201 |
| login-page † | 497.8 | 1,190 | 2.39× | 265.5 | 127.7 | 0.00% | 0.00% | 445.2–550.3 | 1,078–1,303 |
| rest-posts † | 159.1 | 126.3 | 0.79× | 484.8 | 712.2 | 0.00% | 0.00% | 153.1–165.1 | 120.8–131.8 |
| rest-posts-pretty † | 146.2 | 120.5 | 0.82× | 554.2 | 737.3 | 0.00% | 0.00% | 136.8–155.6 | 112.4–128.7 |
| rest-post-single † | 355.4 | 352.4 | 0.99× | 227.5 | 335.9 | 0.05% | 0.00% | 344.3–366.5 | 347.5–357.4 |
| rest-categories † | 316.1 | 399.1 | 1.26× | 289.9 | 290.5 | 0.00% | 0.00% | 263.1–369.1 | 382.4–415.8 |
| rest-index † | 427.9 | 389.9 | 0.91× | 185.4 | 301.5 | 0.00% | 0.00% | 419.9–436.0 | 382.8–397.0 |
| xmlrpc-listmethods † | 647.0 | 1,556 | 2.41× | 136.4 | 81.1 | 0.00% | 0.00% | 625.9–668.2 | 1,462–1,651 |
| admin-dashboard † | 133.1 | 142.6 | 1.07× | 535.2 | 733.6 | 0.00% | 0.00% | 131.4–134.7 | 139.5–145.6 |
| admin-options-general | 163.0 | 60.6 | 0.37× | 490.6 | 1,371 | 0.00% | 0.00% | 162.2–163.8 | 58.4–62.9 |
| robots-query † | 502.5 | 934.9 | 1.86× | 156.7 | 125.8 | 0.42% | 0.00% | 491.9–513.0 | 893.1–976.7 |
| robots-txt † | 520.6 | 930.5 | 1.79× | 154.6 | 151.2 | 0.00% | 0.00% | 512.8–528.4 | 832.8–1,028 |

## Resources

CPU time is measured from `/proc/<pid>/stat` of every process of the stack (Apache + php-fpm master and workers, or the RustFolio process) and of `mysqld`, divided by successful requests, at concurrency 32; SQL/req counts the statements each side sent (performance_schema, per-side MySQL user). Memory is the peak sum over the stack's processes during the concurrency-64 run: RSS double-counts pages shared between php-fpm workers / Apache children (OPcache SHM, libraries), PSS divides them among sharers and is the fairer number.

| endpoint | PHP CPU ms/req | RF CPU ms/req | CPU speedup | PHP mysqld ms/req | RF mysqld ms/req | PHP SQL/req | RF SQL/req | PHP peak PSS MiB | RF peak PSS MiB | PHP peak RSS MiB | RF peak RSS MiB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| static-css † | 0.23 | 0.22 | 1.04× | 0.02 | 0.01 | 0.0 | 0.0 | 151.8 | 104.0 | 783.8 | 106.3 |
| login-page † | 16.73 | 8.34 | 2.01× | 2.43 | 1.18 | 11.0 | 8.0 | 135.4 | 485.4 | 777.1 | 487.8 |
| rest-posts † | 64.36 | 89.31 | 0.72× | 7.48 | 12.42 | 32.0 | 61.0 | 202.4 | 917.0 | 842.4 | 919.4 |
| rest-posts-pretty † | 64.37 | 89.22 | 0.72× | 7.67 | 12.58 | 32.0 | 61.0 | 202.2 | 953.3 | 842.3 | 955.6 |
| rest-post-single † | 24.64 | 31.14 | 0.79× | 5.09 | 4.33 | 19.6 | 20.0 | 175.8 | 1,118 | 816.8 | 1,120 |
| rest-categories † | 26.12 | 32.95 | 0.79× | 3.56 | 3.12 | 15.0 | 12.0 | 172.4 | 1,187 | 816.7 | 1,190 |
| rest-index † | 22.45 | 31.73 | 0.71× | 2.59 | 1.43 | 12.0 | 8.0 | 178.5 | 1,348 | 822.8 | 1,350 |
| xmlrpc-listmethods † | 14.20 | 7.02 | 2.02× | 1.72 | 0.91 | 8.0 | 5.0 | 146.4 | 1,410 | 798.3 | 1,412 |
| admin-dashboard † | 65.00 | 80.47 | 0.81× | 11.16 | 9.54 | 46.0 | 46.0 | 187.9 | 1,390 | 854.9 | 1,392 |
| admin-options-general | 60.22 | 223.83 | 0.27× | 6.59 | 7.04 | 31.0 | 34.0 | 192.6 | 1,390 | 860.7 | 1,392 |
| robots-query † | 16.61 | 12.10 | 1.37× | 4.15 | 3.12 | 14.0 | 11.0 | 143.0 | 1,393 | 811.0 | 1,396 |
| robots-txt † | 15.34 | 11.12 | 1.38× | 3.93 | 3.10 | 14.0 | 11.0 | 139.8 | 1,394 | 810.2 | 1,397 |

## Cold start (median of 5)

Process launch → first HTTP 200 for `GET /wp-login.php` (PHP: php-fpm + Apache start, empty OPcache; RustFolio: process start incl. boot). Idle memory measured right after.

> Note: re-measured on 2026-12-09T00:07:42+0800 with `bench.py --coldstart-into` (load average 3.22); the values measured during the run are kept in results.json as coldstart_superseded.

| | PHP WordPress | RustFolio | speedup |
|---|---:|---:|---:|
| first 200 (ms) | 424.4 | 74.4 | 5.70× |
| 2nd request (ms) | 19.74 | 7.40 | 2.67× |
| idle PSS (MiB) | 60.1 | 36.1 | |
| idle RSS (MiB) | 239.6 | 38.4 | |

## Noise

* Load average at start [45.68, 33.44, 33.02], at end [17.8, 14.75, 13.6] (the end value includes the benchmark's own load).
* CPU used by other processes during measurements (system busy − stack − mysqld − oha − harness): median 1.5665 cores, max 10.951 cores. Per-measurement values are in `raw/*.json` (`foreign_cpu_cores`).
* 134 of 192 measurements had other processes using more than 1.0 cores or MySQL refused connections (marked † in the tables: at least one repetition of that row was noisy). The harness waited 1577.0 s in total for the machine to become quiet.
* MySQL connections refused server-wide (max_connections reached; the server is shared) during measurements: 769. Errors caused by this show up as HTTP 500 ("Error establishing a database connection") in the error-rate columns.

## Charts

![speedup](speedup.svg)

![throughput](throughput.svg)

![latency](latency.svg)

Raw data: `results.json` (medians), `raw/*.json` (every oha run incl. its full JSON output), `correctness.json`, `coldstart.json`, `system.json`.
