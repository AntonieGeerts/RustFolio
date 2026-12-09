# 01 — Database and request-path performance

Status: design / analysis (2026-12-09). Nothing under `crates/`, `web/` or `bench/` was changed for this
document. All numbers come from a scratch copy of the benchmark setup (see §1). The prototype patches in §2.6
were applied to a **copy** of the workspace only.

Related documents: [02 — caching and delivery](02-caching-and-delivery.md) covers the persistent object cache
and the page cache in depth. Here they appear only where they touch the DB layer. Admission control is also
covered as a security issue in [03](03-security-audit.md) S-04 and [04](04-security-hardening.md) F4. §3.3
proposes the worker/connection model those documents should build on.

---

## 0. Summary

**The main bottleneck is CPU and allocation work in Rust code, not SQL.** On `rest-posts`, RustFolio runs about
**500 M instructions and 837 k heap allocations (97 MB allocated) per request**, and about half of the CPU time
is spent in `malloc`/`free`. Most of that work copies `serde_json::Value` trees (`IndexMap<String, Value>`) and
recompiles regexes on every request.

The DB layer roughly doubles the number of round trips (a `COM_PING` before every statement) and misses some of
WordPress' cache priming. Fixing it is worthwhile, but it is the smaller share of the cost.

Key evidence:

| finding | evidence | fix size |
|---|---|---|
| `options-general.php` costs ~1.35 G instructions per request: **2,443 `Regex::new` calls in `get_post_mime_types()`** (one regex per extension × mime pattern), 71 % of the request | callgrind; `rf-models/src/posts/counts.rs:219-220` | S: output-identical one-line fix; measured 4.0× faster |
| The logged-out bootstrap regression (0.73 → 4.7 ms) comes from **`get_file_data()` compiling 14 regexes per call, called twice per request** through `build_theme_env → wp_get_theme` | callgrind: 24 M of the 36 M instructions in bootstrap; `rf-l10n/src/l10n.rs:743-744` | S: `setup_theme` 7.9 ms → 0.7 ms (measured) |
| **A `COM_PING` before every query**: `mysql::Pool::get_conn()` pings when `check_health` is on (the default), and `Db` takes a pooled connection for every statement | `rf-core/src/db.rs:129,171-173`; `mysql-28.0.4/src/conn/pool/mod.rs:118,142-144`; proxy capture: 121 commands for 61 statements | S/M: measured −20 % latency on rest-posts at c=1 |
| rest-posts runs **61 statements vs PHP's 28** (PHP's figure excludes its 4 per-connection setup statements): author caches not primed (+14), `get_post_format()` bypasses the term cache (+20), revision counts N+1 (both sides), transient pairs not primed | query-by-query diff (§2.2); `rf-rest/src/controllers/posts.rs:832-848`, `rf-models/src/posts/formats.rs:60-79` | S |
| Memory 36 MiB → 1.1 GiB: **glibc malloc arenas** (one per blocking thread, up to 8×CPUs) keep their peak heap after the threads exit. There are up to 160 blocking threads at c=64, and each request has ~6 MB live / 97 MB churn | RSS stays at 1,116 MiB after the threads exit. `MALLOC_ARENA_MAX=2` caps RSS but makes requests 10× slower (lock contention). jemalloc plus 28 bounded threads: 435 MiB peak / 238 MiB idle | S |
| Unshared per-request derived data: theme.json merge (`wp_get_global_settings`, 13 %), REST route and schema registration (`create_initial_rest_routes`, 17–52 %), style-variation font faces in every admin page (34 % of options-general after the fix), capability checks that serialize the whole `WP_User` per `current_user_can` (169 calls, 15 %) | callgrind inclusive costs (§2.3) | M |

**Prototype.** Four tiny output-identical patches (regex caches in `get_post_mime_types` and `get_file_data`, a
borrow instead of a clone in `block_has_support`) plus jemalloc, no per-query ping and a 28-thread blocking
pool. The output was verified byte-identical apart from timestamps. Against PHP (php-fpm + OPcache), measured
in the same window at c=1:

| endpoint | PHP p50 / CPU ms | RustFolio today | RustFolio prototype | prototype vs PHP |
|---|---:|---:|---:|---:|
| rest-posts | 53.9 / 44.8 | 66.6 / 62.2 | **44.3 / 39.2** | 1.2× |
| options-general.php | 46.9 / 40.2 | 136.3 / 144.3 | **34.1 / 32.4** | 1.4× |
| `/?robots=1` (bootstrap-dominated) | 16.0 / 10.7 | 9.8 / 8.1 | **5.7 / 3.6** | 2.8× |

At c=64 the prototype served options-general at 259 req/s vs 63 today (PHP: 171 in the bench). Peak RSS was
380–435 MiB vs 1.1 GiB.

**How to reach 5–10× over PHP without a page cache** (§4):

1. Remove the copying: shared immutable data (`Arc`/`Rc`) instead of deep `Value` clones, typed caches, and
   app-level memoization of derived data (theme.json, theme headers, patterns, REST routes and schemas, block
   metadata). Target: rest-posts under 100 M instructions and 80 k allocations (−80 %).
2. Fewer round trips: one pinned connection per request with no pings, WordPress-equivalent cache priming,
   batched priming beyond what PHP does, and optionally the in-process persistent object cache from doc 02.
3. A bounded worker model with jemalloc: predictable memory, no tail-latency collapse, and a pool sized to
   the workers.

Projected result: rest-posts ~8–12 ms vs PHP ~54 ms (5×), ~4–6 ms with the memory object cache (≈10×).
Bootstrap-dominated pages ~1–1.5 ms vs PHP ~15 ms (10×). These are projections, not measurements; §4.3
explains how each part was estimated.

The ranked top-10 action list is in §6.

---

## 1. Method

### 1.1 Setup (scratch, now removed)

* Same data as the benchmark: `wp_ref` dumped into `rf_plan01_php` (URLs rewritten to `:8641`), then
  `bench/scripts/gen-content.php` (seed 20261208: 393 posts, 41 pages, 2,001 comments, 176 terms, 26 users) and
  a clone `rf_plan01_rs` (`:8642`), each with its own MySQL user. Both databases and users were dropped at the
  end.
* PHP: Apache `mpm_event` → php-fpm 8.3 (`pm=static` × 14, OPcache, JIT off) generated from
  `bench/templates/*`. php-fpm listened on TCP because the scratch path was too long for a Unix socket.
  RustFolio: a release build of the current tree (`target-plan-01/`, built 2026-12-09 00:19). wave-3 crates
  were not yet wired into the binary, so there is no front end.
* **SQL capture**: a small MySQL protocol proxy (`scratchpad/plan01/myproxy.py`, ~170 lines of Python, stdlib
  only). It logs every client command (packet sequence 0): `COM_QUERY` with its SQL, `COM_STMT_PREPARE` (it
  learns the statement id from `PREPARE_OK`), `COM_STMT_EXECUTE` with decoded parameters, `COM_PING`, and the
  round-trip time. Each side connected through its own proxy instance.
  * The `mysql` crate silently switches loopback TCP connections to the server's Unix socket (`prefer_socket`,
    `mysql-28.0.4/src/conn/mod.rs:369`). To capture RustFolio, the proxy listened on a non-loopback local
    address. *This also means RustFolio talks to MySQL over a Unix socket while PHP uses TCP*, which affects
    round-trip comparisons.
  * The counts match the bench's `performance_schema` numbers exactly (rest-posts 61/121, admin-dashboard
    46/92 …), which validates the proxy.
* **CPU**: `valgrind --tool=callgrind`, instrumentation toggled with `callgrind_control` around 3 warm requests
  per endpoint, so the counts are instructions per request (deterministic, unaffected by the busy machine).
  `perf` is not available on this WSL kernel.
* **Heap**: `valgrind --tool=dhat`. Boot alone is diffed against boot plus 4 requests to get per-request
  allocation volume.
* **Wall clock**: `oha`, always with both variants in the same time window. The machine's load average was
  5–23 throughout, so absolute ms are inflated; use the ratios.
