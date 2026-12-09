# 02 — Caching and content delivery

Status: design / roadmap (read-only analysis, 2026-12-09). Owner of the area: whoever picks up the
"delivery" track after wave 3. Nothing in this document is implemented yet.

Scope: (a) a persistent object cache, (b) a built-in full-page cache, (c) HTTP delivery (static files,
compression, HTTP/2–3, TLS/ACME, early hints, keep-alive), (d) images (WebP/AVIF, resizing), (e) front-end
script/style delivery. Every proposal states whether it is **parity-neutral** (output bytes and WP-visible
behaviour unchanged, may stay on under `RUSTFOLIO_PARITY`) or **parity-gated** (changes output or
behaviour, behind configuration, forced off when `RUSTFOLIO_PARITY` is true).

---

## 0. Summary

RustFolio already renders faster than PHP on simple endpoints, but the bench shows that the slow parts are
the database and the network, not rendering: rest-posts makes 61 queries and 121 MySQL round trips against
PHP's 32/33. WordPress sites get fast through three caching layers (a persistent object cache, a page cache
and a CDN) plus a properly configured web server. RustFolio has none of these layers yet. Its HTTP layer also
has defects that a production web server would not have:

* Every static request is gzip-compressed on the fly, even video. **9× the CPU** for dashicons.min.css,
  **35×** for block-editor.min.js. A 256 MiB `.mp4` took **7 s of CPU** and the gzipped output was *larger*
  than the input.
* Static files are read into memory whole: a 256 MiB download added **+262 MiB RSS**. There is no `Range`
  support, so `Range` requests get `200` (Safari will not play `<video>` without `206`).
  `If-Modified-Since` is ignored, and so are `W/` and list `If-None-Match` values.
* There is no header-read timeout and no idle keep-alive timeout. A half-sent request header stayed open
  for **more than 45 s**, and an idle keep-alive connection for **more than 30 s** (slowloris).
* There is no HTTP/2 (the `h2` crate is not built), no TLS, and no brotli or zstd.

The measurements below show:

* **Persistent object cache.** With one installed (a measurement-only drop-in), PHP WordPress 7.1.5 renders
  *every* tested URL with **0 SQL queries** once warm (home 30 → 0, single post 45 → 0, search 37 → 0,
  REST posts 28 → 0), and the output is **byte-identical**. RustFolio can do the same in-process, with no
  Redis needed.
* **Full-page cache.** A page-cache hit served on the async path costs about **0.1–0.25 ms CPU** (the
  measured cost of a 304 / a 59 KB static file). A dynamic render costs **9–98 ms** (RustFolio login /
  REST posts under load), so a hit is **two to three orders of magnitude** cheaper.
* **Nonces.** Anonymous TT5 pages contain **no nonces** (verified on 12 URL types). The only anonymous
  nonce core can print is the `wp_rest` nonce for uid 0 (when `wp-api-fetch` is enqueued). It is identical
  for all anonymous visitors and valid for up to 24 h, so pages that contain it are cacheable with a capped
  TTL.

### Top 10 actions (ranked by impact ÷ effort)

| # | Action | Where | Effort | Impact | Parity |
|---|---|---|---|---|---|
| 1 | Fix static delivery: compression predicate (never on-the-fly for media/compressed types), streaming bodies, `Range`/206, `If-Modified-Since`, weak + list `If-None-Match`, per-encoding ETag | `rustfolio/src/http_server.rs`, `main.rs` | S | Correctness (video, downloads), memory DoS, CPU | neutral |
| 2 | Complete and consolidate the `wp_cache_*` API: groups (global/non-persistent), `expire`, `*_multiple`, `flush_runtime`, `supports`, one `last_changed` implementation, `wp_using_ext_object_cache()` | `rf-core/src/cache.rs`, `rf-models` | S | Prerequisite for 3 and 4 | neutral |
| 3 | In-process persistent object cache (L2, sharded, byte-budgeted, race-safe `add`) | `rf-core` (new `cache/` module), `options.rs` | M | Removes ~all SQL on warm reads (PHP evidence: 17–45 → 0 queries) | neutral output; DB side effects → off in parity |
| 4 | HTTP hardening: header-read timeout, idle keep-alive timeout, connection cap, streamed request bodies (uploads to temp files), trusted-proxy handling of `X-Forwarded-*` | `rustfolio/src/main.rs`, `http_server.rs` | S | Slowloris and memory DoS closed; cache-poisoning prerequisite | neutral |
| 5 | Internal WP-Cron scheduler thread (cron that no longer depends on visitor traffic) | `rustfolio` + `rf-core/cron.rs` | S | Prerequisite for the page cache (cache hits never reach `shutdown`/`_wp_cron`) | gated (no loopback request) |
| 6 | Full-page cache for anonymous GET/HEAD, served before `spawn_blocking`, with generation invalidation and semantic event filters, single-flight, TTL caps (nonce tick, comment auto-close) | new crate `rf-cache` + `http_server.rs` hook | L | 100–500× less CPU per anonymous hit; immune to traffic spikes | gated |
| 7 | Precompressed static assets (br q11 / zstd 19 / gzip 9 sidecars in a data dir, validated by size+mtime) + hot in-memory file cache + `immutable` for versioned core assets | `rustfolio/src/static_files.rs` (new) | M | 9–35× less CPU per asset, −18 % bytes (br11 vs gzip6) | neutral (headers: `Cache-Control` already non-WP) |
| 8 | Dynamic response compression with negotiation (br q4 / zstd 3 / gzip 5, q-values, min size), BREACH padding for authenticated HTML over TLS | `main.rs` compression layer | S | REST posts 40,879 → ~7,250 B (br) at ~1 ms CPU | neutral (padding: gated) |
| 9 | Fast static 404 (missing `*.jpg/css/js/...` under `wp-content/`/`wp-includes/` answered without booting WordPress) + 404 caching | `http_server.rs`, `rf-cache` | S | Bot/probe floods: 12 ms CPU → ~0.05 ms per request | gated (themed 404 → minimal 404) |
| 10 | Built-in TLS (rustls) + ACME (TLS-ALPN-01/HTTP-01) + HTTP/2 via ALPN | `rustfolio` (new `tls.rs`) | M | Single-binary HTTPS, h2 multiplexing; removes the need for nginx | neutral (opt-in) |

Next tier: Redis backend + cluster invalidation (M), CDN integration with surrogate keys and purge APIs (M),
modern image formats (lossy WebP + AVIF through `image_editor_output_format`, background sub-sizes,
parallel SIMD resize) (M–L), self-healing missing sub-sizes (M), externalized inline CSS (M), HTTP/3 (L),
dependency-tracked precise page invalidation (L).

---

## 1. Current state and measurements

### 1.1 Setup used for the measurements

* PHP WordPress 7.1.5: a copy of `/var/www/wprust/wordpress` served by `php -S` on a free port (single
  process; used only for counts and sizes, never for throughput), DB `rf_plan_cache_php`.
* RustFolio: the release binary from `target-bench/` (built 2026-12-08 22:01, after the last change to
  `http_server.rs`), with its own web root (symlinks like `bench/scripts/setup.sh`) and DB
  `rf_plan_cache_rs`.
* Data: `wp_ref` + `bench/scripts/gen-content.php` (seed 20261208: 393 posts, 41 pages, 2,001 comments,
  176 terms, 26 users), `/%postname%/`, Twenty Twenty-Five, no plugins.
* Load: `oha -z 5s -c 32`. CPU comes from `/proc/<pid>/stat` (utime+stime) per request. The machine was
  busy the whole time (load average 12–28), so the A/B pairs were run back to back and **CPU ms/request**
  is the number to compare, not req/s.
* RustFolio's front controller is not wired yet (wave 3), so the anonymous-page numbers come from PHP and
  the RustFolio numbers from REST, login and static endpoints.

### 1.2 Static files (RustFolio, measured)

| request | Accept-Encoding | req/s @c32 | CPU ms/req | bytes/resp |
|---|---|---:|---:|---:|
| `/wp-includes/css/dashicons.min.css` (59,004 B) | none | 19,692 | **0.245** | 59,004 |
| same | gzip (on the fly) | 4,342 | **2.287** (9.3×) | 36,020 |
| `/wp-includes/js/dist/block-editor.min.js` (1,411,452 B) | none | 2,547 | **1.53** | 1,411,452 |
| same | gzip (on the fly) | 212 | **53.8** (35×) | 427,183 |
| dashicons with matching `If-None-Match` | – | 35,306 | **0.107** | 0 (304) |
| missing `/wp-content/uploads/nope.jpg` (full WP 404) | none | 687 | **11.99** | 180 |
| `/wp-json/wp/v2/posts` | none | 118 | 98.3 | 40,879 |
| same | gzip | 109 | 103.0 | 7,642 |
| `/wp-login.php` | none | 1,197 | 9.25 | 5,713 |

Note: oha sends `Accept-Encoding: gzip` unless it is given `--disable-compression`. `bench/scripts/bench.py:444`
passes that flag, so the bench's static-css baseline is identity. Real browsers always send
`Accept-Encoding`, so in production every static request takes the 9–35× gzip path.

Precompression potential (Python zlib/brotli, same files):

| file | raw | gzip-6 (time) | br-5 (time) | br-11 (time) |
|---|---:|---:|---:|---:|
| block-editor.min.js | 1,411,452 | 427,071 (34 ms) | 385,547 (38 ms) | **349,307** (1,857 ms) |
| dashicons.min.css | 59,004 | 35,740 (0.9 ms) | 35,100 | 34,352 (62 ms) |
| jquery.min.js | 87,553 | 30,419 (2.4 ms) | 29,769 | 27,450 (91 ms) |
| block-library/style.min.css | 140,829 | 19,125 (1.8 ms) | 17,676 | 15,965 (133 ms) |