* Bootstrap micro-benchmark: `crates/rustfolio/examples/bench_bootstrap.rs`, run against the scratch DB.

### 1.2 Reproduce

```bash
S=/tmp/claude-1000/-var-www-wprust/6181f51e-3083-4756-bb87-d7c4f172701a/scratchpad/plan01   # scripts kept there
# databases: see §1.1; then
$S/start.sh all                 # proxies :3417 (php) / 172.17.0.1:3418 (rs), php :8641, rs :8642
python3 -I $S/capture.py        # per-endpoint command logs → $S/caps/*.jsonl + summary table
python3 $S/diff.py rest-posts   # normalized query multiset diff
$S/load.sh <rs-pid> <url> <c> <secs> [cookie]   # oha + /proc CPU, RSS, threads
```

The proxy and capture scripts are worth adding to `bench/` (proposal B1, §3.8).

---

## 2. Findings

### 2.1 The DB layer (`rf-core/src/db.rs`)

**F-DB1 — A ping before every statement.** Every `Db` method calls `self.conn()` → `self.pool.get_conn()`
(`db.rs:171-173`, used by `get_results` `db.rs:184-194`, `query`, `execute` …). In mysql 28,
`Pool::get_conn()` calls `_get_conn(.., call_ping = true)`, which runs `conn.ping()` whenever
`PoolOpts::check_health()` is true (the default) and the connection was not freshly opened
(`mysql-28.0.4/src/conn/pool/mod.rs:118,142-144`). `Db::connect` does not change it (`db.rs:129`).

Captured on rest-posts: 61 statements + 60 `COM_PING` = 121 commands. The pattern holds on every endpoint
(login 8+8, dashboard 46+46, options-general 34+34). The bootstrap micro-benchmark measures a
`SELECT 1` round trip at 230 µs with the ping and 113 µs without (same window). With the ping removed (same
binary, `with_check_health(false)`), rest-posts p50 at c=1 went from 55–68 ms to 46–50 ms (two alternating
runs each), and process CPU from ~50 to ~43 ms (the ping costs syscalls in-process too).

**F-DB2 — No connection affinity per request.** Each statement takes and returns a pooled connection, so one
request's statements land on different connections. Consequences:

* Session state does not carry over between statements. `FOUND_ROWS()` has already been worked around three
  times: `get_results_with_found_rows` `db.rs:281-292`, `rf-models/src/users/query.rs:630`,
  `rf-models/src/comments/query.rs:142`. `LAST_INSERT_ID()`, `SET @var`, `SET SESSION`, temporary tables,
  `GET_LOCK()` and transactions issued through `db.query("START TRANSACTION")` silently break. Today no code
  does that, but WordPress plugins ported to Rust will. PHP has exactly one connection per request.
* The per-connection prepared-statement cache (mysql default 32 entries, `DEFAULT_STMT_CACHE_SIZE`) is spread
  over up to 64 connections, so a statement is prepared once per connection.

**F-DB3 — Pool sizing.** `PoolConstraints::new(1, 64)` (`db.rs:129`), while the HTTP side runs on tokio's
blocking pool (default up to 512 threads, `http_server.rs:126`). At c=64 the bench saw ~160 blocking threads
competing for 64 connections. MySQL here has `max_connections = 151`, shared with php-fpm (14), the
difftests and other engineers' suites, and the bench recorded 769 refused connections in one run. The pool
never shrinks (the mysql crate has no idle timeout) and has no acquire timeout: a request waits on a condvar
forever.

**F-DB4 — Prepared statements everywhere a parameter is bound.** `get_results(sql, params)` uses
`COM_STMT_PREPARE` + `COM_STMT_EXECUTE` (binary protocol). Without parameters it uses `COM_QUERY`
(`db.rs:188-192`). With a warm statement cache this costs one round trip per execute (no `PREPARE` was seen in
warm captures). The binary result decoding in `mysql_value_to_string` (`db.rs:89-104`) is correct for core
column types: DATETIME (including the zero date), integers, and `float_to_string` for FLOAT/DOUBLE. This is
**not a bottleneck today**. The risks are cold caches with 64 connections, statements whose text varies (IN
lists with placeholders) churning the 32-entry LRU with `PREPARE`/`CLOSE`, and server-side statement memory.
The recommendation (§3.1 P-DB4) is to measure prepares per request and raise `stmt_cache_size`. It is not to
switch protocols.

**F-DB5 — Row decoding allocates per cell and per column name.** `row_to_dbrow` (`db.rs:106-114`) builds an
`IndexMap<String, Option<String>>` per row, with a freshly allocated column-name `String` per cell, SipHash
inserts, and `from_utf8_lossy(..).into_owned()` copies. `SELECT * FROM wp_posts` with 10 rows means 230 name
allocations and 230 value copies, after which `Post::from_row` copies everything again. It is small in the
total (DHAT: `row_to_dbrow` is the largest *non-boot* allocation site per row; ~2 % of instructions), but it
is cheap to fix and sits on every query.

**F-DB6 — Connection setup.** RustFolio pools connections, so it does not pay PHP's per-request cost: PHP
spends TCP connect + auth + `SET NAMES` ×2 + `SELECT @@SESSION.sql_mode` + `SET SESSION sql_mode` + `INIT_DB`
= 6 round trips before its first query (captured). Pooling is an architectural advantage to keep.

### 2.2 Query counts, query by query

Statements per request (warm, second request; PHP excludes its 4 per-connection setup statements):

| endpoint | PHP | RustFolio | RustFolio commands (incl. pings) | main differences (RustFolio − PHP) |
|---|---:|---:|---:|---|
| login-page | 7 | 8 | 16 | transient value+timeout fetched separately (+1); `get_post(3)` as prepared vs text |
| rest-posts | 28 | 61 | 121 | **authors not primed: 8× `SELECT * FROM wp_users WHERE ID=?` + 8× usermeta (+14)**; **`get_post_format` 2× per post via raw SQL (+20)**; revision count per post (PHP: 10× `SQL_CALC_FOUND_ROWS` revision queries, RustFolio: 10× `COUNT(*)`, equal); transient pair (+1) |
| rest-post-single | 18 | 20 | 40 | post format ×2 (+2), transient pair (+1), revision count `COUNT(*)` vs WP_Query |
| rest-categories | 11 | 12 | 24 | transient pair (+1) |
| rest-index | 8 | 8 | 16 | — |
| xmlrpc-listmethods | 4 | 5 | 10 | transient pair (+1) |
| robots | 10 | 11 | 21 | transient pair (+1) |
| admin-dashboard | 41 | 46 | 92 | **user looked up by login twice + `session_tokens` twice** (auth cookie validated twice); `use_ssl`/`wp_use_ssl` fetched as single meta keys instead of the primed user meta (+4); option priming `IN (…)` missing (+5 single fetches vs 4 batched); **Activity widget: own `SELECT *` then `get_post()` per row without caching the rows (+6)** |
| admin-options-general | 27 | 34 | 68 | same auth/meta/option-priming pattern as the dashboard (+7) |

Root causes with code locations:

* **Q1 — REST collection skips author/parent priming.** PHP `WP_REST_Posts_Controller::get_items()` calls
  `update_post_author_caches()` and `update_post_parent_caches()` before the loop
  (`class-wp-rest-posts-controller.php:461-462`). `rf-rest/src/controllers/posts.rs:832-848` goes straight
  from the query to `prepare_item_for_response`, although `rf_query::query::update_post_author_caches` exists
  (`rf-query/src/query/posts.rs:128`). **Parity fix, −14 queries.**
* **Q2 — `get_post_format()` runs SQL.** PHP uses `get_the_terms($post, 'post_format')`, which is served from
  the object-term cache primed by `update_object_term_cache` (0 queries). `post_format_term_slugs()` issues a
  join per call (`rf-models/src/posts/formats.rs:60-69`), and `get_post_format`/`has_post_format` call it
  (lines 72-90). The REST controller calls it twice per post. **Parity fix, −20 queries.**
* **Q3 — Revision counts are N+1 on both sides** (`wp_get_latest_revision_id_and_total_count`,
  `rf-models/src/revisions.rs:337-360`: `COUNT(*)` and then a `PostQuery` for the latest ID). PHP does the
  same, so this is a beyond-PHP opportunity: prime counts and latest IDs for a whole collection in 1–2
  queries (§3.2 P-Q3).
* **Q4 — `get_transient`/`get_site_transient` fetch value and timeout separately.** WordPress primes both
  with one `wp_prime_option_caches([$transient_option, $timeout])` query (`SELECT option_name, option_value …
  IN (…)`). RustFolio: `rf-core/src/options.rs:478,631` → two `get_option` calls → 2 statements. This hits
  every request (`_site_transient_wp_theme_files_patterns-*`). Admin pages also miss
  `wp_prime_option_caches` for `update_core`/`update_plugins`/`update_themes`/`dismissed_update_core`.
  **Parity fix, −1 to −5 queries per request.**
* **Q5 — Auth runs twice per admin request and bypasses the user caches.** `SELECT * FROM wp_users WHERE
  user_login = ?` and the `session_tokens` meta query each run twice (determine_current_user at bootstrap,
  then again in `auth_redirect`). PHP caches the login → ID mapping (`userlogins` group) and the full user
  meta (`update_meta_cache('user')`), and then answers `get_user_meta($id,'session_tokens')`,
  `use_ssl` and so on from it. **Parity fix, −4 to −6 queries per admin request.**
* **Q6 — Rows loaded by custom SQL are not added to the post cache.** The dashboard Activity widget
  (`rf-admin/src/dashboard.rs`, `wp_dashboard_site_activity`) selects `wp_posts.*` and then calls `get_post`
  per ID, which runs `SELECT * FROM wp_posts WHERE ID = ? LIMIT 1` 5+1 times. PHP's `WP_Query` primes them.
  **Parity fix, −6 queries.**
* **Q7 — Repeated "not found" lookups** (`theme_switched`, `WPLANG`, `can_compress_scripts`, `db_upgraded`,
  `auto_core_update_failed` …) are the same in PHP: options that do not exist and are not autoloaded. Only a
  persistent notoptions cache (doc 02 §2) removes them (§3.2 P-Q7).
* **Front end** (PHP only, because RustFolio has no front controller yet): `/` = 30 statements, single post =
  45 (excluding setup). The visible pattern is **template-part and pattern lookups by `post_name`** (3–4×
  `SELECT wp_posts.ID … post_name IN (?) … wp_template_part`), the `wp_global_styles` lookup (2 queries),
  `get_adjacent_post` ×2, and comment threading (3 queries). rf-frontend should prime the same way, and should
  cache "theme has no user-customized template parts" per process (§3.2 P-Q8).

### 2.3 CPU hot spots

Instructions per request (callgrind, mean of 3 warm requests):

| endpoint | today | prototype (§2.6) | Δ |
|---|---:|---:|---:|
| rest-posts | 498 M | 284 M | −43 % |
| rest-post-single | 164 M | 89 M | −46 % |
| admin-options-general | **1,347 M** | 263 M | **−80 %** |
| admin-dashboard | 435 M | 287 M | −34 % |
| `/?robots=1` | 61 M | 25 M | −59 % |
| wp-login.php | 45 M | 17 M | −63 % |

**C1 — `get_post_mime_types()` compiles thousands of regexes**
(`rf-models/src/posts/counts.rs:217-228`). For each extension of each document/spreadsheet/archive group it
loops over all mime patterns and compiles `(?i)^({pat})$`: **7,329 `Regex::new` per 3 requests = 2,443 per
request, 2.80 G instructions out of 4.04 G**. It is called through
`rustfolio::glue::wave2::wire_admin → rf_media::js::wp_enqueue_media` on options-general and on any screen
that enqueues media (15 call sites of `wp_enqueue_media`/`get_post_mime_types` in the tree). This is the whole
"options-general costs 220 ms CPU" bench finding. A process-wide compiled-regex cache took the page from 136
to 34 ms at c=1 and from 63 to 259 req/s at c=64, with output identical apart from timestamps.

**C2 — `get_file_data()` compiles one regex per header** (`rf-l10n/src/l10n.rs:742-746`). That is 14 headers
per `style.css`, and `build_theme_env → wp_get_theme → WpTheme::construct` calls it twice per request. That
costs 24 M of the 36 M bootstrap instructions on a logged-out request, which **is the 0.73 → 4.7 ms bootstrap
regression**. With a regex cache, `setup_theme` callbacks went from 7,864 µs to 711 µs (mean over 125,
bench_bootstrap) and logged-out bootstrap from 5.4 to 2.7 ms p50. The deeper fix is not to construct
`WP_Theme` per request at all (§3.4 P-C3).

**C3 — Deep clones of `serde_json::Value` trees.** On rest-posts today, `IndexMap<String, Value>` clone + drop
is >60 % inclusive. Allocator self time is 50 % (`_int_malloc` 16 %, `_int_free` 12 %, `malloc` 8 %,
`malloc_consolidate` 5 %, `free` 4.5 %). The largest attributable sources:

| site | cost per rest-posts request | code |
|---|---:|---|
| `block_has_support` clones the block type's whole `supports` map for every lookup (1,370 calls/request) | ~44 M instr (9 %) | `rf-blocks/src/block_type.rs:469` |
| `wp_render_layout_support_flag` calls `wp_get_global_settings(ctx, &[], …)` per block, which deep-clones the merged settings out of the object cache (11 calls/request) | ~58 M (20 % after the prototype) | `rf-supports/src/layout.rs:807`, `rf-themejson/src/global_styles.rs:49-62` |
| `wp_get_global_settings` → `get_merged_data` computes theme.json per request (`ThemeJson::new`, `sanitize`, `remove_keys_not_in_schema`) | ~39 M (13 %) | `rf-themejson/src/resolver.rs` |
| REST server built per request: `create_initial_rest_routes` registers every controller and builds argument schemas | 85 M on rest-post-single (52 %), 53 M on rest-posts | `rf-rest/src/controllers/mod.rs:151`, `rf-rest/src/api.rs:53-69` |
| `PostsController::get_item_schema` rebuilt on every call (81 calls/request; PHP caches `$this->schema`) | ~21 M | `rf-rest/src/controllers/posts.rs` |
| `rf_rest::util::to_map` / `effective_block` / `rest_filter_response_by_context` clone maps | ~30 M | `rf-rest/src/util.rs`, `rf-supports/src/util.rs:359-370` |
| `ObjectCache::get` returns a deep clone, and `get_post_instance` then runs `serde_json::from_value::<Post>` on every `get_post` (482 gets/request) | ~10 M | `rf-core/src/cache.rs:18-27`, `rf-models/src/posts.rs:81-95` |

**C4 — Hook dispatch hashing.** `Hooks::list(tag)` runs 53 k times per rest-posts request. Each
`apply_filters` performs ~5 SipHash lookups: `local`, then `base`, the same two for `all`, plus `bump` of
`filters_done` (`rf-core/src/hooks.rs:45-56,80-85,234-241`). SipHash (`Hasher::write` + `hash_one`) is
**13 % of the instructions after the prototype**. Callers also build argument `Vec<Value>` (`json!`)
eagerly, even when no callback is attached.