The web root holds **1,915 compressible files (`.js/.css/.svg/.json/.map`), 70.6 MiB**. Precompressing them
once at br-11 costs about 90 s of CPU (about 10 s spread over the cores), and it is paid once per file
version instead of on every request.

Protocol behaviour of `serve_static` (`crates/rustfolio/src/http_server.rs:220-260`) and the server
(`crates/rustfolio/src/main.rs`):

| check | result | where |
|---|---|---|
| `Range: bytes=0-99` | `200` with the full body (no `Accept-Ranges`, no 206) | no range code in `serve_static` |
| `Range` + `Accept-Encoding: gzip` on `.mp4` | `200`, `content-encoding: gzip` | `CompressionLayer::new()` (`main.rs:37`) has the default predicate, which compresses `video/*` |
| 256 MiB `.mp4`, identity | RSS 677 → 939 MiB during the download | `tokio::fs::read(path)` reads the whole file (`http_server.rs:245`) |
| 256 MiB `.mp4`, gzip | 6.97 s CPU, output 268,477,774 B > input 268,435,456 B | compression layer |
| `If-None-Match: <etag>` | 304 | `http_server.rs:231` (exact string compare) |
| `If-None-Match: W/<etag>` or `"x", <etag>` | 200 (RFC 9110 requires weak comparison and list support) | same line |
| `If-Modified-Since: <Last-Modified>` | 200 | not implemented |
| ETag for the gzip and the identity representation | identical strong ETag `"15897c-6b1781a1"` | RFC 9110 §8.8.3: a strong validator must differ per content-coding |
| `Accept-Encoding: br` / `zstd` | identity (only `compression-gzip` is enabled) | `Cargo.toml:64` |
| HTTP/2 (`curl --http2-prior-knowledge`) | connection fails (exit 56); `h2` is not in `Cargo.lock` | axum `http2` feature not enabled (`Cargo.toml:63`) |
| `Cache-Control` | `public, max-age=604800` for everything, also `?ver=` URLs | `http_server.rs:258` |
| fs work per static request | `is_file()` (a blocking stat on the async worker, `http_server.rs:217`) + `tokio::fs::metadata` + `tokio::fs::read`, i.e. 2 `spawn_blocking` hops on the same pool as the dynamic requests | `http_server.rs:183-249` |
| Header-read timeout | a half-sent header was still open after 45+ s | `axum::serve` default (no hyper timer) |
| Idle keep-alive timeout | an idle connection was still open after 30+ s | same |
| Request body | buffered whole up to 256 MiB before dispatch (`MAX_BODY`, `to_bytes`) | `http_server.rs:17, 71` |
| `X-Forwarded-Proto` | trusted from any client (`https=true`) | `http_server.rs:102` |

### 1.3 Dynamic pages (PHP WordPress 7.1.5, same data)

| URL | bytes | gzip-6 | br-5 | br-11 | queries, no persistent cache | queries, warm persistent cache |
|---|---:|---:|---:|---:|---:|---:|
| `/` | 131,014 | 22,476 | 21,077 | 19,319 | 30 | **0** |
| single post | 104,633 | 17,651 | 16,458 | 15,033 | 45 | **0** |
| page (nested) | 89,445 | 14,487 | 13,587 | 12,509 | 23 | **0** |
| category | 124,571 | 21,250 | 19,902 | 18,292 | 29 | **0** |
| tag | 104,989 | 17,298 | 16,210 | 14,841 | 27 | **0** |
| author | 124,651 | 21,234 | 19,947 | 18,329 | 25 | **0** |
| year archive | 123,415 | 20,762 | 19,549 | 17,949 | 26 | **0** |
| search `?s=rust` | 135,671 | 22,718 | 21,322 | 19,449 | 37 | **0** |
| `/feed/` | 31,521 | 7,116 | 6,765 | 6,281 | 17 | **0** |
| `/wp-sitemap.xml` | 615 | 256 | 184 | 170 | 21 | **0** |
| `/wp-json/wp/v2/posts` | 40,879 | 7,677 | 7,247 | 6,704 | 28 | **0** |
| `/wp-json/wp/v2/posts/247` | – | – | – | – | 18 | **0** |
| `/wp-login.php` | 5,713 | – | – | – | 7 | **0** |

* The persistent cache was a measurement-only `object-cache.php` drop-in: WordPress' own `WP_Object_Cache`,
  persisted to a file between requests, honouring `wp_cache_add_non_persistent_groups()`. Cold pass first,
  then warm pass. The warm home page and single post were **byte-identical** to the uncached renders. The
  serialized cache after 13 URLs was 531 KB.
* Dynamic compression cost (home page, 131 KB): gzip-1 0.67 ms, gzip-6 1.85 ms, br-1 0.54 ms, **br-4
  1.02 ms (≈ gzip-6 ratio)**, br-5 1.37 ms, br-11 113 ms (only worth it for cached entries).
* **Inline CSS:** TT5's home page has **0 external stylesheets**, 1 module script and **25 `<style>`
  blocks with 57,909 B (44 % of the HTML)**: `wp-block-navigation-inline-css` 20,861 B and
  `global-styles-inline-css` 20,302 B. Stripping them shrinks the gzipped page 22,439 → 13,757 B (−39 %).
  On the single post, 17,616 → 9,689 B (−45 %).
* PHP WordPress sends **no** `Cache-Control`, `ETag` or `Last-Modified` for front pages (verified on `/` and
  the single post). Any cache header RustFolio adds there is therefore a behaviour change.

### 1.4 Nonces and other per-visitor output (verified)

* Anonymous pages (`/`, post, page, category, tag, author, year, search, both feeds, sitemap, REST): **0**
  occurrences of `nonce`.
* Logged in as admin: the home page has the admin bar with a logout `_wpnonce` (never cached: logged-in
  requests bypass).
* `wp_create_nonce('wp_rest')` for uid 0 returns the **same value** for every anonymous visitor
  (`382215a113` twice, token `''`). Core prints it on the front end only when `wp-api-fetch` is enqueued
  (`wp.apiFetch.createNonceMiddleware( "382215a113" )`). Tick = 43,200 s, so a nonce made in tick *t* is
  valid until the end of tick *t+1*.
* Sending the `comment_author_<COOKIEHASH>` / `comment_author_email_<COOKIEHASH>` cookies **changes the
  page** (the comment form is pre-filled with `value="Jane"`, `value="jane@example.com"`, and the consent box
  is `checked`). Such requests must bypass the cache.
* `?unapproved=<id>&moderation-hash=<hash>` (the redirect after posting a comment) shows the pending comment
  to its author: bypass.
* Output that reflects the request URI: `core/loginout` builds `redirect_to` from
  `HTTP_HOST . REQUEST_URI` (`wp-includes/blocks/loginout.php:24`), and `get_pagenum_link()`
  (`link-template.php:2432`) keeps unknown query args in pagination links. **The full query string and the
  Host must be part of the key**, unless the args are stripped before rendering (§3.3).
* User-Agent-dependent core output: `wp_is_mobile()` appears only in admin/editor/customizer/admin-bar
  paths. `trackback_rdf()` (`comment-template.php:1281`, classic themes only) is skipped for
  `W3C_Validator`. `wp_get_chromium_major_version()` (7.1) is used by the editor only. **Anonymous front
  output of core + bundled themes does not vary by UA.** RustFolio has three `wp_is_mobile` copies
  (`rf-admin/src/util.rs:588`, `rf-models/src/posts.rs:323`, `rf-media/src/js.rs:43`); they need to become
  one so that a call can be recorded as a "varies by UA" hint.
* Time-dependent output with no DB write: comment auto-close (`_close_comments_for_old_post`,
  `comment.php:3881`), nonce ticks, calendar/"current month", RSS widget transients.

### 1.5 The current caches in code

* `rf_core::cache::ObjectCache` (`crates/rf-core/src/cache.rs`) is one `HashMap<group, HashMap<key, Value>>`
  per request. `get()` deep-clones (`cache.rs:20`). It has no `expire`, no global/non-persistent groups, no
  `*_multiple`, no `flush_runtime`, no `supports`, and no `found` flag (`Option` covers that).
* Options keep `alloptions`/`notoptions` in a **typed per-request state** (`OptionCaches`,
  `rf-core/src/options.rs:69-106`), not in the object cache, so a persistent backend would not see them.
  WordPress keeps them in `options:alloptions` / `options:notoptions`.
* There is no `wp_using_ext_object_cache()`: `set_transient()` always writes options (`options.rs:506-530`).
  With a persistent cache, WordPress keeps transients only in the cache.
* `wp_cache_set_last_changed` is implemented twice with different formatting (`rf-models/src/posts.rs:184`,
  which has no same-microsecond guard, and `rf-models/src/users/util.rs:134`). The salted getters are
  duplicated too.
* Groups RustFolio uses that WordPress does not persist, or does not use at all: `salt`, `timeinfo`,
  `translation_files` (persisted in WP as a global group), `counts` (non-persistent in WP). They need an
  audit before they are allowed into a shared cache.
* App-level (process-wide) caches already exist: `ThemeEnvCache` (`rf-themejson/src/theme_env.rs:223`),
  the theme.json `FILE_CACHE`, block-type `CORE_CACHE`, compiled-regex caches. File-backed ones are not
  invalidated when files change on disk.
* WP-Cron is visitor-triggered: `_wp_cron()` runs in `shutdown` (`dispatch.rs:132`, `rf-core/src/cron.rs:658`)
  and spawns a loopback request (`cron.rs:573`). **A page-cache hit never reaches `shutdown`**, so cron needs
  its own trigger (WP Super Cache has the same well-known "missed schedule" problem).

---

## 2. (a) Persistent object cache

### 2.1 Goals

* `wp_cache_*` semantics exactly as in WordPress with a persistent drop-in: groups, global groups,
  non-persistent groups (`counts`, `plugins`, `theme_json` by default, `load.php:900-927`), `expire`,
  `last_changed` salting, `wp_using_ext_object_cache()` effects (transients stored in the cache).
* No extra infrastructure by default: an **in-process** cache shared by all request threads of the single
  RustFolio process. Redis is optional for multi-instance deployments.
* Better than WordPress drop-ins on consistency: no stale `add()` after a concurrent delete (§2.4).

### 2.2 Architecture

```
          request thread (sync)                         process-wide (Send + Sync)
┌──────────────────────────────┐   miss   ┌─────────────────────────────────────────────┐
│ L1: ObjectCache (per Ctx)    │ ───────▶ │ L2: MemoryBackend                           │
│  - runtime copy, like WP's   │ ◀─────── │  64 shards × RwLock<HashMap<Key, Entry>>    │
│    $this->cache              │  Arc     │  byte-budget (approx size), sampled-LRU     │
│  - non-persistent groups     │          │  per-entry expiry, tombstones (§2.4)        │
│    live only here            │ write-   │  group generations (flush_group O(1))       │
└──────────────────────────────┘ through  └────────────────┬────────────────────────────┘
                                                            │ optional
                                                            ▼
                                          L3: RedisBackend (feature "redis")
                                          + invalidation channel for other instances
```