**C5 — Capability checks.** On options-general, `current_user_can` runs 169 times per request. Each call
runs `wp_get_current_user`, which rebuilds the `User` from the cache, and `User::to_value_ctx`, which
serializes the whole user only to pass it to the `user_has_cap` filter
(`rf-models/src/capabilities.rs:439-470`, `rf-models/src/users.rs:351`). Together that is 41 M
instructions/request (16 % of the prototype's options-general).

**C6 — Admin header work that is identical for every request**:

* `wp_print_font_faces_from_style_variations` parses and sanitizes every style variation's JSON:
  88 M/request, 34 % of the prototype's options-general and 29 % of the dashboard
  (`rf-themejson/src/fonts.rs:24,317`).
* `WpScripts::get_highest_fetchpriority_with_dependents` recurses without memoization: 13,005 recursive
  calls, 30 M/request (`rf-assets/src/scripts.rs:566`).

**C7 — Bootstrap work that never changes between requests** (logged-out, after the C2 fix, bench_bootstrap
means):

| callback | cost |
|---|---:|
| `_register_theme_block_patterns` (reads and parses theme pattern files) | 0.6–1.7 ms |
| `create_initial_theme_features` | 0.5–0.9 ms |
| `is_blog_installed` / alloptions load + unserialize | 0.43 ms (one SQL) |
| `check_theme_switched` | 0.16–0.37 ms |

In addition, `create_initial_taxonomies` and the rewrite state rebuild (`rf_rewrite::state::ensure`, 0.4 MB
allocated per request) run on every request.

**C8 — Allocation volume** (DHAT, boot diffed against boot + 4 requests, glibc build):

| | allocated / request | allocations / request | live peak above boot |
|---|---:|---:|---:|
| rest-posts | **96.8 MB** | **837 k** | ~6–8 MB |
| `/?robots=1` | 18.2 MB | 97 k | ~1 MB |
| boot | 101.6 MB total, 16.5 MB retained | 540 k | — |

For comparison, PHP WordPress' `memory_get_peak_usage()` for a REST collection of 10 posts is typically
~8–10 MB, with refcounted copy-on-write arrays. Rust is doing far more deep copies than PHP's engine.

### 2.4 Memory growth per worker thread

* **Mechanism.** `spawn_blocking` (`http_server.rs:126`) grows tokio's blocking pool on demand (default max
  512; idle threads exit after 10 s). glibc gives each new thread an arena, up to 8 × 14 = 112. Every arena
  grows to the per-request peak of whatever ran on it (6–8 MB live plus fragmentation from 837 k allocations),
  and glibc does not return arena memory to the OS.
* **Evidence, one run each.**
  * Today: rest-posts c=64 → 87–90 threads, 761–785 MiB. Then categories and robots → 157 threads,
    1,079–1,124 MiB. **12 s after the load: 15 threads, 1,063–1,116 MiB still resident.**
  * `MALLOC_ARENA_MAX=2`: peak 491–595 MiB, but requests become **10× slower** (rest-posts 115 → 8.5 req/s;
    CPU 108 → 1,143 ms/req) because malloc is half of all CPU work and now contends on 2 locks. Arenas are
    therefore the mechanism, and capping them is not the fix.
  * jemalloc (prototype, unbounded pool): peak 849–982 MiB, **idle after load 454 MiB**, CPU per request −35 %.
  * jemalloc + `max_blocking_threads(28)`: **peak 336–435 MiB, idle after load 238 MiB**, 43 threads,
    throughput equal or better (rest-posts 210 vs 205 req/s, robots 1,920 vs 1,696, options-general 259 vs
    239), and **lower p99** (rest-posts 378 vs 494 ms; categories 115 vs 183 ms).