* **L1 stays** (today's `ObjectCache`) and keeps WordPress' runtime semantics inside a request (a value read
  twice is the same value; `wp_cache_flush_runtime()` empties only L1).
* **L2** stores `Arc<Entry { value: Value, size: u32, expires_at: Option<Instant>, gen: u64 }>`. A get
  clones the `Value` once into L1, so a request pays one deep clone per key, as it does today. Values that
  are large and read often (alloptions, block-type metadata) can later be exposed as `Arc` through a
  `get_shared()` API.
* Writes (`set/add/replace/delete/incr/decr/flush_group`) go through to L2 immediately, as Redis drop-ins
  do. Non-persistent groups never leave L1.
* Implementation choice: a hand-rolled sharded map (a few hundred lines, no `unsafe`, deterministic) or
  `moka::sync::Cache` (already in the local registry: `moka-0.12.16`) with a size weigher. Recommendation:
  **moka**, for TinyLFU admission (scan-resistant: a crawler walking all archive pages does not evict the
  hot set), built-in per-entry TTL and a weigher. Wrap it so the backend trait does not leak moka types.

### 2.3 API sketch (`rf-core/src/cache/`)

```rust
pub trait CacheBackend: Send + Sync + 'static {
    fn get(&self, k: &CacheKey) -> Option<Arc<Entry>>;
    fn get_multi(&self, ks: &[CacheKey]) -> Vec<Option<Arc<Entry>>>;
    fn set(&self, k: CacheKey, v: Value, ttl: Option<Duration>, w: WriteCtx) -> bool;
    fn add(&self, k: CacheKey, v: Value, ttl: Option<Duration>, w: WriteCtx) -> bool; // race-safe, §2.4
    fn replace(&self, k: CacheKey, v: Value, ttl: Option<Duration>, w: WriteCtx) -> bool;
    fn delete(&self, k: &CacheKey, w: WriteCtx) -> bool;
    fn incr(&self, k: &CacheKey, by: i64) -> Option<i64>;   // atomic in L2 (WP floors at 0)
    fn flush_group(&self, site: u64, group: &str) -> bool;  // bump group generation
    fn flush(&self) -> bool;
    fn supports(&self, f: CacheFeature) -> bool;            // add_multiple, flush_group, flush_runtime ...
    fn stats(&self) -> CacheStats;
}
pub struct CacheKey { site: u64 /* 0 for global groups */, group: Arc<str>, key: Box<str> }
pub struct WriteCtx { request_epoch: u64 }

// App registry: groups policy (wp_cache_add_global_groups / wp_cache_add_non_persistent_groups)
pub struct CacheGroups { global: HashSet<String>, non_persistent: HashSet<String>, max_ttl: HashMap<String, Duration> }

// rf-core public functions (ports): wp_cache_get(ctx, key, group, force) -> Option<Value>,
// wp_cache_get_multiple, wp_cache_set(ctx, key, v, group, expire), wp_cache_add/replace/delete/incr/decr,
// wp_cache_*_multiple, wp_cache_flush, wp_cache_flush_runtime, wp_cache_flush_group, wp_cache_supports,
// wp_cache_add_global_groups, wp_cache_add_non_persistent_groups, wp_using_ext_object_cache,
// wp_cache_get_last_changed / wp_cache_set_last_changed (ONE implementation), wp_cache_get_salted / set_salted.
```

Migration: keep `ctx.cache.borrow_mut().get(...)` compiling by making `ObjectCache` the L1 facade that
holds an `Option<Arc<dyn CacheBackend>>`. Then move the ~110 call sites (listed in §1.5; mostly `rf-models`)
to the ported `wp_cache_*` functions over time.

Specific changes:

1. `options.rs`: store `alloptions` / `notoptions` in group `options` as WordPress does (the typed
   `OptionCaches` stays as an `Rc` view over the L1 value). Add the `wp_using_ext_object_cache()` branches to
   `set_transient`/`get_transient`/`delete_transient` and their site variants, as in `option.php`.
2. One `wp_cache_set_last_changed` in rf-core: the `microtime()` string plus a process-wide `AtomicU64` that
   guarantees strictly increasing values across threads (two requests in the same microsecond must not
   produce the same salt).
3. Group audit: RustFolio-only groups default to **non-persistent** until reviewed (`salt`, `timeinfo`, any
   group that is not in WP core). `translation_files` should store parsed catalogues; they are large, so
   check their weight against the budget.
4. `CacheGroups` defaults = WordPress' `load.php` lists. Plugins (Rust crates) register their groups through
   the same functions.

### 2.4 Correctness improvements over WordPress drop-ins

* **Stale-add race.** Request A misses `posts:42` and reads the row. Request B updates post 42 and deletes
  `posts:42`. A then calls `wp_cache_add('42', old_row)`, and the stale value lives until the next write.
  Every WP drop-in has this race. Fix: a global `AtomicU64` epoch. Each request records
  `request_epoch = epoch.load()` at start, and every `delete`/`set` stores a tombstone
  `{key → epoch.fetch_add(1)}` (kept 120 s, bounded map). `add()` from a request whose `request_epoch` is
  older than the key's tombstone is **rejected** (it returns `false`, which WordPress callers already handle).
  Requests older than the tombstone retention never `add` into L2 (they still fill L1). Cost: one map lookup
  per `add`.
* **`incr`/`decr` atomic in L2**, not read-modify-write through L1.
* **Bounded memory** (byte budget, default 128 MiB) and an explicit eviction policy, where a PHP site
  depends on Redis `maxmemory-policy`.

### 2.5 Multi-process and external writers

RustFolio is one process with many threads, so the L2 is coherent for the whole site with no network hop.
Coherence becomes an issue in three deployments:

| deployment | problem | mechanism | default |
|---|---|---|---|
| single RustFolio instance (default) | none | L2 only | `RUSTFOLIO_OBJECT_CACHE=memory` |
| several RustFolio instances behind a load balancer | L2s diverge | (1) **Redis L3** as shared store, with a pub/sub invalidation channel so each instance drops its L2 copy (or Redis 6 `CLIENT TRACKING`). (2) Without Redis: a `{prefix}rf_cache_log` table (`id, site, group, key, ts`); each instance appends on write and polls `WHERE id > last` every 200 ms in a background thread. Staleness across instances ≤ poll interval; read-your-writes holds on the instance that wrote. | `RUSTFOLIO_CACHE_SYNC=none` |
| RustFolio + PHP writers on the same DB (wp-cli, a PHP WP during migration, cron on PHP) | PHP writes bypass RustFolio's cache | Ship a tiny PHP mu-plugin `rustfolio-cache-bridge.php` that hooks `clean_post_cache`, `clean_term_cache`, `clean_comment_cache`, `clean_user_cache`, `updated_option`, `wp_cache_set_last_changed`, `switch_theme` … and inserts rows into `rf_cache_log` (same mechanism as above). Without the bridge: `RUSTFOLIO_EXTERNAL_WRITERS=true` caps every L2 entry at `max_ttl` (default 300 s) and documents `rustfolio cache flush`. | off |

Rejected: detecting DB changes through `information_schema.TABLES.UPDATE_TIME`. In MySQL 8 the value is
cached for `information_schema_stats_expiry` (86,400 s by default), is not persisted, and has 1 s
granularity. `CHECKSUM TABLE` is too expensive.

**Redis key compatibility (opt-in).** `RUSTFOLIO_REDIS_COMPAT=wp-redis` uses the key layout of the common PHP
drop-ins (`{prefix}{blog_id}:{group}:{key}`, global groups without blog id) and PHP `serialize()` values
(rf-core already serializes objects with `__class`). PHP and RustFolio can then share one Redis during a
migration. Risk: RustFolio must write *exactly* the shapes PHP expects (`WP_Post` objects with every field
as a string, `alloptions` arrays …), or PHP will misbehave. Default: a private `rf:` namespace with a
RustFolio-native encoding (MessagePack or `serde_json`) plus a format version byte.

### 2.6 Expected impact, risk, effort

* Impact: on warm pages, SQL drops to near zero. PHP evidence: every tested URL 17–45 → 0 queries with
  identical output. For RustFolio this removes the measured 61 queries / 121 round trips of rest-posts and
  12.4 ms mysqld CPU per request (bench, `mysqld ms/req`). The win compounds with the separate "drop the
  per-query ping" fix. Cold-cache behaviour is unchanged.
* Risk: stale data from a missing invalidation in the port. Mitigation: invalidation goes through the same
  `clean_*_cache` functions WordPress uses, already ported. **Shadow verification**
  (`RUSTFOLIO_OBJECT_CACHE_VERIFY=0.01`): for 1 % of L2 hits on `posts`/`terms`/`options`, re-read from the DB
  in the background and log mismatches with the key. Difftest variant: run the full difftest twice (cold,
  then warm cache) and require identical bodies.
* Effort: API completion and consolidation **S** (2–3 days); L2 + options/transients **M** (1 week);
  Redis + sync **M**; PHP bridge **S**.
* Parity: output-neutral, but it changes DB side effects (transients no longer in `wp_options`) and shared
  state between test requests. **Forced off under `RUSTFOLIO_PARITY`.**

---

## 3. (b) Full-page cache

### 3.1 Placement

```
hyper ─▶ http_server::handle (async)
          ├─ static file?                      → static pipeline (§4)
          ├─ PageCache::lookup(&parts)  HIT    → bytes (pre-encoded br/zstd/gzip/identity), 304 if validators match
          │                             MISS + cacheable request → single-flight slot
          └─ spawn_blocking(dispatch) ─▶ Response ─▶ PageCache::store(...) if cacheable response
```

The lookup runs **before `spawn_blocking`** and before the body is read: a hit costs no blocking-pool
thread, no `Ctx`, no hooks, no DB. That matches the measured 0.107 ms/req of the 304 path and
0.245 ms/req for a 59 KB file.

New crate **`rf-cache`** (depends on `rf-core`, `rf-models`, `rf-auth`; registered last in `boot.rs`):
`PageCache` store, keying, request/response policy, invalidation listeners, warming, CDN purge clients. It
is registered as an App registry (`app.get::<PageCache>()`) so `http_server.rs` can reach it.

### 3.2 Request cacheability (all must hold)

* Method `GET` or `HEAD`; no `Authorization` header; no request body.
* Host ∈ {host of `home`, host of `siteurl`} (otherwise bypass; this prevents cache flooding and poisoning
  through arbitrary `Host` values). The scheme comes from the TLS listener, or from `X-Forwarded-Proto`
  **only from `RUSTFOLIO_TRUSTED_PROXIES`** (today any client can set it, `http_server.rs:102`).
* Path not under `/wp-admin/`, not `wp-login.php`, `xmlrpc.php`, `wp-cron.php`, `wp-comments-post.php`,
  `wp-trackback.php`, `wp-signup.php`, `wp-activate.php`; no `/wp-json/` route that requires auth (the
  response decides, see below). User bypass list `RUSTFOLIO_PAGE_CACHE_BYPASS_PATHS`.
* Cookies: bypass if any cookie name starts with `wordpress_logged_in_`, `wordpress_sec_`, `wordpress_`
  (auth), `wp-postpass_`, `comment_author_`, or `wp_woocommerce_session_`/`woocommerce_` (plugin crates add
  theirs through `Plugin::cache_policy()`). Other cookies are ignored: `wp-settings-*`,
  `wordpress_test_cookie`, `wp_lang` and analytics cookies do not affect anonymous core output. This is
  **exactly correct for RustFolio** because, unlike PHP, the set of code that can read cookies is closed at
  compile time: core reads only the cookies listed. A plugin crate that reads a cookie must declare it (bypass
  or vary).
* Query string: bypass for `preview`, `p`+`preview`, `customize_changeset_uuid`, `customize_theme`,
  `customize_messenger_channel`, `doing_wp_cron`, `_wpnonce`, `unapproved`, `moderation-hash`,
  `replytocom` (a crawler trap), `wp_lang`, `action`. Marketing args in `ignore_query_args` are stripped
  (§3.3). Any other query string is part of the key, with a cap on variants per path (default 16; beyond
  that, bypass), so random `?x=<n>` cannot fill the cache.
* REST (`/wp-json/…` or `?rest_route=`): only when `RUSTFOLIO_PAGE_CACHE_REST` is set, the namespace is in
  `wp/v2`, `oembed/1.0` (configurable), there is no `X-WP-Nonce` header and no `_wpnonce`/`_envelope` with
  auth. CORS headers (`Access-Control-Allow-Origin: <Origin>`, `Vary: Origin`, verified identical on PHP and
  RustFolio) are **not stored**: they are recomputed at hit time from the request's `Origin`, with the
  `rest_send_cors_headers` logic.

### 3.3 Cache key

`key = blake3( scheme | host | normalized_path | normalized_query | variant_bits )`

* `normalized_path`: percent-decoding normalized (uppercase hex, decoded unreserved characters). The trailing
  slash is kept as is, because `redirect_canonical` produces 301s that are cached separately.
* `normalized_query`: args sorted by key with order inside array args kept, ignored args removed. With
  `RUSTFOLIO_PAGE_CACHE_STRIP_IGNORED_ARGS=true` (default outside parity), RustFolio **removes the ignored args
  from the request before rendering**, so what is cached is exactly what WordPress renders for the clean URL.
  Without stripping, `core/loginout` and pagination links would embed the `utm_*` values.
* `variant_bits`: `mobile` only if the render recorded a `wp_is_mobile()` call (§3.5); a plugin-declared
  cookie value hash (`Vary`-like); `Origin` presence for REST is handled at hit time, not in the key.

### 3.4 Response cacheability (all must hold)

* Status `200`, `301`, `404` (404/301 get `RUSTFOLIO_PAGE_CACHE_404_TTL`, default 60 s); never 5xx, 302/307
  or 304.
* No `Set-Cookie`. No `Cache-Control` with `private`/`no-store`/`no-cache` (`nocache_headers()` is a correct
  opt-out signal: `rf-auth/src/redirect.rs:73`).
* Not `DONOTCACHEPAGE` (honoured as a WP constant via `ctx.define`, for compatibility with plugins' habits),
  plus a `rf_page_cache_bypass` filter and `ctx.cache_hints().bypass(reason)`.
* `is_user_logged_in()` was false for the whole request (a `determine_current_user` result ≠ 0 means bypass,
  even without a cookie, e.g. an application password).
* **No nonce for uid ≠ 0** was created (`rf_auth::nonces::wp_create_nonce`, `nonces.rs:71`, records
  `(uid, tick)` in `CacheHints`; the copies in `rf-assets` and `rf-admin-content` already delegate there).
  A nonce for uid 0 caps the TTL at `tick_end(t+1) − 10 min` (§1.4).
* No `post_password_required()` == false *because of a cookie* (requests with `wp-postpass_` already bypass;
  the password **form** page is cacheable).
* Maintenance mode (`.maintenance`) not active.

### 3.5 Render hints (`rf-core`: `ctx.st::<CacheHints>()`)

```rust
pub struct CacheHints {
    pub bypass: Option<&'static str>,        // reason, shown in X-RF-Cache
    pub expires_at: Option<i64>,             // min() of all caps (unix ts)
    pub varies_on_mobile: bool,              // set by the single wp_is_mobile()
    pub nonce_ticks: SmallVec<[(u64, i64); 2]>,
    pub tags: Vec<CacheTag>,                 // phase 2: post:ID, term:ID, user:ID, option:name ...
}
impl Ctx { pub fn cache_hints(&self) -> RefMut<'_, CacheHints>; }
```

Writers of hints: `wp_is_mobile` (deduplicated into rf-core), `wp_create_nonce`, `_close_comments_for_old_post`
(caps at `post_date_gmt + close_comments_days_old`), calendar/archives that depend on "now" (cap at the
next month or day boundary), the RSS widget (cap at the transient's expiry), `wp_die()` (bypass), any
`header('Cache-Control: …')`.

### 3.6 Invalidation (exactly correct, phase 1: generation + semantic filters)

The cache holds a global `generation: AtomicU64`. Entries record the generation they were rendered at; a
lookup with `entry.gen != generation` is a miss (or stale, §3.7). Purging is O(1); memory is reclaimed by
eviction. **What bumps the generation matters most**: a naive "every `last_changed` bump" rule would purge
the whole cache continuously, because WordPress bumps `posts` on every `_edit_lock` write (Heartbeat, every
15–60 s while someone edits) and on autosave revisions, and bumps `users` on every login (`session_tokens`
user meta: `default-filters.php:130-135`).

| event (hook as ported) | bumps generation when | skip when |
|---|---|---|
| `clean_post_cache` / `transition_post_status` / `deleted_post` | the post's old **or** new status is publicly viewable (`publish`, or `inherit` attachments of a published parent) and the post type is viewable, **or** the type is a site-structure type (`wp_template`, `wp_template_part`, `wp_global_styles`, `wp_navigation`, `wp_block`, `nav_menu_item`, `wp_font_family`, `wp_font_face`, `oembed_cache`) | `revision`, `auto-draft`, `customize_changeset`, `user_request`, `wp_font_*` drafts; draft→draft, pending→draft, future→future (re-schedule) |
| `added/updated/deleted_post_meta` | the post is public (see above) and the key is not in the volatile list | `_edit_lock`, `_edit_last`, `_encloseme`, `_pingme`, `_wp_trash_meta_*` (status change already counted), `_wp_old_slug` *is* counted (redirects) |
| `clean_term_cache`, `edited_term`, `created_term`, `delete_term`, term meta | the taxonomy is public, or `nav_menu`, `wp_theme`, `wp_template_part_area` | private custom taxonomies |
| `wp_set_comment_status`, `wp_insert_comment`, `edit_comment`, `deleted_comment`, comment meta | old or new status is `approved` (`1`) | `hold`→`spam`, a new pending comment (its author bypasses through the cookie) |
| `profile_update`, `user_register`, `deleted_user`, user meta | the user has public posts and the changed field/meta affects output (`display_name`, `user_nicename`, `user_url`, `user_email` (Gravatar hash), `description`, `first_name`, `last_name`, `nickname`) | `session_tokens`, `wp_user-settings*`, `dismissed_wp_pointers`, `community-events-location`, `meta-box-order_*`, `closedpostboxes_*`, `metaboxhidden_*`, `manage*columnshidden`, `*_per_page`, `wp_persisted_preferences`, `default_password_nag`, `last_update` |
| `added/updated/deleted_option` | any option not in the volatile list | `cron`, `doing_cron`, `_transient_*`, `_site_transient_*`, `recently_edited`, `auto_updater.lock`, `core_updater.lock`, `can_compress_scripts`, `recovery_keys`, `_wp_suggested_policy_text_has_changed`, `user_count`, `theme_switched`(\*) |
| `switch_theme`, `customize_save_after`, `activated_plugin`, `deactivated_plugin`, `upgrader_process_complete`, `wp_update_nav_menu`, `update_option_sidebars_widgets` (covered by options) | always | – |
| theme/plugin files changed on disk (theme editor save, upload, `git pull`) | always (+ clear `ThemeEnvCache`, theme.json `FILE_CACHE`) | – (an optional `notify` watcher on `wp-content/themes`, `RUSTFOLIO_WATCH_FILES`) |
| `wp_cache_flush()`, `rustfolio cache flush`, admin-bar "Purge cache", `SIGHUP` | always | – |

(\*) `theme_switched` is followed by `switch_theme` anyway.

The volatile lists are App registries, so plugin crates can extend them. This table is the design's main
correctness risk, and it is mitigated by the tests in §8.

**Scheduled posts:** `publish_future_post` → `wp_publish_post` → `transition_post_status(future→publish)`
bumps the generation. It must run on time, so the internal cron (§3.9) is a **prerequisite**. Pages are
never time-capped for scheduled posts, because the post only becomes visible through the publish event.

**Phase 2 (opt-in, `RUSTFOLIO_PAGE_CACHE_INVALIDATION=tags`): precise tags.** While rendering, record the
dependencies the page read: `post:ID` (from `get_post_instance`/`update_post_caches`), `term:ID`,
`user:ID`, `option:name` (from `get_option`, only until the response is finalized, so `shutdown` reads such
as `cron` do not count), and query-family tags (`q:posts` for the main/secondary query families: home,
archives, feeds, sitemaps, search). Writes purge by tag: a post update purges `post:ID` plus `q:posts` only
if the status/date/title/excerpt/terms/author changed (a content-only edit of an old post does not
reshuffle archives, but it does change archive excerpts, so archives listing it carry `post:ID` too). A
comment approval purges `post:ID` plus `q:comments`. This gives high hit ratios on large sites with
constant comments. Effort **L**; ship phase 1 first.

### 3.7 Staleness, stampedes, TTLs

* **Single-flight:** concurrent misses on one key wait for the first render (per-key `tokio::sync::Notify`
  slot, timeout = render timeout); with N cold visitors on a viral post, 1 render instead of N.
* **TTL** (`RUSTFOLIO_PAGE_CACHE_TTL`, default 3600 s) is a safety net for time-dependent output the hints
  missed. **Stale-while-revalidate applies only to TTL expiry** (`RUSTFOLIO_PAGE_CACHE_STALE`, default
  60 s): an expired entry whose generation is still current is served once while a background render
  refreshes it. **Generation (content) invalidation is strict by default**, so readers never see content
  older than the write that invalidated it. `RUSTFOLIO_PAGE_CACHE_SOFT_PURGE=<secs>` optionally allows SWR
  after content changes too (for busy sites that prefer availability).
* Grace on errors: if the refresh render fails (DB down), serve the stale entry for up to
  `RUSTFOLIO_PAGE_CACHE_GRACE` (default 6 h) with `Warning`-equivalent logging (stale-if-error).

### 3.8 Storage, encodings, validators

* In-memory store: moka with a byte weigher, `RUSTFOLIO_PAGE_CACHE_MAX_MEMORY` default 256 MiB. Search
  results are limited to 10 % of the budget. An entry is
  `{ status, headers (minus Date/CORS), identity: Bytes, br: Option<Bytes>, zstd, gzip, etag, last_modified, gen, created, expires, hits }`.
* Encodings: at fill time store identity plus **br-5** (about 1.4 ms for 131 KB). A background job upgrades
  hot entries (hits ≥ 3) to br-11 (113 ms, −8 % bytes on the home page) and zstd-19. gzip-6 is produced
  lazily on first request and kept. A hit therefore never compresses.
* Validators: strong `ETag` = `"rf-" + blake3(identity)[..16] + "-" + encoding` (per representation, RFC
  9110); `Last-Modified` = entry creation time. `If-None-Match`/`If-Modified-Since` → 304 without a body.
  Feeds keep WordPress' own `Last-Modified`/`ETag` (`send_headers` produces them).
* Optional disk tier (`RUSTFOLIO_PAGE_CACHE_DISK=true`) under `RUSTFOLIO_DATA_DIR/page-cache/`, **outside the
  web root**. `static_path` serves any non-dot file under `wp-content/`, so a cache dir there would be
  downloadable. It lets the cache survive restarts; entries carry the generation, which is persisted.
* Headers on cached HTML (gated): `X-RF-Cache: HIT|MISS|STALE|BYPASS (<reason>)`, `Age`, browser
  `Cache-Control: public, max-age=0, must-revalidate` (the browser revalidates and gets a 304; never stale
  after an edit), CDN `s-maxage` only when a CDN purge integration is configured (§3.10).

### 3.9 Prerequisite: internal cron

`RUSTFOLIO_CRON=internal` (default when the page cache is on and `DISABLE_WP_CRON` is not set): a dedicated
thread wakes at `min(next due event, 60 s)`, takes the same `doing_cron` transient lock, and runs
`rf_core::cron::run_cron_jobs` in a fresh `Ctx` (as `wp-cron.php` does). It needs no loopback HTTP request,
so it also works behind firewalls and with `WP_HTTP_BLOCK_EXTERNAL`. Due scheduled posts are then
published within a minute regardless of traffic. Under `RUSTFOLIO_PARITY` the visitor-triggered loopback
stays (WordPress' behaviour). Effort **S**.

### 3.10 Cache warming and CDN

* **Warming** (`RUSTFOLIO_PAGE_CACHE_WARM=top:200`): keep a small count-min sketch of hits per key that
  survives purges. After a generation bump, re-render the top-N URLs at `WARM_CONCURRENCY` (default 1) in
  the background with a low-priority bounded pool. At startup, warm the home page plus the first sitemap
  page (`sitemap:1`). Warm renders use a synthetic anonymous request (no cookies, canonical Host).
* **CDN** (`RUSTFOLIO_CDN=cloudflare|fastly|bunny|generic`): emit `Cache-Control: s-maxage=<ttl>`, plus
  `Surrogate-Key` (Fastly), `Cache-Tag` (Cloudflare Enterprise) or `CDN-Tag` (Bunny) with the phase-2 tags
  or `rf-gen` in phase 1. On a generation bump, call the purge API: by tag when supported, otherwise "purge
  everything" (Cloudflare) or by URL for the hot set. Credentials come from wp-config constants, never from
  options in the DB. Bypass cookies are exported as a documented CDN rule ("bypass cache on cookie
  `wordpress_logged_in_*`, `comment_author_*`, `wp-postpass_*`").

### 3.11 Expected impact, risk, effort

* Impact: an anonymous hit costs about 0.1–0.25 ms CPU (measured equivalents) instead of 9–98 ms
  (RustFolio REST/login) or 15–65 ms (PHP pages per bench); throughput moves from hundreds of req/s to the
  static-file range (20–35k req/s on this machine at c=32 with oha on the same box). Combined with
  single-flight, a traffic spike costs one render per URL per generation.
* Risk: serving stale or wrong-variant pages. Mitigations: strict bypass rules, the closed-world cookie
  argument, the event table, shadow verification (§8), and `X-RF-Cache` for debugging.
* Effort: **L** (≈ 2–3 weeks phase 1, including tests); phase 2 tags **L**.
* Parity: **gated** (headers, cron trigger, possible TTL staleness). Under `RUSTFOLIO_PARITY` the page cache
  is off.

---

## 4. (c) HTTP delivery

### 4.1 Static files: new `crates/rustfolio/src/static_files.rs`

Replace `serve_static` (`http_server.rs:220-260`) with a pipeline that:

1. **Resolves once**: keep the current `static_path` rules (no dotfiles, no `.php` …, only `wp-admin`,
   `wp-includes`, `wp-content`, plus the root allowlist). Replace the blocking `is_file()` on the async
   worker with a **hot metadata cache** (`path → (len, mtime, ino)` refreshed at most every
   `RUSTFOLIO_STATIC_REVALIDATE` = 2 s, or invalidated by a `notify` watcher).
2. **Hot file cache**: files ≤ `RUSTFOLIO_STATIC_HOT_MAX_FILE` (1 MiB) are kept as `Bytes` in a byte-budgeted
   LRU (`RUSTFOLIO_STATIC_HOT_CACHE`, 64 MiB), with their precompressed variants. A hot hit makes **no
   syscall and no `spawn_blocking`**.
3. **Large files are streamed**, never read whole: `tokio_util::io::ReaderStream` with 256 KiB chunks, or
   `memmap2` + `Bytes::from_owner` (bytes ≥ 1.9) for zero-copy from the page cache (hyper still does one
   copy into the socket; real `sendfile` would mean bypassing hyper and does not combine with TLS, so it is
   not worth it). Fixes the measured +262 MiB RSS per 256 MiB download.
4. **Range**: `Accept-Ranges: bytes`, single and multi-range (`multipart/byteranges`), `If-Range`, `416`.
   Ranges apply to the identity representation only (a ranged request is never compressed).
5. **Conditionals** per RFC 9110: `If-None-Match` with weak comparison, lists and `*`;
   `If-Modified-Since` (ignored when `If-None-Match` is present); `If-Match`/`If-Unmodified-Since` → 412.
   ETag per representation: `"{len:x}-{mtime:x}"` for identity, `"{len:x}-{mtime:x}-br"` etc.
6. **Precompressed sidecars** (`RUSTFOLIO_STATIC_PRECOMPRESS=background|startup|off`, default `background`):
   for compressible types (`text/*`, `application/javascript`, `application/json`, `image/svg+xml`,
   `application/xml`, fonts other than woff/woff2), write `br` (q11), `zst` (level 19) and `gz` (level 9)
   to `RUSTFOLIO_DATA_DIR/static/<blake3(path)>.<len>-<mtime>.{br,zst,gz}`. They live **outside `web/`**,
   because a WordPress core update replaces files, and a sidecar next to the file could be stale. A sidecar
   is used only if its name matches the current len+mtime. Until a sidecar exists: serve identity, or
   on-the-fly gzip-1/br-1 for files < 256 KiB, and queue the file. Startup mode precompresses all 1,915
   files (about 90 s of CPU, spread over the cores).
7. **Negotiation**: parse `Accept-Encoding` with q-values (prefer br > zstd > gzip at equal q), `Vary:
   Accept-Encoding`, `Content-Encoding`. **Never compress on the fly** for `image/*` (except svg), `video/*`,
   `audio/*`, `font/woff2`, `application/zip|gzip|x-7z…|pdf|wasm`, or anything ≥ 1 MiB without a sidecar.
8. **Cache-Control** (`RUSTFOLIO_STATIC_IMMUTABLE=core` default): `public, max-age=31536000, immutable`
   when the URL has `ver=` **and** the file is under `wp-includes/` or `wp-admin/` (core assets change only
   with the core version). With `=all-versioned`, also for theme/plugin assets with `ver=` (risk: a theme
   that edits a file without bumping its version serves the old file for a year; §6.2 offers content-hash
   versions instead). Otherwise `public, max-age=604800` as today. Uploads: `public, max-age=2592000`.
9. **Fast 404** (`RUSTFOLIO_FAST_404=true`, gated): a missing path under `wp-content/`, `wp-includes/` or
   `wp-admin/` with a static extension (`jpg|jpeg|png|gif|webp|avif|svg|ico|css|js|mjs|map|woff2?|ttf|eot|mp4|webm|mp3|pdf|zip`)
   gets a minimal 404 without booting WordPress (nginx `try_files … =404` behaviour). Measured today:
   11.99 ms CPU per such probe. Under parity, WordPress' themed 404 (Apache + `.htaccess` behaviour) is kept.
10. **Sensitive files** (coordinate with `04-security-hardening.md`): `static_path` serves any non-dot file in
    `wp-content/`; add a deny-list for backup/dump/archive patterns (`*.sql.gz`, `*.bak`, `*~`,
    `*.swp`, `*.log.*`/`debug.log.1` rotations, `wp-content/upgrade/*`). `.log`, `.sql` and `.ini` are
    already blocked (`http_server.rs:202`), but `.sql.gz`, `.zip` backups or `.bak` files are served today.

Expected impact, from the measurements: dashicons 2.29 → ~0.25 ms CPU (9×), block-editor 53.8 → ~1.5 ms (35×)
with 18 % fewer bytes (br-11 349 KB vs gzip-6 427 KB). Large media stay at constant memory; video seeking
works. Effort **S** for items 4, 5 and 7 (quick fix, also needed by item 1 of the top 10), **M** for the
rest. Parity: neutral (decoded bodies identical; only transport headers change). Fast 404 is gated.

Quick interim fix (S, one file): `CompressionLayer::new().compress_when(SizeAbove(1024).and(NotForContentType::IMAGES)…)`
with `video/`, `audio/`, `font/woff2` and archive types excluded, plus `tower_http::services::ServeFile`
(feature `fs` is already enabled), which gives Range, `If-Modified-Since` and streaming. Its
`precompressed_*` support must not be used with sidecars next to WordPress files (they can go stale), and it
does not emit ETags.

### 4.2 Dynamic response compression

* Enable tower-http `compression-br`, `compression-zstd` (and keep gzip). Levels for dynamic responses: br 4
  (measured 1.02 ms for 131 KB, ratio ≈ gzip-6), zstd 3, gzip 5. Minimum size 1 KiB. Negotiate with q-values.
* Never compress responses that are already encoded (page-cache hits carry their own encodings) and never
  compress `206`.
* **BREACH**: compressed HTML that contains secrets (nonces) and reflected input (`s=` search, form echoes)
  is attackable over TLS. WordPress + `mod_deflate` has the same exposure. Mitigation
  (`RUSTFOLIO_BREACH_PADDING=true`, gated, only for authenticated HTML over TLS): append
  `<!-- rf:pad:<random 0–255 chars> -->` before `</body>`, which disrupts length oracles at negligible cost.
  Anonymous pages carry no per-user secrets (verified, §1.4) and are not padded.
* Expected impact: REST posts 40,879 → ~7,250 B (br-5 7,247; gzip 7,642 measured) for ~1 ms CPU; HTML
  pages 5–6× smaller.

### 4.3 HTTP/2, TLS, ACME, HTTP/3

* **h2c / HTTP/2**: enable axum `http2` (hyper-util's auto builder then serves h1 and h2 prior-knowledge).
  Browsers use h2 only over TLS, so the real value comes with built-in TLS.
* **TLS** (`RUSTFOLIO_TLS=off|files|acme`): `tokio-rustls` (rustls 0.23 + ring are already workspace
  dependencies) and `hyper_util::server::conn::auto::Builder` with ALPN `h2, http/1.1`; session tickets on;
  TLS 1.2+1.3; certificate hot-reload (watch files / ACME renewals); `Request.https = true` from the
  listener, not from headers.
* **ACME**: `rustls-acme` (TLS-ALPN-01 on :443, no port 80 needed) or `instant-acme` (HTTP-01 through the
  :80 listener, which otherwise 301-redirects to HTTPS). Account and certificates go to
  `RUSTFOLIO_DATA_DIR/acme/` (0600, **outside the web root**). Domains default to the hosts of `home` and
  `siteurl`; staging directory first, then production. HSTS belongs to `04-security-hardening.md`.
* **HTTP/3** (`RUSTFOLIO_HTTP3=false`, L): `quinn` + `h3` + `h3-quinn` on UDP :443 with the same rustls
  config, plus `Alt-Svc: h3=":443"; ma=86400`. `h3` is still 0.0.x; keep it experimental and behind a cargo
  feature.
* **Early hints (103)**: hyper 1.x has no public API for sending 1xx informational responses on the server
  side (only the automatic `100-continue`), so a native 103 is not feasible without patching hyper. Instead
  (`RUSTFOLIO_PRELOAD_LINKS=false`, gated): emit `Link: <…>; rel=preload` / `rel=modulepreload` headers for
  the first font files and the module scripts of cached HTML; Cloudflare and Fastly turn these into 103 at the
  edge. On a page-cache hit the HTML itself arrives in about a millisecond, which limits the benefit.
* **Keep-alive / timeouts** (top-10 #4; parity-neutral): `http1.header_read_timeout = 10 s` (needs
  `hyper_util::rt::TokioTimer`), idle keep-alive 75 s (wrap the IO in a timeout-on-idle adapter), h2
  `max_concurrent_streams = 100`, `keep_alive_interval`, a global connection limit
  (`RUSTFOLIO_MAX_CONNECTIONS`, 10,000; tower `ConcurrencyLimit` is per-request and is not enough), graceful
  shutdown on SIGTERM (drain 30 s). Request bodies: stream into memory up to 1 MiB, spill to a temp file
  above that, cap per route (`RUSTFOLIO_MAX_BODY`, default 256 MiB uploads, 2 MiB elsewhere). This replaces
  `to_bytes(body, MAX_BODY)` (`http_server.rs:71`), which today allows 256 MiB × concurrency of RAM.

Effort: h2c **S**; TLS + ACME **M**; timeouts/limits **S**; HTTP/3 **L**. Parity: neutral (opt-in transport).

---

## 5. (d) Images

### 5.1 Current state

* `image = { default-features = false, features = ["jpeg","png","gif","webp","bmp","ico"] }`
  (`crates/rf-media/Cargo.toml:29-30`). AVIF is explicitly not enabled.
* WebP encoding is **lossless only** (`WebPEncoder::new_lossless`, `rf-media/src/editor.rs:708`; the `image`
  crate has no lossy WebP encoder). A JPEG photo converted to WebP is therefore usually *larger*.
* Resampling: `imageops::resize(.., FilterType::Triangle)` (`editor.rs:611`), single-threaded, sub-sizes
  generated sequentially in the upload request.
* `wp_image_editor_supports(['mime_type'=>'image/avif'])` is false (`rf-media/src/js.rs:540-543`). AVIF uploads
  (allowed since WP 6.5 when the editor supports them) cannot get sub-sizes.
* `loading="lazy"`, `fetchpriority="high"` and `decoding` come from WordPress'
  `wp_get_loading_optimization_attributes` port (2 `fetchpriority` attributes on the TT5 home page). Nothing to
  add there.

### 5.2 Proposals

1. **Encoders** (cargo feature `modern-images`, on in release builds):
   * lossy WebP via `libwebp` (`webp` crate, vendored C build through `libwebp-sys`; pure-Rust lossy encoders
     are not production-grade yet). Quality: keep WordPress' defaults through the existing
     `wp_editor_set_quality` port (82 JPEG, 86 WebP, `rf-media/src/sizes.rs:202`).
   * AVIF encode via `ravif` (pure Rust, rav1e; speed 6, quality 60 ≈ JPEG 82 visually). Decode via the
     `image` crate's `avif-native` feature (dav1d C library) or `rav1d` once it is packaged. Without decode,
     keep AVIF uploads as WordPress does when the editor lacks support.
   * Report support truthfully through `wp_image_editor_supports` (the JS upload UI and `image_output_format`
     in REST read it).
2. **Generation on upload, WordPress-native** (`RUSTFOLIO_IMAGE_FORMATS=""|"webp"|"avif"`, default `""`,
   recommended `webp` for new installs): install an `image_editor_output_format` default of
   `{"image/jpeg": "image/webp"}` (or avif). This is WordPress' own mechanism since 5.8: sub-sizes are written
   in the new format and the original is kept. The attachment metadata is standard, so PHP WordPress reads
   the same DB without a plugin. Gated, because it changes `src`/`srcset` URLs.
   Multi-format output (`<picture>` with AVIF + WebP + JPEG fallback, Performance-Lab-style `sources` meta)
   is a phase-2 option (`RUSTFOLIO_IMAGE_PICTURE=true`) because it changes markup and metadata shape.
3. **Off the request path**: AVIF at speed 6 costs on the order of seconds of CPU per large image
   (estimate, not measured here; ravif was not available offline). Generate the extra formats in a bounded
   background job queue (persisted as a cron-like queue in an option or table), the way WordPress' REST
   upload already tolerates missing sizes (`missing_image_sizes` → `post-process` retries). The core sizes
   needed for the response stay synchronous.
4. **Parallel, SIMD resampling**: generate sub-sizes in parallel (rayon over sizes; they are independent)
   and use `fast_image_resize` (SIMD, Lanczos3/CatmullRom, closer to GD's bicubic
   `imagecopyresampled`). Pixel output already differs from GD (`editor.rs:6-11`), so this does not affect
   parity tests that compare files byte for byte. Expected: upload processing time ÷ (number of sizes ×
   SIMD gain). Effort **S–M**.
5. **Self-healing sub-sizes** (`RUSTFOLIO_IMAGE_HEAL_MISSING_SIZES=true`, gated): a 404 for
   `…/name-{W}x{H}.{ext}` (or `.webp/.avif`) under uploads whose original exists, **and** whose dimensions
   match a registered size computed by `image_resize_dimensions` for that original (or a size listed in its
   metadata), is generated once, written to disk, and served. Arbitrary dimensions stay 404, which closes the
   DoS vector of open resizers. Typical cases: a new theme with new sizes, or a migration that copied only
   originals.
6. **Dynamic resize endpoint** (off by default): `/_rf/img/<hmac>/<w>/<path>`, widths from an allowlist
   (srcset breakpoints), HMAC with `NONCE_SALT`-derived key, results cached on disk with LRU cleanup. Useful
   for headless clients. Effort **M**.
7. **Accept-negotiated formats on static URLs** (serve `x.jpg` as WebP when the browser accepts it) is
   **rejected as a default**: it needs `Vary: Accept`, which fragments CDN caches; markup-level formats (2)
   are better.

---

## 6. (e) Script and style delivery on the front end

### 6.1 Findings

* Block themes print **0 external stylesheets** on TT5's home page: WordPress inlines block CSS
  (`should_load_separate_core_block_assets` + `styles_inline_size_limit`). There is **1 module script** plus
  `modulepreload` for its static dependencies. Front-end concatenation (a `load-scripts.php` equivalent)
  has nothing to concatenate on block themes, and with HTTP/2 it brings little for classic themes either.
* The real cost is **58 KB of inline CSS repeated on every page** (−39 % to −45 % gzipped HTML without it,
  §1.3), which the browser cannot cache across pages.
* Admin `load-scripts.php` / `load-styles.php` already send a weak ETag, `Expires` +1 y and 304 (verified).
  The concatenated body is rebuilt on every request.

### 6.2 Proposals

1. **Externalize large inline styles** (`RUSTFOLIO_EXTERNALIZE_INLINE_CSS=false`, gated, threshold 4 KiB):
   `global-styles-inline-css`, block-support CSS and per-block inline CSS above the threshold become
   `<link rel="stylesheet" href="/wp-content/cache/rustfolio/css/<blake3>.css">`. The content-addressed files
   are served with `immutable` (same delivery path as §4.1 item 8, generated into the data dir and exposed by
   a dedicated route, not by writing into `web/`). Saves ~8–9 KB gzipped per page view for returning visitors
   and cuts page-cache memory by ~40 %. Risk: an extra round trip on the first view (negligible on
   h2/h3). Keep layout-critical small blocks (`wp-block-library-inline-css` …) inline.
2. **Content-hash asset versions** (`RUSTFOLIO_ASSET_VERSION=wp|content-hash`, gated): replace `ver=` of
   theme and plugin assets with a short content hash computed at boot and on file change. All versioned
   assets can then be `immutable` safely.
3. **Memoize `load-scripts.php`/`load-styles.php` output** by ETag in a small LRU (parity-neutral, S). Admin
   page loads stop rebuilding the 1–2 MB concatenation.
4. **Classic themes on HTTP/1.1 only** (`RUSTFOLIO_CONCAT_ASSETS=false`, gated, M, low priority):
   concatenate the `WP_Styles`/`WP_Scripts` queue into hashed bundles, respecting dependencies, `media`,
   inline `before`/`after` data, `defer`/`async` strategies and conditional groups. It is only worth it
   when there is no h2; implement it only if users ask.

---

## 7. Configuration reference

Configuration comes from `wp-config.php` constants (read by `rf_core::config`, like `RUSTFOLIO_BRANDING`),
and each constant can be overridden by an environment variable of the same name. **`RUSTFOLIO_PARITY=true`
forces every gated item off**, together with the persistent object cache and internal cron.
`RUSTFOLIO_DATA_DIR` defaults to `<web_root>/../rustfolio-data` and must not be inside the web root (refuse
to start otherwise).

| constant | default | parity | notes |
|---|---|---|---|
| `RUSTFOLIO_PARITY` | `false` | – | master switch for difftest / parity tests |
| `RUSTFOLIO_DATA_DIR` | `<web_root>/../rustfolio-data` | – | caches, sidecars, ACME |
| `RUSTFOLIO_OBJECT_CACHE` | `memory` | `off` | `off` \| `memory` \| `redis` |
| `RUSTFOLIO_OBJECT_CACHE_MAX_MEMORY` | `128M` | | L2 byte budget |
| `RUSTFOLIO_OBJECT_CACHE_MAX_TTL` | `0` (none) | | `300` when `RUSTFOLIO_EXTERNAL_WRITERS` |
| `RUSTFOLIO_OBJECT_CACHE_VERIFY` | `0` | | shadow-verify sample ratio |
| `RUSTFOLIO_EXTERNAL_WRITERS` | `false` | | PHP/wp-cli writes to the same DB |
| `RUSTFOLIO_REDIS_URL` / `_PREFIX` / `_COMPAT` | unset / `rf:<db>:<prefix>:` / `rustfolio` | | `_COMPAT=wp-redis` for a shared PHP namespace |
| `RUSTFOLIO_CACHE_SYNC` | `none` | | `none` \| `db` \| `redis` (multi-instance invalidation) |
| `RUSTFOLIO_PAGE_CACHE` | `true` | `false` | |
| `RUSTFOLIO_PAGE_CACHE_MAX_MEMORY` | `256M` | | |
| `RUSTFOLIO_PAGE_CACHE_TTL` / `_404_TTL` / `_STALE` / `_GRACE` | `3600` / `60` / `60` / `21600` | | seconds |
| `RUSTFOLIO_PAGE_CACHE_SOFT_PURGE` | `0` | | SWR after content changes (0 = strict) |
| `RUSTFOLIO_PAGE_CACHE_INVALIDATION` | `generation` | | `generation` \| `tags` (phase 2) |
| `RUSTFOLIO_PAGE_CACHE_REST` / `_FEEDS` / `_SEARCH` | `true` / `true` / `true` | | search ≤ 10 % of the budget |
| `RUSTFOLIO_PAGE_CACHE_IGNORE_QUERY_ARGS` | `utm_*,fbclid,gclid,gbraid,wbraid,msclkid,mc_cid,mc_eid,_ga,_gl,yclid,igshid` | | |
| `RUSTFOLIO_PAGE_CACHE_STRIP_IGNORED_ARGS` | `true` | | strip before rendering (exact cache) |
| `RUSTFOLIO_PAGE_CACHE_MAX_VARIANTS` | `16` | | query variants per path |
| `RUSTFOLIO_PAGE_CACHE_BYPASS_COOKIES` / `_BYPASS_PATHS` | core list / empty | | appended to the built-in lists |
| `RUSTFOLIO_PAGE_CACHE_DISK` | `false` | | persistent tier in the data dir |
| `RUSTFOLIO_PAGE_CACHE_WARM` / `_WARM_CONCURRENCY` | `top:200` / `1` | | |
| `RUSTFOLIO_PAGE_CACHE_HEADER` | `true` | `false` | `X-RF-Cache`, `Age` |
| `RUSTFOLIO_PAGE_CACHE_VERIFY` | `0` | | shadow re-render ratio |
| `RUSTFOLIO_HTML_CACHE_CONTROL` | `public, max-age=0, must-revalidate` | (none) | browsers revalidate |
| `RUSTFOLIO_CDN` / `_S_MAXAGE` / `_PURGE_*` | `none` / `0` / unset | | |
| `RUSTFOLIO_CRON` | `internal` if the page cache is on, else `wp` | `wp` | `wp` = loopback like WordPress |
| `RUSTFOLIO_COMPRESSION` | `br,zstd,gzip` | same | transport only |
| `RUSTFOLIO_COMPRESSION_MIN_SIZE` | `1024` | | |
| `RUSTFOLIO_BREACH_PADDING` | `true` (TLS + authenticated HTML only) | `false` | |
| `RUSTFOLIO_STATIC_PRECOMPRESS` | `background` | same | `off` \| `background` \| `startup` |
| `RUSTFOLIO_STATIC_HOT_CACHE` / `_HOT_MAX_FILE` / `_REVALIDATE` | `64M` / `1M` / `2s` | same | |
| `RUSTFOLIO_STATIC_IMMUTABLE` | `core` | same | `off` \| `core` \| `all-versioned` |
| `RUSTFOLIO_STATIC_MAX_AGE` / `_UPLOADS_MAX_AGE` | `604800` / `2592000` | same | |
| `RUSTFOLIO_FAST_404` | `true` | `false` | |
| `RUSTFOLIO_WATCH_FILES` | `true` | `false` | inotify on themes/plugins → purge |
| `RUSTFOLIO_TLS` (+ `_CERT`, `_KEY`) | `off` | same | `off` \| `files` \| `acme` |
| `RUSTFOLIO_ACME_DOMAINS` / `_EMAIL` / `_DIRECTORY` | hosts of home/siteurl / unset / Let's Encrypt | | |
| `RUSTFOLIO_LISTEN_HTTPS` / `RUSTFOLIO_HTTP_REDIRECT` | `0.0.0.0:443` / `true` | | used only with TLS |
| `RUSTFOLIO_HTTP2` / `RUSTFOLIO_HTTP3` | `true` / `false` | same | |
| `RUSTFOLIO_HEADER_READ_TIMEOUT` / `_KEEPALIVE_TIMEOUT` | `10s` / `75s` | same | |
| `RUSTFOLIO_MAX_CONNECTIONS` / `RUSTFOLIO_MAX_BODY` | `10000` / `256M` uploads, `2M` other | same | |
| `RUSTFOLIO_TRUSTED_PROXIES` | empty | same | CIDRs allowed to set `X-Forwarded-*` |
| `RUSTFOLIO_PRELOAD_LINKS` | `false` | `false` | `Link` preload headers |
| `RUSTFOLIO_IMAGE_FORMATS` | `""` | `""` | `webp` \| `avif` (output format mapping) |
| `RUSTFOLIO_IMAGE_PICTURE` | `false` | `false` | phase 2 |
| `RUSTFOLIO_IMAGE_HEAL_MISSING_SIZES` | `true` | `false` | |
| `RUSTFOLIO_IMAGE_RESIZE` | `fast` (SIMD Lanczos3, parallel) | `fast` | pixels already differ from GD |
| `RUSTFOLIO_EXTERNALIZE_INLINE_CSS` | `false` | `false` | threshold `4K` |
| `RUSTFOLIO_ASSET_VERSION` | `wp` | `wp` | `content-hash` |

CLI (new `rustfolio` subcommands, M): `rustfolio cache flush [--object|--page|--static]`,
`rustfolio cache stats`, `rustfolio cache warm`, `rustfolio assets precompress`. An admin-bar "Purge cache"
item for administrators (gated, with a nonce) and a Site Health panel (hit ratios, memory, last purge
reason).

---

## 8. Verification strategy

1. **Difftest stays the oracle.** Parity mode turns the gated features off. Add a difftest profile with
   `RUSTFOLIO_PARITY=false, RUSTFOLIO_OBJECT_CACHE=memory, RUSTFOLIO_PAGE_CACHE=true` that requests every URL
   **twice** and requires both bodies to equal PHP's (minus documented header differences). The second
   request is a cache hit.
2. **Invalidation property test** (`rf-cache/tests/invalidation.rs`): random sequences of mutations
   (publish, update, trash, schedule+run cron, approve/spam a comment, edit a term, edit a menu, move a
   widget, update an option, switch theme, save customizer, update a user profile, Heartbeat `_edit_lock`,
   autosave) interleaved with GETs of a fixed URL set. After each step, compare the cached response with an
   uncached render (`RUSTFOLIO_PAGE_CACHE=false` in a second Ctx on the same DB). Any difference is a missing
   invalidation. Also count **spurious** purges: Heartbeat, autosave, login, cron and transient writes must
   cause 0.
3. **Shadow verification in production** (`RUSTFOLIO_PAGE_CACHE_VERIFY=0.01`,
   `RUSTFOLIO_OBJECT_CACHE_VERIFY=0.01`): re-render or re-read in the background and log mismatches with key,
   generation and the last purge reason.
4. **HTTP conformance tests** for §4.1: Range (single, multi, suffix, unsatisfiable, `If-Range`), conditional
   matrix, encoding negotiation with q-values, `HEAD`, sidecar staleness after mtime changes, no compression
   for media, constant memory for a 1 GiB file.
5. **Bench additions** (`bench/endpoints.toml`, by the bench owner): `static-js-gzip`, `static-js-br`,
   `front-*` with the page cache warm, `front-*` with object cache only. Report CPU ms/req and SQL/req, and
   make the harness pass `--disable-compression` for the existing identity baseline (§1.2 note).

---

## 9. Sequencing and dependencies

1. Week 1 (S items, parity-neutral): static fix (Range, streaming, predicate, conditionals), HTTP timeouts
   and limits, trusted proxies, `wp_cache_*` API completion and consolidation (one `last_changed`, one
   `wp_is_mobile`, group policy). These fix measured defects and unblock everything else.
2. Weeks 2–3: L2 object cache + options/transients routing; internal cron; dynamic br/zstd; precompressed
   sidecars + hot cache.
3. Weeks 3–5: page cache phase 1 (`rf-cache`), the invalidation property test, warming, `X-RF-Cache`, fast 404.
4. Then: TLS + ACME + h2; images (lossy WebP/AVIF, parallel resize, healing); CDN integration; Redis + sync +
   PHP bridge; inline-CSS externalization; page-cache phase 2 tags; HTTP/3.

Interactions with other tracks: the DB-layer fixes (no per-query `COM_PING`, cache priming to reach PHP's
query counts) make cold renders cheaper and stay necessary: the object cache hides them only when warm. The
bounded worker pool / allocator work (memory growth of the blocking pool) matters less once hits no longer
use `spawn_blocking`. Security hardening (`04-security-hardening.md`) owns HSTS, CSP and the static
deny-list details; this document only adds the cache-specific rules (Host allowlist, trusted proxies,
`RUSTFOLIO_DATA_DIR` outside the web root, BREACH padding).

---

## Appendix A — How the measurements were taken

```bash
# scratch copies (dropped afterwards): wp_ref → rf_plan_cache_php (+ bench gen-content.php, /%postname%/)
#                                      rf_plan_cache_php → rf_plan_cache_rs (URLs :8361 → :8362)
php -S 127.0.0.1:8361 -t <copy of /var/www/wprust/wordpress> router.php          # PHP side (counts/sizes only)
RUSTFOLIO_WEB_ROOT=<symlinked web root> RUSTFOLIO_LISTEN=127.0.0.1:8362 target-bench/release/rustfolio
oha -z 5s -c 32 --no-tui --output-format json [--disable-compression] <url>      # + /proc/<pid>/stat CPU delta
# persistent-object-cache experiment: a measurement-only object-cache.php drop-in (WP_Object_Cache persisted
# to a file between requests, non-persistent groups honoured) + a mu-plugin logging $wpdb->num_queries.
# Compression sizes/times: Python zlib/gzip/brotli on the same files and bodies.
# Slowloris/idle checks: raw sockets sending a partial header / idling after one response.
```

Everything ran while the machine was shared (load average 12–28). Use the ratios (CPU per request, bytes,
query counts), not the absolute req/s.