* **What it is not.** There are no `thread_local!` caches in the code base (`grep` finds one, in a test),
  and no leak (memory plateaus, and the App's own retained heap is 16.5–19 MB). The `Ctx`/`App` cloning is
  cheap: `Ctx::new` costs 0.2 µs, and the hooks are copy-on-write over an `Arc` base.

### 2.5 Smaller observations

* `Served::current()` takes a `Mutex` (`reload`) and an `RwLock` on **every** request, static files included
  (`http_server.rs:37-53`). The mutex is only needed while in no-config mode. It is a contention point at
  20–30 k static req/s.
* `static_path()` calls `is_file()` (a blocking `stat`) on the async worker (`http_server.rs:213-217`).
  Doc 02 §4.1 redesigns static serving.
* The workspace has **no `[profile.release]`**: no LTO, `codegen-units = 16`, `panic = unwind` (needed for
  `catch_unwind`). Thin/fat LTO with `codegen-units = 1` typically gives 5–15 % on this kind of code.
* `regex`/`fancy_regex` compiled inside functions: 20+ sites (`rg 'Regex::new' crates/*/src | grep -v
  Lazy`). Some are per call in hot paths: `rf-query/src/post_template.rs:205,211,340` (7 per request on
  rest-posts) and `rf-supports/src/layout.rs:1248,1274` (classic themes, per group block).

### 2.6 Prototype validation (scratch copy only)

Patches, about 40 lines in total:

1. `get_post_mime_types`: a process-wide `Mutex<HashMap<String, Option<Arc<Regex>>>>` cache.
2. `get_file_data`: the same cache, keyed by pattern.
3. `block_has_support`: borrow `bt.supports`, call `wp_array_get` on the sub-value, no clone.
4. `Db::connect`: `.with_check_health(env RF_NO_PING unset)` and pool max from `RF_POOL_MAX`.
5. `main.rs`: `tikv-jemallocator` (already in the local cargo registry, 0.7.0) as `#[global_allocator]`
   behind a feature, plus a runtime builder with `max_blocking_threads` from `RF_MAX_BLOCKING`.

Output: rest-posts, rest-post-single, categories, wp-login, robots and the REST index were byte-identical
(md5). options-general differed only in the two timestamps (`userSettings.time`, "Universal time is").

---

## 3. Proposals

Legend:

* **Parity**: *neutral* means no output change, so it can ship unconditionally (the difftests must stay
  identical). *switch* means the change is observable and goes behind configuration, off when
  `RUSTFOLIO_PARITY` is true.
* **Effort**: S ≤ 1 day, M ≤ 1 week, L > 1 week (one engineer).

### 3.1 DB layer (`rf-core/src/db.rs` → `rf-core/src/db/`)

**P-DB1 — Request-pinned connection, no per-statement ping** (impact: −50 % round trips on every page; also a
correctness fix for F-DB2).

```rust
// rf-core/src/db/mod.rs
pub struct Db {
    pool: Arc<DbPool>,              // own pool (P-DB2) or mysql::Pool with check_health(false)
    lease: Option<Rc<RefCell<Lease>>>, // Some(..) for a request handle; None for the App/boot handle
    pub prefix: String, /* … unchanged public fields … */
}
struct Lease { conn: Option<PooledConn>, statements: u32 }

impl Db {
    /// Called by `Ctx::new`: a request-scoped handle sharing the pool.
    pub fn for_request(&self) -> Db;
    fn conn(&self) -> RfResult<ConnGuard<'_>> {
        // 1. request handle: borrow the leased connection (lazily acquired on the first statement);
        //    if it is already borrowed (re-entrant `with_conn`), fall back to a temporary pool connection
        // 2. app handle: plain pool checkout (no ping, see P-DB2)
    }
}
impl Drop for Lease { fn drop(&mut self) { /* return to pool; ROLLBACK if a transaction is still open */ } }
```

* `Ctx::new` (`rf-core/src/app.rs:199-222`) stores `app.db.as_ref().map(Db::for_request)`. `Ctx` is
  single-threaded, so `Rc<RefCell<…>>` is enough. `Db` stays `Clone`; crates keep calling `ctx.db()`
  unchanged.
* `FOUND_ROWS()`, `LAST_INSERT_ID()`, `SET`, temporary tables and `START TRANSACTION … COMMIT` issued as
  ordinary queries now behave like `$wpdb`. The three `FOUND_ROWS` workarounds keep working.
* Health check: no ping on checkout. If the **first** statement of a lease fails with a connection error
  (CR 2006/2013, IO), drop the connection and retry once on a fresh one. Nothing has run on it yet, so a retry
  cannot duplicate a write. Errors on later statements surface as they would in PHP. Optionally ping only
  when the connection was idle longer than `RUSTFOLIO_DB_PING_IDLE` (default 30 s, below MySQL's
  `wait_timeout`).
* Impact: rest-posts 121 → 61 commands now, ~20 after the Q-fixes. Measured −15–20 % latency at c=1 on
  rest-posts from the ping alone.
* Risk: low. A long-running request holds its connection, as in PHP; P-RT1 sizes the pool to the workers.
* Effort: **S** for `with_check_health(false)` plus first-statement retry. **M** with pinning.
* Parity: **neutral**.

**P-DB2 — Own small pool with sizing, timeouts and metrics** (replaces `mysql::Pool`; ~250 lines). It does not
need a new dependency: `mysql::Conn` plus `parking_lot::Mutex<VecDeque<IdleConn>>` + `Condvar`.

* `max = RUSTFOLIO_DB_POOL_MAX`, default = worker count (P-RT1), never above `max_connections/2` as read at
  boot (`SELECT @@max_connections`). Start with 1–2 connections.
* `acquire_timeout = RUSTFOLIO_DB_ACQUIRE_TIMEOUT` (default 10 s). On timeout the request fails with WordPress'
  "Error establishing a database connection" page (503), not an unbounded wait.
* LIFO reuse: hot connections, warm statement caches, and idle connections age out. Idle connections close
  after `RUSTFOLIO_DB_IDLE_TIMEOUT` (default 60 s), down to `min`.
* Metrics on `Db::stats()`: statements, round trips, prepares, rows, bytes, checkout wait, in-use
  connections. These feed Server-Timing (P-OBS1) and the query-count tests (B2).
* Optional per-worker connection affinity: with P-RT1's fixed worker threads, each worker keeps "its"
  connection across requests, like php-fpm with persistent connections, but safe (see P-DB1's reset
  rules).
* Effort: **M**. Parity: **neutral**.

**P-DB3 — Cheaper rows** (`DbRow` API kept: `s()`, `get()`, `u64()`, `to_value()`, `.0` iteration):

```rust
pub struct DbRow { cols: Arc<Columns>, vals: Vec<Option<Box<str>>> }   // Columns = names + FxHashMap<name, idx>
```

* One `Arc<Columns>` per result set instead of a name `String` per cell. A value moves out of `mysql::Row`
  when it is valid UTF-8 (`String::from_utf8(vec)` without copying), with a lossy fallback.
* Code that matches on `row.0` (an `IndexMap`) needs a small migration: provide `iter()` and a deprecated
  `as_map()`.
* Impact: −2–4 % CPU, −~25 % allocations on query-heavy pages. Effort: **S–M**. Parity: **neutral**.

**P-DB4 — Prepared statements: keep them, measure and tune.**

* Set `stmt_cache_size` to 256 (`OptsBuilder::stmt_cache_size`).
* Count `PREPARE`s per request in `Db::stats` (P-DB2).
* Use the text protocol for statements whose SQL text embeds variable-length IN lists. They already are text
  today (`IN (1,74,…)` built with `placeholders()` or literals).
* Do not switch to client-side escaping as a perf measure: the risk is not worth a gain we have not measured.
* Effort: **S**. Parity: **neutral**.

**P-DB5 — Write batching in transactions (opt-in).** Saving a post runs 20–40 autocommit writes. With the
default `innodb_flush_log_at_trx_commit=1` and the binary log on, each one is a durable commit (fsync).

* Proposed: `Db::batch(|| …)` around `wp_insert_post`/`wp_update_post`/`update_option` bursts, which commits
  once and never rolls back (on error, commit what ran, matching PHP's partial-write semantics).
* Gated by `RUSTFOLIO_DB_WRITE_BATCHING` (default off at first). Readers see the batch atomically instead of
  partially, which is a (benign) behaviour change.
* Risk: lock duration if a hook does slow I/O inside the batch, so end the batch before `save_post`-style
  actions that are not DB-only.
* Impact: admin saves and imports 2–5× faster on fsync-bound disks. Effort: **M**. Parity: **switch**.

### 3.2 Query reduction (WordPress-equivalent priming first, then beyond PHP)

| id | change | where | queries saved | parity | effort |
|---|---|---|---|---|---|
| P-Q1 | call `update_post_author_caches` + `update_post_parent_caches` in `get_items` before the loop | `rf-rest/src/controllers/posts.rs:832` | rest-posts −14 | neutral (restores PHP's sequence) | S |
| P-Q2 | `get_post_format`/`has_post_format` via `get_the_terms(post,'post_format')` (object-term cache) | `rf-models/src/posts/formats.rs:60-90` | rest-posts −20, single −2, front archives −N | neutral | S |
| P-Q4 | `get_transient`/`get_site_transient`: prime `[value, timeout]` in one `IN` query; add `wp_prime_option_caches` / `wp_prime_site_option_caches` and use them where WordPress does (update checks, admin) | `rf-core/src/options.rs:478,631` | −1 every request, −4 on admin | neutral | S |
| P-Q5 | user cache parity: `userlogins`/`useremail`/`userslugs` ID maps; `get_user_meta` served from `update_meta_cache('user')`; validate the auth cookie once per request (memoize `determine_current_user`) | `rf-models/src/users.rs`, `rf-auth/src/authenticate.rs` | admin −4..−6 | neutral | S–M |
| P-Q6 | rows fetched with custom `SELECT *` go into the post cache (`cache_add_post`) before `get_post` per row; audit similar sites (`rg "SELECT \* FROM .*posts"`) | `rf-admin/src/dashboard.rs` + audit | dashboard −6 | neutral | S |
| P-Q3 | **beyond PHP**: `prime_revision_counts(ids)` → `SELECT post_parent, COUNT(*), MAX(ID) … WHERE post_parent IN (…) AND post_type='revision' AND post_status='inherit' GROUP BY post_parent`, plus one query for the latest ID by `(post_date DESC, ID DESC)` per parent (window function on MySQL 8 / MariaDB 10.2+, fallback per post). Used by REST collections. | `rf-models/src/revisions.rs` + `rf-rest` | rest-posts −8 | neutral (output identical) | S–M |
| P-Q7 | **beyond PHP**: persistent notoptions/alloptions in the in-process object cache. Removes the alloptions query and the "does not exist" option lookups. | doc 02 §2 | −5..−8 every request | switch (persistent object cache mode) | — (doc 02) |
| P-Q8 | **beyond PHP**: per-process memo "template parts and templates customized in the DB for theme X" (`wp_template`/`wp_template_part` post_name set), invalidated by RustFolio writes to those post types, so front-end template resolution skips the 3–4 `post_name IN (…)` lookups | rf-theme / rf-frontend | front −3..−5 | switch if external writers are possible, else neutral | M |
| P-Q9 | **beyond PHP**: multi-statement batching for independent priming queries (posts + meta + terms + users of one collection in one round trip, `CLIENT_MULTI_STATEMENTS` on a dedicated code path, never with user input in SQL) | `Db::get_results_multi(&[&str])` | −3..−4 round trips per collection | neutral | M |

After P-Q1, Q2, Q4, Q6: rest-posts goes 61 → ~26 statements and admin pages land at or below PHP. Adding
P-Q3 and P-Q7 brings rest-posts to ~12. Q3 and Q9 are where RustFolio can beat WordPress itself without any
cache.

### 3.3 Concurrency, workers, memory (`crates/rustfolio/src/{main,http_server}.rs`)

**P-RT1 — Fixed worker pool + bounded queue** (replaces unbounded `spawn_blocking`).

```rust
// rustfolio::workers
pub struct Workers { tx: crossbeam_channel::Sender<Job> /* or std::sync::mpsc */, permits: Arc<tokio::sync::Semaphore> }
// N = RUSTFOLIO_WORKERS (default: available_parallelism * 2, min 4, max 64)
// queue = RUSTFOLIO_MAX_QUEUE (default 1024); wait = RUSTFOLIO_QUEUE_TIMEOUT (default 30 s) → 503 + Retry-After
async fn run(&self, job: impl FnOnce() -> Response + Send) -> Response;
```

* Worker threads are named (`rf-worker-N`), have a fixed stack size, and live for the whole process.
  Optionally each keeps a DB connection (P-DB2 affinity) and thread-local scratch buffers.
* Measured proxy (`max_blocking_threads(28)`): peak RSS −55 %, idle −48 %, p99 −23–37 %, throughput equal or
  better.
* Coordinate with doc 04 F4 and doc 03 S-04 (admission control and timeouts). This proposal provides their
  mechanism. Under parity mode the 503 is irrelevant to the difftests (they run at concurrency 1).
* Effort: **S** (`max_blocking_threads` + a semaphore) / **M** (dedicated workers with affinity).
* Parity: **neutral** for output. The overload behaviour (503 instead of an ever-growing queue) is
  configurable.

**P-RT2 — jemalloc (or mimalloc) as the global allocator.**

* `tikv-jemallocator` is already in the local registry: new workspace dependency, `#[global_allocator]` in the
  binary only.
* Settings: `background_thread:true,dirty_decay_ms:1000,muzzy_decay_ms:0` (via `malloc_conf` or
  `_RJEM_MALLOC_CONF`) so idle memory goes back to the OS within ~1 s.
* Measured: allocator share of instructions 50 % → 26 %. The prototype's −35–45 % CPU per request on
  rest-posts is partly this and partly the regex fixes.
* Risk: build adds a C compile step (jemalloc-sys, ~30 s). Keep a feature to fall back to the system
  allocator (musl or other targets).
* Effort: **S**. Parity: **neutral**.

**P-RT3 — Release profile.** Add `[profile.release] lto = "thin"` (or `"fat"`), `codegen-units = 1`,
`debug = "line-tables-only"` (profiles become readable; binary size +~10 %), `panic = "unwind"` (keep). Keep a
`profile.release-fast-build` for engineers. Expected 5–15 % CPU. Effort: **S**. Parity: **neutral**.

**P-RT4 — Lock-free `Served::current()`.**

* `ArcSwap<App>` (`arc-swap` 1.9.5 is already in Cargo.lock) plus an `AtomicBool` "reload pending" checked
  before touching the mutex.
* Static requests must not touch any lock: resolve static paths before `current()`, or take
  `web_root` from a separate `Arc<Path>`.
* Effort: **S**. Parity: **neutral**.

### 3.4 CPU: stop recomputing and stop copying

**P-C1 — Regex hygiene (immediate).**

* Fix `get_post_mime_types`: split the alternation patterns `a|b|c` and compare with
  `eq_ignore_ascii_case` when the pattern is a plain alternation of literals (the core table and nearly all
  plugin additions are). Fall back to a cached compiled regex otherwise.
* Fix `get_file_data`: cache the compiled regex per header name in a `LazyLock<Mutex<HashMap>>`, or build one
  `RegexSet`/single-pass header scanner.
* Fix `post_template.rs:205,211,340` with `LazyLock`.
* Add a CI check that flags `Regex::new(` outside `LazyLock`/`OnceLock`/caches (a grep script, plus clippy's
  `regex_creation_in_loops` where it applies).
* Impact (measured): options-general −80 % instructions, bootstrap −60 %. Effort: **S**. Parity: **neutral**.

**P-C2 — Shared, typed per-request cache values.** Today `ObjectCache` stores `Value` and returns deep clones
(`rf-core/src/cache.rs:18-27`), and `get_post` re-deserializes a `Post` from that `Value` every time
(`rf-models/src/posts.rs:81-95`).

```rust
pub enum CacheVal { Json(Rc<Value>), Any(Rc<dyn Any>) }
impl ObjectCache {
    pub fn get_rc(&mut self, key: &str, group: &str) -> Option<Rc<Value>>;          // no clone
    pub fn get_typed<T: 'static>(&mut self, key: &str, group: &str) -> Option<Rc<T>>; // Post, User, Term, meta maps
    pub fn set_typed<T: 'static>(&mut self, key: &str, v: Rc<T>, group: &str);
    pub fn get(&mut self, key: &str, group: &str) -> Option<Value>;                  // unchanged (clones; for plugins)
}
```

* `get_post_rc(ctx, id) -> Option<Rc<Post>>` becomes the primitive; the existing `get_post` clones the
  struct (cheap compared with Value → Post deserialization) until callers migrate.
* Do the same for `get_userdata`/`wp_get_current_user` (memoize the current user's `Rc<User>` per request),
  term objects and meta arrays (`Rc<IndexMap<String, Vec<String>>>`).
* Groups and keys use `FxHashMap` (`foldhash` is already in Cargo.lock).
* WordPress semantics are preserved: PHP's runtime cache also returns copies of arrays/objects; any code that
  mutates the result now does `Rc::make_mut`/clone at that point.
* Impact: −10–15 % on REST/front pages, larger on admin list tables. Effort: **M**. Parity: **neutral**.

**P-C3 — App-level memoization of derived, request-independent data.** A new `rf_core::memo`:

```rust
pub struct Memo<K, V> { map: RwLock<FxHashMap<K, (Token, Arc<V>)>> }
// Token = what the value depends on: theme stylesheet+template, file mtimes (checked ≤ 1/s, or never unless
// WP_DEVELOPMENT_MODE=theme), relevant option values (from this request's alloptions), and the
// hook "fingerprint" of the filters that can change it.
impl<K, V> Memo<K, V> { pub fn get_or_build(&self, ctx: &Ctx, key: K, token: Token, f: impl FnOnce() -> V) -> Arc<V>; }
```

**Hook-semantics rule.** If any *request-local* callback (added after `AppBuilder::freeze`) is attached to a
filter the value depends on, bypass the memo and compute exactly as WordPress does. `Hooks` already tracks
per-tag local modification stamps (`versions`, `rf-core/src/hooks.rs:50`). Callbacks registered at boot are
part of the frozen base, so their effect is the same for every request and can be memoized. *Exception*: boot
callbacks that read request state (the current user, the URL). Those must declare it (`HookEntry::volatile`)
or mark the hook non-memoizable.

| memo | replaces (per request today) | cost removed |
|---|---|---|
| `WpTheme` objects (headers, dirs, patterns list) keyed by stylesheet + `style.css` mtime | `wp_get_theme`, `get_file_data` ×2 | bootstrap −24 M instr |
| theme pattern registrations (parsed `patterns/*.php` → `Arc<[Pattern]>`) | `_register_theme_block_patterns` | 0.6–1.7 ms |
| theme features / supports defaults | `create_initial_theme_features` | 0.5–0.9 ms |
| theme.json: core + theme + style variations parsed and sanitized; the merged data keyed by (theme, user `wp_global_styles` post id + `post_modified`) | `get_merged_data`, `get_style_variations`, font faces | rest-posts −39 M; admin −120 M |
| block type `supports` digest: precomputed `SupportFlags` bitset + `Arc<Map>` per block type | `block_has_support` | rest-posts −44 M → ~0 |
| REST route table + argument schemas for core controllers (P-C4) | `create_initial_rest_routes` | single −85 M, collection −53 M |
| default taxonomies/post types objects, rewrite rules parse (`rf_rewrite::state::ensure`) | per-request rebuild | 1–2 M instr + 0.4 MB alloc |

Effort: **M** for the framework plus the first three memos; **L** for all of them. Parity: **neutral** by
construction (the bypass rule).

**P-C4 — REST server: core routes registered once.** Split `create_initial_rest_routes` into:

* (a) a frozen `Arc<RouteTable>` (handlers, compiled regexes, argument specs, schema builders) built on the
  first request and memoized with the post-type/taxonomy registry versions;
* (b) the per-request `rest_api_init` action, which still fires (so `did_action('rest_api_init')` and plugin
  callbacks behave as in WordPress) and *clones the table cheaply* (`Arc` + an overlay for routes plugins
  register).

Cache `get_item_schema()` per controller per request, as PHP's `$this->schema` does, applying the
`rest_{post_type}_item_schema` filter exactly where PHP does (before caching). Effort: **M**. Parity:
**neutral**.

**P-C5 — Cheaper hooks.**

* Use `FxHashMap`/foldhash for `Hooks` (`base`, `local`, `versions`, `*_done`).
* Cache `has_all` (is anything on the `all` hook) as a bool, so `apply_filters` skips two lookups.
* Add a lazy-argument API used in hot paths:
  `apply_filters_with(ctx, tag, value, || args)` / `do_action_with(ctx, tag, || args)` builds the
  `Vec<Value>` only when a callback exists.
* Later: intern tag strings at registration (`HookId(u32)`) for the hottest 200 tags.
* Impact: −8–12 % of instructions (hashing is 13 % after the prototype). Effort: **S** (hasher + `all` flag)
  / **M** (lazy args across hot call sites). Parity: **neutral**.

**P-C6 — Capabilities.**

* Memoize the current user's `Rc<User>` and its `allcaps` per request (invalidated on `set_current_user`, role
  or cap changes).
* Pass the `User` to the `user_has_cap` filter only when a non-core callback is attached (core's
  `wp_maybe_grant_*` callbacks run natively).
* Memoize `map_meta_cap` results for argument-less caps per request.
* Impact: options-general −15 %. Effort: **S–M**. Parity: **neutral**.

**P-C7 — Asset printing.** Memoize `get_highest_fetchpriority_with_dependents` per handle within one
`do_items` pass. Precompute the static dependency graph of core scripts and styles at boot (it is already
built at boot as `register_core_block_style_handles`). Effort: **S**. Parity: **neutral**.

**P-C8 — Reduce `Value` traffic in block rendering.**

* `effective_block`/`ParsedBlockStack` keep `Rc<Value>` instead of cloning blocks.
* `wp_render_layout_support_flag` reads settings through `Rc` (P-C2) instead of a full clone per block.
* `Block::render_with` passes `&Value` attributes.
* Long term: typed `BlockAttrs` for core blocks.
* Effort: **M–L**. Parity: **neutral**.

### 3.5 Front end (when rf-frontend lands)

* Port WordPress' priming one-to-one (`update_post_caches`, `update_post_author_caches`,
  `update_post_parent_caches`, `update_post_thumbnail_cache`, `wp_queue_posts_for_term_meta_lazyload`, comment
  priming), then apply P-Q3, P-Q8 and P-Q9.
* Gate every new front-end route with a **query-count test** (B2), so it never exceeds PHP's count (30 for
  `/`, 45 for a single post, from the PHP captures).

### 3.6 Observability for performance

**P-OBS1 — Server-Timing and query log.**

* Behind `RUSTFOLIO_SERVER_TIMING` (off in parity mode): a `Server-Timing: db;dur=…;desc="N queries",
  boot;dur=…, render;dur=…` header.
* `SAVEQUERIES`-compatible: when the WordPress constant `SAVEQUERIES` is true, record `(sql, time, caller
  hook)` like `$wpdb->queries`, for a future Query Monitor-like admin panel.
* Effort: **S–M**. Parity: **switch** (Server-Timing only; `SAVEQUERIES` is WordPress behaviour).

### 3.7 What not to do

* Do not use `MALLOC_ARENA_MAX`: measured 10× slower.
* Do not switch to `SQL_CALC_FOUND_ROWS` → `COUNT(*)` rewriting. The SQL text is visible to `found_posts_query`
  and `posts_request` filters, and the gain on MySQL 8 is small for LIMIT 10 queries.
* Do not use per-request async DB. Handlers are synchronous by design (ARCHITECTURE.md). The win comes from
  fewer round trips, not from overlapping them. Batching (P-Q9) and prefetching alloptions while the HTTP
  body is read are the only overlap worth doing.

### 3.8 Benchmark and test tooling (proposals for the bench owners)

* **B1** — add the MySQL logging proxy (`myproxy.py`) and `capture.py`/`diff.py` to `bench/scripts/` as
  `sql-capture`: query-by-query diffs per endpoint, written to `results/<ts>/sql/`.
* **B2** — **query-count and allocation-count regression tests** (deterministic, independent of machine
  load):
  * a test in `crates/rustfolio/tests/` boots the app on a `test_builder` DB with the bench content
    generator's data;
  * it runs each bench endpoint twice and asserts `Db::stats().statements ≤ budget` (budget = PHP's count
    from the capture, then ratcheted down);
  * a counting `#[global_allocator]` wrapper in that test binary asserts `allocations ≤ budget`.
* **B3** — an instructions-per-request job (callgrind, 3 requests per endpoint) in the nightly bench. The
  bench machine is shared and loaded, so instruction counts are the only stable CPU metric there.

---

## 4. Path to 5–10× faster than PHP on DB-heavy pages (no page cache)

### 4.1 Where PHP spends its time (rest-posts, same window)

PHP: ~54 ms p50, 45 ms CPU in php-fpm + Apache, 34 round trips including connection setup (TCP + auth + 5
setup statements). PHP's advantage is refcounted copy-on-write arrays, so "copies" are free. RustFolio
currently performs those copies for real, deep and allocated. That cost must go before Rust's raw speed shows.

### 4.2 The three levers

1. **CPU (largest).** Make the hot path copy-free (P-C2, P-C8), memoize request-independent derived data
   (P-C3, P-C4), cheap hooks (P-C5), jemalloc (P-RT2), LTO (P-RT3).
   * Target: rest-posts ≤ 100 M instructions (today 498 M, prototype 284 M) and ≤ 80 k allocations (today
     837 k).
   * At the measured ~7–8 ns per 1,000 instructions on this machine, that is **~8–12 ms CPU**. The
     PHP-identical do_blocks/wpautop/kses work that remains is ~60 M of it.
2. **Round trips.** Pinned connection without pings (P-DB1), parity priming (P-Q1, Q2, Q4, Q5, Q6) and
   beyond-PHP priming (P-Q3, P-Q9) give rest-posts **≈ 12–15 statements in ≈ 8–10 round trips** vs PHP's
   34. That is ~1–2 ms of DB wait on a local socket, against ~5–6 ms for PHP.
   * With the in-process persistent object cache (doc 02 §2, `RUSTFOLIO_OBJECT_CACHE=memory`), a warm
     rest-posts needs **1–3 statements** (the main `WP_Query` ID query, `FOUND_ROWS`, and nothing else).
   * This mode is behind configuration because transients then live in the cache, as with any WordPress
     persistent object cache drop-in.
3. **Concurrency.** Fixed workers with pinned connections and jemalloc (P-RT1, P-RT2) keep latency flat up to
   the worker count. RustFolio has no per-request bootstrap compile step (PHP's OPcache still re-executes
   `wp-settings.php` every request), so under load the gap widens: PHP's 14 workers each pay ~10 ms of
   bootstrap per request; a RustFolio worker pays ~1 ms.

### 4.3 Projection (to be verified after each step; instruction counts are the tracking metric)

| endpoint | PHP p50 | RF today | after phase 1 (S items) | after phase 2 (M items) | + memory object cache |
|---|---:|---:|---:|---:|---:|
| rest-posts | 54 ms | 67 ms | ~35 ms (1.5×) | ~10 ms (5×) | ~5 ms (≈10×) |
| options-general | 47 ms | 136 ms | ~28 ms (1.7×) | ~8 ms (6×) | ~5 ms (9×) |
| login / robots (bootstrap-bound) | 14–16 ms | 7–10 ms | ~4 ms (4×) | ~1.5 ms (10×) | ~1 ms |
| admin dashboard | 55 ms | 61 ms | ~38 ms | ~12 ms (4.5×) | ~7 ms (8×) |

How the projections were built:

* Phase 1 = §2.6 prototype measurements plus P-Q1/Q2/Q4 (query removal measured by capture; each removed
  round trip ≈ 0.11–0.2 ms here).
* Phase 2 = removing the attributed instruction costs of §2.3 (C3–C7). This assumes each memoized or
  borrowed path falls to ≤ 10 % of its current cost.
* Memory object cache = minus the remaining statements and the alloptions unserialize.

---

## 5. Parity and configuration summary

Parity-neutral (ship unconditionally; difftests must stay byte-identical): P-DB1–4, P-Q1–6, P-Q3, P-Q9,
P-RT1 (output), P-RT2–4, P-C1–8, B1–B3.

Behind configuration (all off when `RUSTFOLIO_PARITY` is true):

| setting | default | effect |
|---|---|---|
| `RUSTFOLIO_DB_POOL_MAX` | workers | max MySQL connections |
| `RUSTFOLIO_DB_ACQUIRE_TIMEOUT` | 10 s | wait for a connection, then a DB-error page |
| `RUSTFOLIO_DB_PING_IDLE` | 30 s | ping only connections idle longer than this |
| `RUSTFOLIO_WORKERS` / `RUSTFOLIO_MAX_QUEUE` / `RUSTFOLIO_QUEUE_TIMEOUT` | 2×CPU / 1024 / 30 s | admission control (503 + `Retry-After` when exceeded) |
| `RUSTFOLIO_DB_WRITE_BATCHING` | off (opt-in) | P-DB5 |
| `RUSTFOLIO_OBJECT_CACHE` | see doc 02 | persistent object cache; enables P-Q7, P-Q8 |
| `RUSTFOLIO_SERVER_TIMING` | off | P-OBS1 header |

Operational settings (pool, workers, timeouts) do not change response bodies. Parity mode only pins the
values the difftests need: workers ≥ 1, no 503 under the difftest's sequential load.

---

## 6. Top 10 actions (ranked by impact ÷ effort)

| # | action | where | impact (evidence) | effort | parity |
|---|---|---|---|---|---|
| 1 | **Regex hygiene**: fix `get_post_mime_types` (2,443 compiles/request) and `get_file_data` (28/request), lint the rest | `rf-models/src/posts/counts.rs:217-228`, `rf-l10n/src/l10n.rs:742-746`, `rf-query/src/post_template.rs:205,211,340` | options-general 136 → 34 ms (4×, measured); bootstrap `setup_theme` 7.9 → 0.7 ms | S | neutral |
| 2 | **No per-statement ping** (`with_check_health(false)` + retry once on the first statement) | `rf-core/src/db.rs:129,171` | −50 % round trips; rest-posts −15–20 % latency (measured) | S | neutral |
| 3 | **jemalloc + bounded workers** (`max_blocking_threads`/semaphore; pool max = workers) | `crates/rustfolio/src/main.rs`, `http_server.rs:126`, `db.rs:129` | malloc share 50 → 26 %; peak RSS 1.1 GiB → 435 MiB, idle 238 MiB; p99 −23–37 % (measured) | S | neutral |
| 4 | **Parity cache priming**: REST author/parent priming, `get_post_format` via the term cache, transient pair priming | `rf-rest/src/controllers/posts.rs:832`, `rf-models/src/posts/formats.rs:60-90`, `rf-core/src/options.rs:478,631` | rest-posts 61 → ~26 statements (below PHP's 28) | S | neutral |
| 5 | **Borrow, don't clone** in `block_has_support`, `wp_get_global_settings` (`Rc`), `effective_block`; cache `get_item_schema` per request | `rf-blocks/src/block_type.rs:469`, `rf-themejson/src/global_styles.rs:49`, `rf-supports/src/util.rs:359`, `rf-rest/src/controllers/posts.rs` | rest-posts −25–30 % instructions (44 M + ~58 M + 21 M of 284 M) | S–M | neutral |
| 6 | **Request-pinned connection + own pool** (timeouts, idle close, metrics) | `rf-core/src/db/` | correct `$wpdb` session semantics (FOUND_ROWS, LAST_INSERT_ID, transactions); stable stmt cache; enables B2 | M | neutral |
| 7 | **App-level memo framework** + theme/WP_Theme/patterns/theme.json/style-variation memos | `rf-core::memo`, rf-theme, rf-themejson | bootstrap → ~1 ms; admin header −120 M instr; rest-posts −39 M | M | neutral (bypass rule) |
| 8 | **REST core route table built once**; `rest_api_init` still fires | `rf-rest/src/api.rs:53`, `controllers/mod.rs:151` | rest-post-single −52 % instr; collections −18 % | M | neutral |
| 9 | **Typed `Rc` object cache + cheap hooks** (Fx hash, `all` flag, lazy args) + capability memo | `rf-core/src/cache.rs`, `hooks.rs`, `rf-models/src/capabilities.rs` | −10–15 % (cache), −8–12 % (hashing), options-general −15 % (caps) | M | neutral |
| 10 | **Query-count / allocation-count regression tests + SQL capture in bench** | `crates/rustfolio/tests/`, `bench/scripts/` | locks in every gain above; catches the next `Regex::new` in a loop | S–M | neutral |

Next in line: P-Q5/Q6 (admin auth and meta parity), P-Q3 (batched revision counts), P-RT3 (LTO), P-DB3 (rows),
P-C7 (fetchpriority memo), P-DB5 (write batching, opt-in), P-Q8/Q9 (beyond-PHP front-end priming).

---

## Appendix A — Raw measurements

### A.1 Per-request commands captured through the proxy (warm second request)

```
endpoint                 PHP st/bytes    RS st/bytes  | stmts php   rs | cmds php   rs | rs by-cmd
login-page               200/5713       200/5713      |        11    8 |       13   16 | PING 8, QUERY 1, EXECUTE 7
rest-posts               200/40879      200/40879     |        32   61 |       34  121 | PING 60, QUERY 15, EXECUTE 46
rest-post-single         200/3860       200/3860      |        22   20 |       24   40 | PING 20, QUERY 8, EXECUTE 12
rest-categories          200/7707       200/7707      |        15   12 |       17   24 | PING 12, QUERY 4, EXECUTE 8
rest-index               200/195373     200/127779    |        12    8 |       14   16 | PING 8, QUERY 1, EXECUTE 7
xmlrpc-listmethods       200/4272       200/4272      |         8    5 |       10   10 | PING 5, QUERY 1, EXECUTE 4
admin-dashboard          200/143579     200/143579    |        45   46 |       47   92 | PING 46, QUERY 14, EXECUTE 32
admin-options-general    200/198889     200/198914    |        31   34 |       33   68 | PING 34, QUERY 8, EXECUTE 26
robots-query             200/114        200/114       |        14   11 |       16   21 | PING 10, QUERY 7, EXECUTE 4
```

(PHP statement counts include its 4 connection-setup statements; `INIT_DB` and `QUIT` are commands.)

### A.2 Load tests (oha, same window, load average 5–23; RF = RustFolio)

```
c=1                           base                      prototype (jemalloc, no ping, 28 workers)
rest-posts       p50 64.6 ms  cpu 58.5 ms/req      p50 40.7 ms  cpu 37.2 ms/req
robots           p50  9.4 ms  cpu  7.6 ms/req      p50  5.2 ms  cpu  3.5 ms/req
options-general  p50 125.7 ms cpu 129.3 ms/req     p50 33.1 ms  cpu 31.1 ms/req
c=64
rest-posts       137.9 req/s  p99 768 ms  peak 785 MiB      209.8 req/s  p99 378 ms  peak 435 MiB
categories       407.2 req/s  p99 292 ms  peak 1079 MiB     717.0 req/s  p99 115 ms  peak 435 MiB
robots           997.6 req/s  p99 121 ms  peak 1086 MiB    1919.7 req/s  p99  44 ms  peak 336 MiB
options-general   63.2 req/s  p99 1436 ms peak 1124 MiB     258.7 req/s  p99 304 ms  peak 380 MiB
idle 11 s after   1116 MiB, 15 threads                       238 MiB (unbounded jemalloc: 454 MiB)
MALLOC_ARENA_MAX=2 (base): rest-posts 8.5 req/s, cpu 1143 ms/req, peak 491 MiB  → rejected
```

### A.3 bench_bootstrap (500 iterations, same window; RF_NO_PING on the prototype)

```
                                       base        prototype
Ctx + bootstrap, front, logged out     5.72 ms     3.21 ms (p50 5.41 → 2.71)
Ctx + bootstrap, front, logged in      6.87 ms     3.23 ms
setup_theme callbacks                  7864 µs     711 µs
init callbacks                         4269 µs     1061 µs
Db round trip (SELECT 1)               230.5 µs    113.1 µs
```
