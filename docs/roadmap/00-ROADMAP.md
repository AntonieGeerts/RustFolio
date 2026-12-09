# 00 — RustFolio roadmap: faster, more secure, better than WordPress

Status: synthesis / plan (2026-12-09). Nothing under `crates/`, `web/` or `bench/` was changed to write this document.
It merges and prioritises the five design documents in this folder:

| doc | topic | its own top-10 |
|---|---|---|
| [01-performance-db.md](01-performance-db.md) | DB layer, query counts, CPU/allocation profiles, workers and memory | §6 |
| [02-caching-and-delivery.md](02-caching-and-delivery.md) | object cache, page cache, static/dynamic HTTP delivery, TLS, images | §0 |
| [03-security-audit.md](03-security-audit.md) | audit of the current code (S-01 … S-21) | §6 |
| [04-security-hardening.md](04-security-hardening.md) | native security features that replace WordPress security plugins (F1 … F13) | §7 |
| [05-cms-improvements.md](05-cms-improvements.md) | plugin strategy, honesty, config, CLI, gateway, modules, deployment | §12 |

References like `01 P-DB1`, `02 #6`, `03 S-05`, `04 F3` or `05 C6` point to the item in the source document, which
holds the evidence (file:line, measurements, reproduction commands). This document does not repeat the evidence
except where it decides a priority.

Legend:

* **Effort**: S ≤ 1 day, M ≤ 1 week, L > 1 week (one engineer).
* **Parity class** (how the item behaves under `RUSTFOLIO_PARITY`, §2.2):
  **N** = neutral (no output change, always on) ·
  **A** = PHP/Apache behaviour that WordPress hosts already have (always on, also in parity mode) ·
  **S** = output- or behaviour-changing switch (secure default, forced to WordPress behaviour in parity mode) ·
  **S\*** = output-neutral but changes state or DB side effects (forced off in parity mode).
* **Lane** = the work package that owns the crate (§5). Two lanes never edit the same crate.

---

## 0. Executive summary

**Where RustFolio stands** (bench `results/20261208-230038`, preliminary, busy machine; 01 §2.6 same-window
prototype):

* Faster than PHP on bootstrap-bound pages: login 2.1×, XML-RPC 1.9×, robots 1.5×, cold start ~5×, idle memory
  36 vs 60 MiB.
* **Slower** on DB-heavy pages: rest-posts 0.86×, admin dashboard 0.91×, options-general 0.36×. The causes are
  known and mostly cheap: regexes compiled per request (2,443 on options-general), deep copies of `Value` trees
  (≈ 50 % of CPU is malloc/free), a MySQL `COM_PING` before every statement (121 round trips vs PHP's 33), and
  missing WordPress cache priming (61 statements vs 28–32).
* **Not safe for production yet.** Two crashes take down the whole process (03 S-01/04 F1: one 9–17 KB anonymous
  GET; 03 S-02: a contributor's nested-block post). Anonymous memory, CPU and slowloris denial of service are easy
  (03 S-03…S-05, 04 F2–F4). In PHP, a request dies alone; in RustFolio, all requests share one process. That
  architectural difference is what the first phase must compensate for.
* **Not honest yet about compatibility.** Activating a PHP plugin silently does nothing; opening the Plugins screen
  on a shared DB deactivates the PHP site's plugins; classic themes render blank pages; `wp-config.php` values
  that use `getenv()` silently fall back to `wordpress`/`root` (05 C5–C10).

**Where it can go** (projections in 01 §4.3 and 02 §3.11, to be verified with instruction counts):

| | today vs PHP | after P0 | after P1 | P1 + object cache | P2 page cache hit |
|---|---:|---:|---:|---:|---:|
| rest-posts | 0.86× | ~1.5× | ~5× | ~10× | n/a (REST cached ≈ static) |
| options-general (admin) | 0.36× | ~1.7× | ~6× | ~9× | n/a (logged in) |
| bootstrap-bound (login, robots) | 1.5–2× | ~4× | ~10× | ~10× | — |
| anonymous front page | not served yet | ≤ PHP query count | ~5× | ~10× | **100–500×** less CPU per hit |

**The plan in one paragraph.** P0 (≈ 2 weeks) stops the crashes and DoS vectors, takes the ~4× cheap performance
wins, and lays the foundations every later item needs: one settings/parity registry, crate splits that let eight
engineers work in parallel, and regression gates (crash corpus, query/allocation budgets, parity difftest). P1
(≈ 4 weeks) makes RustFolio structurally faster than PHP (no copies, process-level memoisation, pinned DB
connections, in-process object cache) and secure by default (login protection, hardened-defaults pack, static and
outbound hardening), and makes compatibility honest (`rustfolio doctor`, plugin badges). P2 (≈ 6 weeks) replaces
the typical WordPress plugin stack natively: page cache, 2FA, audit log, CLI, deployment pack, SEO/SMTP/redirects
modules, TLS, and (if the product owner approves) the PHP gateway for sites that still need PHP plugins. P3 opens
an ecosystem: WebAssembly plugins, CSP nonces, passkeys, backups, signed updates, Redis/CDN, more modules.

---

## 1. Inputs reconciled

### 1.1 Overlaps merged into one item

| roadmap item | merges |
|---|---|
| P0-H1 process-safety hotfix | 03 #1 #2 #5, 04 #1 (F1/F2), 03 S-18 |
| P0-E1 request limits, timeouts, admission | 01 P-RT1, 02 #4, 03 #3 #4, 04 #2 (F3/F4) |
| P0-E2 trusted proxies / client IP | 02 #4 (part), 03 S-11, 04 #3 (F5) |
| P0-E3 static delivery correctness | 02 #1, 03 #8 (S-10), 04 #5 (F6) |
| P0-S1 one outbound HTTP path | 03 #6 (S-06/07/08), 04 #4 (F7) |
| P1-K1 object cache | 01 P-Q7, 02 #2 #3, 04 —, 05 (`[cache] object`) |
| P1-O1 observability | 01 P-OBS1, 04 §4.22, 05 #9 |
| settings and parity registry | 02 §7, 04 §1.2, 05 §7 |

### 1.2 Conflicts between the documents, and how this roadmap resolves them

| topic | conflict | resolution (engineering decision unless marked **PO**) |
|---|---|---|
| Config precedence | 02: env overrides wp-config constant. 04: constant/env locks, then `rustfolio_security` option, then profile. 05: CLI > env > toml > wp-config > defaults | One order for everything: **CLI flag > env `RUSTFOLIO_*` > `rustfolio.toml` > `wp-config.php` constant > admin option > profile default**. Any source above "admin option" locks the setting in the UI ("Defined in …"). |
| Body limits | 02: 2 MiB non-upload, 256 MiB uploads. 03: 8 MiB default. 04: 8M post / 64M upload | `RUSTFOLIO_POST_MAX_SIZE` = **8M** (PHP default `post_max_size`) for every non-upload body; `RUSTFOLIO_UPLOAD_MAX_FILESIZE` = **64M**, streamed to a temp file, only on upload routes (`async-upload.php`, `media-new.php`, `POST /wp/v2/media`, WXR import). Outside parity: 413. In parity: PHP-style discard (empty `$_POST`), and `wp_max_upload_size()` must report what the PHP reference reports. |
| Header-read timeout | 02: 10 s. 04: 20 s | **20 s** for headers plus a 500 B/s minimum body rate after the first 20 s (Apache `mod_reqtimeout` defaults); keep-alive idle **75 s**. All configurable; class A. |
| Worker count | 01: 2×CPU (min 4, max 64). 04: admission "2 × pool" | Workers = 2×CPU; DB pool max = workers (never above `max_connections/2`); queue 1024; queue wait 30 s → 503 + `Retry-After`. |
| Allocator | 01: jemalloc (measured: malloc share 50 → 26 %). 05: musl static binary + mimalloc (not measured) | **jemalloc** for the default glibc build. The musl/static target picks mimalloc only after the same bench shows it within 5 % (P2-C3). |
| Object cache default | 02 §7: `memory` on by default. 01: "behind configuration". 05 toml: `object = "memory"` | Default `memory` (S\*, forced off in parity) **unless** external writers are declared (`RUSTFOLIO_EXTERNAL_WRITERS`, set automatically by the PHP gateway), which caps TTLs at 300 s and needs the bridge epoch. Ship it default-on only after the warm-cache difftest and shadow verification pass (P1 exit). **PO D3** confirms. |
| Page cache default | 02 §7: `true`. 05 toml: `page = "off"` | **Off in 0.x**, on by default once the invalidation property test and production shadow verification have run clean (P2 exit). **PO D3**. |
| Trusted proxies default | 02/03/04: empty. 05 toml example: `["127.0.0.1/32"]` | **Empty** (equals PHP: forwarded headers ignored). Docker/systemd templates set their own proxy explicitly. |
| nosniff on static files | 03 #8: part of the static PR. 04 §5: switch | `X-Content-Type-Options: nosniff` on static files is class S (header change), default on. `.htaccess` deny and symlink containment are class A (on in parity too). |
| CSP "phase A + login enforced" | 04 #7 lists login enforcement in the defaults pack; 04 §4.9 says login enforcement needs nonce plumbing (phase B, M–L) | P1 ships **CSP phase A only** (`object-src 'none'; base-uri 'self'`, report-only elsewhere). Enforced login CSP moves to P3 with the nonce plumbing. |
| Pingback SSRF reachability | 04 F7 says anyone can reach internal addresses through `pingback.ping`; 03 shows pingback already disables redirects | Severity of the redirect issue stays Medium (contributor paths: oEmbed, url-details). The P0-S1 fix is unchanged. |
| Block nesting cap | 03 #2 proposes 512; PHP renders 2,000 deep | Cap at **512** in render, serialize and kses with 64 MiB stacks + `stacker`. Output differs from PHP only above depth 512, which no editor produces; recorded as a documented divergence in rf-difftest. |
| Server-Timing | 01: switch, off by default. 05: "admins" | `RUSTFOLIO_SERVER_TIMING = admins` (only for users with `manage_options`), off in parity. |

---

## 2. Ground rules for every item

### 2.1 Compatibility contract (unchanged)

Existing WordPress databases, URLs, block themes, REST/XML-RPC clients and hook semantics keep working. Internal
optimisations do not change output. Every behaviour change is a setting with a secure default, and parity mode
restores WordPress behaviour. Memoisation must follow 01 §3.4's **hook-bypass rule**: if a request-local callback is
attached to a filter the memoised value depends on, compute it exactly as WordPress does.

### 2.2 One settings and parity registry (P0-F1, prerequisite of every class-S/S\* item)

`RUSTFOLIO_PARITY` does not exist in the code yet (`grep -rn RUSTFOLIO_PARITY crates/` → nothing), and neither does
`RUSTFOLIO_BRANDING`. Every document assumes it. Build it once, in rf-core, before any switch lands:

```rust
// rf-core/src/settings.rs
pub enum Class { Neutral, ApacheParity, Switch, State }          // N, A, S, S*
pub struct Setting {
    pub key: &'static str,            // "RUSTFOLIO_PAGE_CACHE" (constant + env name)
    pub toml: &'static str,           // "cache.page"
    pub class: Class,
    pub default: Value,               // profile-independent default
    pub profile: Option<fn(Profile) -> Value>, // Standard / Strict / Compat (04 §1.2)
    pub parity: Option<Value>,        // required for Switch/State: the WordPress behaviour
    pub secret: bool,                 // redacted in `rustfolio config check`
    pub doc: &'static str,
}
pub struct Settings { /* resolved values + source per key */ }
impl Settings {
    pub fn get<T: FromValue>(&self, key: &str) -> T;             // parity already applied
    pub fn source(&self, key: &str) -> Source;                   // Cli | Env | Toml | WpConfig | Option | Default
    pub fn parity(&self) -> bool;
}
// registration: every crate declares its settings in `register(b)`: b.setting(Setting { .. })
// lives in an App registry slot as RwLock<Arc<Settings>>; `update_option_rustfolio_*` swaps it;
// pre-dispatch code (rf-edge) reads it without a Ctx.
```

Rules enforced by tests (QA lane):

* A unit test fails if a `Switch` or `State` setting has no `parity` value.
* rf-difftest runs with `RUSTFOLIO_PARITY=true` and fails if any response carries a header, cookie attribute,
  `<meta>`, class or comment that only RustFolio emits (04 §6).
* A second difftest profile (`parity=false`, object cache + page cache on) requests every URL twice and requires
  identical bodies to PHP on both requests, apart from a documented header allow-list (02 §8).
* The benchmark reports both modes ("parity" and "default").
* `rustfolio config check` prints every effective value with its source, secrets redacted (05 §7).

### 2.3 Definition of done for any roadmap PR

1. `cargo test` for the touched crates, plus rf-difftest in parity mode, byte-identical.
2. For performance PRs: the instruction-count / query-count / allocation-count budgets (P0-Q2) do not regress; the
   PR states the measured delta (counts, not wall-clock: the machine is shared and loaded).
3. For security PRs: a regression test in the crash/robustness corpus or the security suite.
4. For S/S\* items: the setting is registered (§2.2), documented, and has its parity value.

---

## 3. Phases

Each item: **ID — title** · source · lane(s) / crate(s) · depends on · parity · effort · success criterion.

### Phase −1 — prerequisites (already planned elsewhere)

* Wave-3 integration merged (front controller, admin-content/site screens, rest-site). **No roadmap PR starts
  before this, except P0-H1**, which is coordinated with the integrator because it crashes the server.
* Naming/version pass (RustFolio 0.0.1, `$wp_version` stays 7.1.5) and the full rebrand pass
  (`post-integration-todo.md`). The rebrand reads `RUSTFOLIO_BRANDING` through P0-F1's registry; if it lands first, it
  uses a temporary constant read that P0-F1 replaces.

### Phase P0 — stop the bleeding, take the cheap 4×, lay foundations (≈ 2 weeks)

**Exit criteria (all must hold):**

* Crash corpus (nested query string / form / cookie 10k deep, 100k `a[]=` appends, 1M-variable body, nested blocks
  10k deep, IXR 80k attributes) — every request answers within 2 s and the process stays alive.
* `cargo audit` reports 0 vulnerabilities; `cargo deny` passes; `unsafe_code = "forbid"` in workspace lints.
* Slowloris socket closed ≤ 20 s; 4 × 200 MB POST to `wp-login.php` keeps peak RSS < 150 MB (today 2.98 GB); a
  256 MiB `.mp4` streams with constant memory, `Range` → 206, no gzip.
* rest-posts ≤ 27 statements and ≤ 30 DB round trips per request (today 61 / 121; PHP 28–32 / 33), ≤ 300 M
  instructions (today 498 M).
* options-general ≤ 300 M instructions (today ~1.35 G) and p50 at or below PHP in the same window.
* `bench_bootstrap` logged-out ≤ 1.5 ms (today 4.7 ms); peak RSS at c=64 ≤ 500 MiB (today 1.1 GiB), idle ≤ 250 MiB.
* rf-difftest byte-identical with `RUSTFOLIO_PARITY=true`.

| ID | item | source | lane · crates | deps | parity | effort | success criterion |
|---|---|---|---|---|---|---|---|
| **P0-H1** | **Process-safety hotfix.** `parse_str`/cookies/multipart: nesting 64, 1,000 vars, O(1) `[]` append, iterative `normalize_lists`. Blocking-thread stack 64 MiB. Block nesting cap 512 + `stacker` in render/serialize/kses. `unserialize` depth 4096. IXR duplicate-attribute check made linear: `attributes().with_checks(false)` + a `HashSet` at `rf-xmlrpc/src/ixr.rs:606` (quick-xml ≥ 0.41 is not in the offline registry; upgrade when available). XML-RPC body cap. | 03 S-01 S-02 S-05 S-18, 04 F1 F2 | one engineer, coordinated window: rf-core `http.rs` `php.rs`, rustfolio `main.rs`, rf-blocks, rf-formatting, rf-xmlrpc | — | A (closer to PHP) | S–M | crash corpus passes; 80k-attribute IXR ≤ 100 ms |
| **P0-F1** | **Settings/parity registry** (§2.2) + **config overhaul**: `rustfolio.toml`, `RUSTFOLIO_*` and `WORDPRESS_*` (Docker image) env vars, small `wp-config.php` expression evaluator (`getenv`, `getenv_docker`, `?:`/`??`, `__DIR__`, `dirname(__FILE__)`, concatenation), loud errors; refuse to start when `DB_NAME` or salts are unresolved; `_FILE`/secrets-file sources | 02 §7, 04 §1.2 §4.17, 05 #2 (C10) | CORE · rf-core `settings.rs` `config.rs` | — | N (registry), A (refuse to start instead of connecting to `wordpress`/`root`) | M | Docker-style wp-config boots the right DB; registry test (every S has a parity value) green |
| **P0-F2** | **Crate splits for parallel ownership** (§5.2): `rf-db` out of `rf-core/src/db.rs` (re-exported as `rf_core::db`, 51 caller files unchanged); `rf-edge` out of `crates/rustfolio/src/http_server.rs` + server setup in `main.rs`; `rf_core::edge::{PreDispatch, PostResponse}` traits so rf-cache and rf-security can act before `spawn_blocking` without the edge depending on them | this doc | DATA (rf-db), EDGE (rf-edge), CORE (traits) — day 1–2, before other P0 PRs in those crates | — | N | S each | workspace builds, all tests unchanged |
| **P0-E1** | **Request limits, timeouts, admission**: body limits (§1.2), streamed multipart to `tempfile`, body parsed inside the worker; header/body timeouts; connection cap; fixed worker pool (named threads, 64 MiB stacks), bounded queue → 503 + `Retry-After`; cooperative `max_execution_time` deadline checked in `Ctx`/hooks | 01 P-RT1, 02 #4, 03 #3 #4, 04 #2 | EDGE · rf-edge; CORE · `Ctx` deadline | P0-F2 | A | M | slowloris/body criteria above; c=64 load: no 512-thread growth |
| **P0-E2** | **Trusted proxies / client IP**: forwarded headers only from `RUSTFOLIO_TRUSTED_PROXIES` (default empty); `Request::client_ip`; directory redirects use the canonical `home` host | 02 #4, 03 S-11 S-21, 04 #3 F5 | EDGE · rf-edge | P0-F1, P0-F2 | A (spoofed XFP no longer changes output: matches PHP) | S | spoofed `X-Forwarded-Proto` from a non-proxy changes nothing |
| **P0-E3** | **Static delivery correctness**: compression predicate (never on the fly for media/compressed types), streaming bodies, `Range`/206/`If-Range`, `If-Modified-Since`, weak and list `If-None-Match`, per-encoding ETag; `.htaccess` deny emulation and symlink containment (A); backup/log extension deny + `nosniff` (S) | 02 #1, 03 #8, 04 #5 | EDGE · rf-edge `static_files.rs` | P0-F2 | A + S | M | HTTP conformance tests (02 §8.4); dashicons gzip CPU 2.29 ms → served from cache in P1 |
| **P0-S1** | **One outbound HTTP path**: per-hop redirect validation (`validate_redirects`), IP pinning (one DNS resolution), IPv6 private ranges, 32 MiB global cap, 150 KB url-details; delete rf-media's private oEmbed client | 03 #6, 04 #4 | CORE · `http_api.rs`; CONTENT · rf-media `oembed.rs`/`editor.rs`, rf-rest-site `misc.rs` | — | N (WordPress behaviour) | S–M | SSRF table (03 §6): 169.254.169.254, `[::1]`, AAAA-only host, `user:pass@`, 302 → loopback → all `http_request_failed` |
| **P0-S2** | **SQL safety**: drop `NO_BACKSLASH_ESCAPES` from the session `sql_mode` at connect, refuse unsafe `DB_CHARSET` (GBK, Big5, SJIS…), one `esc_sql` enforced with clippy `disallowed_methods`, fix the quote-stripping fallback query | 03 #7 (S-09, S-17) | DATA · rf-db; CONTENT · rf-rest `posts_query.rs:332/379/434` | P0-F2 | N | S | search with `NO_BACKSLASH_ESCAPES` in server `sql_mode` stays correct |
| **P0-S3** | **Small security fixes**: `adminhash` with `hash_equals`; `subtle` for comparisons; `tempfile` for uploads; secrets redacted from logs; `/rustfolio-status.php` gated to `manage_options`/loopback; `wp-config.php` 0640; mail log outside the web root and redacted; rf-html `esc_url` `%0a` panic | 03 #10 S-13 S-21, 04 #10 F10 | CONTENT · rf-admin, rf-media; SEC · rf-auth, rf-install, rf-login; RENDER · rf-html; PRODUCT · binary | — | N | S each | unit test per fix |
| **P0-S4** | **Supply chain gates**: `cargo audit` + `cargo deny` (advisories, bans, sources) in CI, `cargo auditable build`, `[workspace.lints.rust] unsafe_code = "forbid"` | 03 S-20 | QA · root `Cargo.toml`, CI | — | N | S | CI red on a new advisory |
| **P0-P1** | **Regex hygiene**: `get_post_mime_types` (2,443 compiles/request), `get_file_data` (14 × 2), `post_template.rs:205,211,340` `LazyLock`; CI grep for `Regex::new(` outside `LazyLock`/caches | 01 P-C1 | CONTENT · rf-models `posts/counts.rs:217-228`, rf-l10n `l10n.rs:742-746`, rf-query; QA · CI grep | — | N | S | options-general 4× (measured on the prototype); `setup_theme` 7.9 → 0.7 ms |
| **P0-P2** | **No per-statement ping**: `with_check_health(false)`, retry once only on the first statement of a checkout; ping only when idle > 30 s | 01 P-DB1 (S part) | DATA · rf-db | P0-F2 | N | S | rest-posts 121 → 61 commands; −15–20 % latency (measured) |
| **P0-P3** | **jemalloc + bounded workers + release profile**: `tikv-jemallocator` global allocator (`background_thread`, `dirty_decay_ms:1000`), system-allocator feature fallback; `lto = "thin"`, `codegen-units = 1`, `debug = "line-tables-only"` | 01 P-RT2 P-RT3 | PRODUCT · binary; QA · root profile | P0-E1 (worker pool) | N | S | peak RSS 1.1 GiB → ≤ 500 MiB; malloc share ≤ 30 % (callgrind) |
| **P0-P4** | **WordPress-equivalent cache priming**: REST `update_post_author_caches` + `update_post_parent_caches`; `get_post_format` via the term cache; transient `[value, timeout]` in one query + `wp_prime_option_caches`; admin auth cookie validated once per request; dashboard rows into the post cache | 01 P-Q1 Q2 Q4 Q5 Q6 | CONTENT · rf-rest, rf-models, rf-admin; CORE · `options.rs`; SEC · rf-auth (memoised `determine_current_user`) | — | N | S (Q5: S–M) | rest-posts ≤ 27 statements; admin pages ≤ PHP's count |
| **P0-P5** | **Borrow, don't clone** (first wave): `block_has_support`, `wp_get_global_settings` via `Rc`, `effective_block`; `get_item_schema` cached per request like PHP's `$this->schema` | 01 #5 | RENDER · rf-blocks, rf-themejson, rf-supports; CONTENT · rf-rest | — | N | S–M | rest-posts −25–30 % instructions |
| **P0-Q1** | **Measurement tooling**: SQL capture proxy (`myproxy.py`, `capture.py`, `diff.py` from the 01 scratchpad) in `bench/scripts/sql-capture`; bench runs both parity and default modes; front-end endpoints enabled once wave 3 serves them; callgrind instructions-per-request job | 01 B1 B3, 02 §8.5 | QA · bench/ | — | N | S–M | per-endpoint query diffs and instruction counts in every run |
| **P0-Q2** | **Regression gates**: new test crate `rf-perfgate`: boots on bench content, asserts `Db::stats().statements ≤ budget` (PHP's count, then ratcheted) and allocations ≤ budget (counting `#[global_allocator]`); crash corpus (`robustness.rs`); rf-difftest parity profile + "no RustFolio-only artefacts in parity" check | 01 B2, 03 §6, 04 §6 | QA · rf-perfgate (new), rf-difftest | P0-F1; `Db::stats` from P1-D1 (statement counter can start with the existing `AtomicU64` in `db.rs`) | N | M | gates run in CI |
| **P0-C1** | **Compatibility honesty**: plugin status badges + activation guard for PHP plugins; `validate_active_plugins` never deactivates plugins whose files live elsewhere; classic theme → admin notice + 503 page (filled through the `render_classic_template` slot, so rf-frontend is not edited); refuse to start on a multisite DB | 05 #1 (C5 C6 C7 C9) | PRODUCT · rf-admin-site, binary | P0-F1 | S (badges, guard, 503; parity = WordPress behaviour); multisite guard N | S | pointing at a shared DB never changes `active_plugins`; classic theme no longer returns a blank 200 |

### Phase P1 — structurally faster than PHP, secure by default, honest (≈ 4 weeks)

**Exit criteria:**

* rest-posts ≤ 100 M instructions and ≤ 80 k allocations per request; ≥ 4× PHP p50 in the same window at c=1.
  options-general ≥ 5×; admin dashboard ≥ 4×; bootstrap ≤ 1 ms.
* With `RUSTFOLIO_OBJECT_CACHE=memory` and a warm cache: rest-posts ≤ 3 statements; warm-cache difftest profile
  byte-identical to PHP on every URL, twice; shadow verification (1 %) logs 0 mismatches over a 24 h soak.
* Static: precompressed hit ≤ 0.3 ms CPU for dashicons.min.css and block-editor.min.js (today 2.29 / 53.8 ms with gzip).
* Login: 220 failed attempts/s from one IP cost < 0.5 core (today saturates 14 cores); a recognised device still
  logs in during an attack; lost-password flood capped.
* Escaping oracle: 451 inputs × `esc_url`/`esc_attr`/`esc_html` → 0 differences from PHP (today up to 21).
* `rustfolio doctor` gives a verdict for the 19-plugin production site of 05 E2.

| ID | item | source | lane · crates | deps | parity | effort | success criterion |
|---|---|---|---|---|---|---|---|
| **P1-D1** | **Request-pinned connection + own pool**: lazily leased per `Ctx`, no ping, first-statement retry, `ROLLBACK` on drop; own pool (max = workers, acquire timeout 10 s → DB-error page, LIFO, idle close, `Db::stats`); `stmt_cache_size` 256; cheaper `DbRow` (`Arc<Columns>`) | 01 P-DB1 P-DB2 P-DB3 P-DB4 | DATA · rf-db; CORE · `Ctx::new` one line | P0-P2 | N | M | `FOUND_ROWS`/`LAST_INSERT_ID`/transactions behave like `$wpdb`; the three `FOUND_ROWS` workarounds removable |
| **P1-M1** | **Memo framework** `rf_core::memo` (token = theme + mtimes + options + hook fingerprint; bypass on request-local callbacks) + memos for `WP_Theme`, theme patterns, theme features, theme.json merge and style variations, block `SupportFlags` | 01 P-C3 | CORE · `memo.rs`; RENDER · rf-theme, rf-themejson, rf-blocks | P0-P5 | N (bypass rule) | M (L for all memos) | bootstrap ≤ 1 ms; admin header −120 M instructions |
| **P1-M2** | **REST core route table built once** (`Arc<RouteTable>` memoised on registry versions; `rest_api_init` still fires every request; overlay for plugin routes) | 01 P-C4 | CONTENT · rf-rest | P1-M1 | N | M | rest-post-single −52 % instructions |
| **P1-M3** | **Typed `Rc` cache values + cheap hooks + capability memo**: `get_rc`/`get_typed`; `get_post_rc`; Fx hashing in `Hooks`; cached `has_all`; lazy-argument `apply_filters_with`; current user `Rc<User>` + `allcaps` memo | 01 P-C2 P-C5 P-C6 | CORE · `cache.rs`, `hooks.rs`; CONTENT · rf-models | — | N | M | −10–15 % (cache), −8–12 % (hashing), options-general −15 % (caps) |
| **P1-M4** | **Block rendering `Value` traffic** and asset printing memo | 01 P-C7 P-C8 | RENDER · rf-blocks, rf-supports, rf-assets | P1-M3 | N | M | front single post instructions −30 % (to be measured once front is served) |
| **P1-K0** | **Complete and consolidate `wp_cache_*`**: groups (global, non-persistent), `expire`, `*_multiple`, `flush_runtime`, `flush_group`, `supports`, one `wp_cache_set_last_changed`, one `wp_is_mobile`, `wp_using_ext_object_cache()` | 02 #2 | CORE · `cache.rs`; CONTENT · rf-models (remove duplicates) | — | N | S | duplicate implementations gone (grep test) |
| **P1-K1** | **In-process persistent object cache** (L2): `rf_core::cache::Backend` trait; implementation in new crate `rf-objcache` (moka, TinyLFU, byte budget 128 MiB, per-entry TTL, tombstones for race-safe `add`, group generations); options/alloptions/notoptions and transients routed through it; shadow verification | 02 #3 §2, 01 P-Q7 | DATA · rf-objcache (new); CORE · trait + `options.rs` routing | P1-K0, P0-F1 | S\* (off in parity) | M | warm rest-posts ≤ 3 statements; warm difftest identical |
| **P1-K2** | **Internal cron scheduler** thread (no loopback request; `DISABLE_WP_CRON` honoured) | 02 #5 | CORE · `cron.rs` API; PRODUCT · binary thread | P0-F1 | S\* (`wp` in parity) | S | scheduled posts publish on time with zero traffic |
| **P1-E1** | **Precompressed static assets + hot cache**: br 11 / zstd 19 / gzip 9 sidecars in `RUSTFOLIO_DATA_DIR` (outside web root, validated by size + mtime), 64 MiB hot cache, `immutable` for versioned core assets | 02 #7 | EDGE · rf-edge | P0-E3 | N | M | static criteria above; −18 % bytes (br vs gzip) |
| **P1-E2** | **Dynamic compression negotiation** (br 4 / zstd 3 / gzip 5, q-values, min size 1 KiB); BREACH padding for authenticated HTML over TLS (S) | 02 #8, 03 S-21 | EDGE · rf-edge | P0-E1 | N (padding S) | S | REST posts 40,879 → ~7,250 B at ~1 ms CPU |
| **P1-E3** | **Fast 404** for missing static paths under `wp-content/`/`wp-includes/` (no WordPress boot) | 02 #9 | EDGE · rf-edge | P0-E3 | S (minimal 404 instead of themed) | S | probe flood 12 ms → ~0.05 ms CPU per request |
| **P1-X1** | **rf-security skeleton**: `rf-security-core` (no `Ctx`: sharded rate limiter, client-IP keys, config types) used by rf-edge through `PreDispatch`; `rf-security` (hooks, Settings → Security screen with profiles Standard/Strict/Compat, Site Health tests) | 04 §1.2 §1.3 §5 | SEC · rf-security-core, rf-security (new) | P0-F1, P0-E2, P0-F2 traits | N (skeleton) | M | screen shows each setting and its lock source |
| **P1-X2** | **Login brute-force protection**: per-IP exponential backoff, per-username lockout for unrecognised devices only (`rf_known_device` cookie), pre-dispatch 429, under-attack mode, lost-password throttle, timing equalisation, `rustfolio security unlock` | 04 #6 §4.3 (F9) | SEC · rf-security, rf-login, rf-auth; EDGE consumes `PreDispatch` | P1-X1 | S | M | login criteria above |
| **P1-X3** | **Hardened-defaults pack**: XML-RPC `restricted` (no multicall/pingback, app passwords only); user-enumeration protection (generic messages, `?author=N` 404, REST users without slugs for anonymous, no users sitemap); baseline headers + CSP phase A; `SameSite=Lax` (needs a SameSite parameter on `set_cookie`); `DISALLOW_FILE_EDIT` default true; installer setup token | 04 #7 §4.7–4.9 §4.15 §4.18 | SEC · rf-security, rf-xmlrpc, rf-install, rf-auth; CORE · `set_cookie` SameSite param | P1-X1 | S (each item its own setting) — **PO D2** | S–M | enumeration test table (04 F8 vectors) closed in Standard, open in parity |
| **P1-X4** | **Escaping consolidation**: one implementation of each `esc_*`/`wp_kses_bad_protocol`/`wp_strip_all_tags`/`esc_sql` in rf-formatting (rf-db for `esc_sql`); PHP oracle fixtures (451 × 3) and `cargo fuzz` targets; fail-closed fallbacks; each lane deletes its crate's copies; final lint by QA | 03 #9 (S-12) | RENDER · rf-formatting (canonical + fixtures); every lane in its own crates; QA · lint | — | N (fixes current parity bugs) | M | escaping oracle 0 diffs; `disallowed_methods` lint green |
| **P1-X5** | **Secrets and privacy defaults**: salt rotation (button + CLI), emoji script off, local Gravatar proxy, egress privacy mode, comment-IP retention | 04 #10 §4.17 §4.19 | SEC · rf-security; CORE · egress policy hook in `http_api.rs` | P1-X1, P0-S1 | S — **PO D2** | S–M | each setting toggles in the Security screen; parity identical |
| **P1-C1** | **`rustfolio doctor`** + `rustfolio config check`: environment, DB version, multisite, drop-ins, plugin static scan + curated known-plugin list, theme, unknown shortcodes in content, verdict and plan; JSON/HTML | 05 #3 §5.1 | PRODUCT · rf-cli (new) | P0-F1 | N | S → M | verdict for the 05 E2 site |
| **P1-O1** | **Observability basics**: JSON request logs with request id; Prometheus metrics on a separate listener (`Db::stats`, cache stats, limiter stats, worker queue); `/healthz` `/readyz`; `Server-Timing` for admins; `SAVEQUERIES` compatible query log | 01 P-OBS1, 04 §4.22, 05 #9 | EDGE · logs; PRODUCT · metrics listener; DATA · stats | P1-D1 | N (header: S) | S → M | metrics scraped in the bench run |

### Phase P2 — replace the WordPress plugin stack natively (≈ 6 weeks)

**Exit criteria:**

* Page cache: anonymous hit ≤ 0.25 ms CPU and ≥ 20k req/s at c=32 on front-home (bench, same machine);
  invalidation property test (02 §8.2) — 0 stale responses and 0 spurious purges (Heartbeat, autosave, login, cron,
  transients) over 10k random steps; production shadow verification clean for 2 weeks before default-on (**PO D3**).
* Front-end pages (home, single, archives, search, feeds) at or below PHP's query count (30 for `/`, 45 for a single
  post) and ≥ 5× PHP without the page cache.
* TOTP 2FA passes RFC 6238 Appendix B vectors; recovery codes single-use; Two Factor plugin usermeta round-trips
  (a site can move back to PHP).
* The 05 E2 site runs with `front = php` through the gateway and core screens/REST/login in Rust (only if **PO D1**
  approves the gateway); its operators' scripts run under the `wp` alias.
* `docker compose up` on a fresh server → setup wizard → working site (from the release checklist).

| ID | item | source | lane · crates | deps | parity | effort |
|---|---|---|---|---|---|---|
| **P2-K1** | **Full-page cache phase 1** (`rf-cache`): lookup before `spawn_blocking` via `PreDispatch`; strict request/response cacheability; key incl. query string; generation invalidation + semantic event filters; single-flight; TTL caps (nonce tick, comment auto-close); `X-RF-Cache`; warming; 404 caching; disk tier optional | 02 #6 §3 | DATA · rf-cache (new); EDGE · integration; CONTENT · rf-frontend `CacheHints` | P1-K1, P1-K2, P0-E2, P1-E2 | S (off in parity) | L |
| **P2-P1** | **Front-end priming and beyond-PHP batching**: port WordPress' priming one-to-one, then batched revision counts, multi-statement priming, per-process template-override memo | 01 §3.5 P-Q3 P-Q8 P-Q9 | CONTENT · rf-frontend, rf-query, rf-models; DATA · `get_results_multi` | P1-D1 | N (Q8: S\* with external writers) | M |
| **P2-X1** | **TOTP 2FA + recovery codes** (Two Factor plugin usermeta), wp-login.php interstitial, profile.php, API password lockout, admin nag / requirement (Strict) | 04 #8 §4.4 | SEC · rf-security, rf-login | P1-X1 | S | M |
| **P2-X2** | **Audit log**: async writer, `{prefix}rf_audit` table, Tools → Activity Log, syslog/JSON sink, retention | 04 #9 §4.12 | SEC · rf-security | P1-X1, P1-O1 | S | M |
| **P2-X3** | **Sessions UI + sudo mode; application-password scopes and expiry** | 04 §4.5 §4.6 | SEC · rf-security, rf-auth | P2-X1 | S — **PO D2** (expiry default) | S–M |
| **P2-X4** | **Uploads HTML/SVG sandbox** headers and remaining static switches | 04 §4.10 | EDGE · rf-edge | P0-E3 | S | S |
| **P2-X5** | **Process hardening**: Landlock (default on), hardened systemd unit, file-integrity manifest for `web/` (report) | 04 §4.14 §4.20 | PRODUCT · binary `sandbox.rs`, packaging/ | P2-C3 | N/S | M |
| **P2-C1** | **wp-cli-compatible CLI**: `user/option/post/term/cache/cron/rewrite/search-replace` (serialized-data aware)`/export/import/db/media`, `wp` multi-call alias | 05 #4 §9 | PRODUCT · rf-cli | P1-C1 | N | M |
| **P2-C2** | **PHP gateway (L1)** — *only with PO D1 approval*: deny-by-default routing from the `rustfolio-bridge.php` manifest, HTTP upstream first (FastCGI later), cache-epoch coherence, `front = rust|php|auto`; sets `RUSTFOLIO_EXTERNAL_WRITERS` | 05 #5 §3.3 | PRODUCT · rf-gateway (new); EDGE · upstream proxy; DATA · external-writer cache mode | P1-K1, P0-E2 | S (off by default, forced off in parity) | M |
| **P2-C3** | **Deployment pack**: release binary + embedded precompressed assets; `WP_CONTENT_DIR` outside the web root served (05 C11); Dockerfile + compose (optional php-fpm sidecar); systemd unit + timer; musl/static variant (allocator decided by bench) | 05 #6 §8 | PRODUCT · binary, packaging/; EDGE · content-dir serving | P1-E1 | N | S–M |
| **P2-C4** | **Native modules, first three**: SMTP settings + DKIM + test mail (reads WP Mail SMTP option); Redirects (imports Redirection table, 404 log); SEO (reads Yoast/Rank Math meta and options: titles, description, canonical, robots, OG, JSON-LD, breadcrumbs) | 05 #7 #8 §3.4 | MODULES · rf-mod-smtp, rf-mod-redirects, rf-mod-seo (new, one engineer each if available) | P0-F1, P0-C1 (module list on the Plugins screen) | SMTP N; others S | S / S / M |
| **P2-D1** | **Built-in TLS (rustls) + ACME + HTTP/2** (ALPN), HTTP→HTTPS redirect, HSTS only when home/siteurl and the request are https | 02 #10 §4.3 | EDGE · rf-edge `tls.rs` | P0-E2 | N (opt-in) | M |
| **P2-D2** | **Images**: lossy WebP/AVIF via `image_editor_output_format`, background sub-size generation, parallel SIMD resize, heal missing sub-sizes, EXIF/GPS strip | 02 §5, 05 §3.4 | CONTENT · rf-media | P1-K2 (background jobs) | S | M–L |

### Phase P3 — ecosystem and beyond WordPress (≈ months 3–6)

| ID | item | source | lane · crates | deps | parity | effort |
|---|---|---|---|---|---|---|
| P3-W1 | **WebAssembly plugin system v0.1** (wasmtime 40 is in the registry): WIT world mirroring `add_filter`/`add_action`/options/meta/query/REST, manifest capabilities, per-request instances, epoch deadlines, trap → recovery mode, App hot swap on activation; Rust SDK; then JS SDK, signing, docs, hook catalogue; `rustfolio build --with <crate>` | 05 #10 §3.2 | PLATFORM · rf-plugins-wasm (new) + PRODUCT · binary feature | P0-F1, P1-M1 (memo bypass must see guest hooks) | N (inactive without plugins) — **PO D1, D7** | L |
| P3-X1 | **CSP nonce plumbing** (`rf_core::csp::nonce`, `script_open` helper, 145 literal `<script` sites, CI grep) → login enforced → admin report-only → enforced (Strict); page cache re-stamps nonces or uses hashes | 04 §4.9 B–E | RENDER · rf-assets and template crates (each lane in its crates); SEC; DATA · rf-cache | P2-K1 | S | M–L |
| P3-X2 | Passkeys (WebAuthn) | 04 §4.4 | SEC | P2-X1 | S | L |
| P3-X3 | Backups/restore (consistent dump, uploads archive, S3 targets, retention, search-replace on restore) | 04 §4.21, 05 §3.4 | PRODUCT · rf-cli / rf-mod-backup | P2-C1 | N | M–L |
| P3-X4 | Signed binary updates + update check — **PO D6**; WAF-lite; seccomp | 04 §4.13 §4.16 §4.20 | SEC + PRODUCT | P2-X5 | S | L |
| P3-K1 | Redis backend + multi-instance invalidation + PHP bridge drop-in; CDN surrogate keys and purge; page-cache tag invalidation | 02 §2.5 §3.10 | DATA · rf-objcache, rf-cache | P2-K1 | S\* | M each |
| P3-K2 | Opt-in write batching in transactions (`RUSTFOLIO_DB_WRITE_BATCHING`) | 01 P-DB5 | DATA · rf-db | P1-D1 | S | M |
| P3-C1 | More modules: Forms (CF7 grammar), Search (`posts_pre_query`, FULLTEXT then tantivy), Custom fields (ACF groups → `register_post_meta` → block bindings), Image optimisation, Analytics-lite, Consent | 05 §3.4 | MODULES · rf-mod-* | P2-C4 | S | M each |
| P3-C2 | Classic → block conversion assistant | 05 §4 | PRODUCT | P1-C1 | N | M–L |
| P3-D1 | Inline CSS externalisation (TT5: 58 KB inline, 44 % of the HTML), HTTP/3 | 02 §6 §4.3 | RENDER · rf-assets; EDGE | P2-K1 | S | M / L |

### Phase P4 — research

PHP islands (render unknown shortcodes/dynamic blocks of PHP plugins in one batched call per uncached page, 05 L4);
multisite (subdirectory first; 05 §6); WASM plugin directory.

### Explicitly not on the roadmap (rejected with evidence)

Per-hook PHP RPC (≥ 13 ms per request at ~1,000 plugin callbacks, 05 E4), PHP embedded through FFI (one crash
domain), PHP compiled to WASM (5.6–70× slower, 05 E5), dynamically loaded Rust `dylib` plugins (ABI UB),
`MALLOC_ARENA_MAX` (10× slower, 01 §3.7), rewriting `SQL_CALC_FOUND_ROWS` to `COUNT(*)` (visible to filters),
per-request async DB, HTTP 103 Early Hints (hyper cannot send them; preload headers instead).

---

## 4. Dependencies

```mermaid
graph LR
  H1[P0-H1 hotfix] --> E1
  F2[P0-F2 crate splits] --> E1[P0-E1 limits/admission] & E2[P0-E2 client IP] & E3[P0-E3 static] & P2[P0-P2 no ping] & S2[P0-S2 SQL]
  F1[P0-F1 settings/parity] --> E2 & C1[P0-C1 honesty] & K1 & K2 & X1 & DOC[P1-C1 doctor] & Q2[P0-Q2 gates]
  E1 --> P3[P0-P3 jemalloc+workers]
  P2 --> D1[P1-D1 pinned conn/pool] --> O1[P1-O1 observability] & PP1[P2-P1 front priming]
  P5[P0-P5 borrow fixes] --> M1[P1-M1 memo] --> M2[P1-M2 REST routes]
  M3[P1-M3 typed cache/hooks] --> M4[P1-M4 block Value traffic]
  K0[P1-K0 wp_cache API] --> K1[P1-K1 object cache] --> PC[P2-K1 page cache]
  K2[P1-K2 internal cron] --> PC
  E2 --> PC & X1[P1-X1 rf-security] & TLS[P2-D1 TLS]
  E3 --> EE1[P1-E1 precompressed] & FAST[P1-E3 fast 404]
  X1 --> X2[P1-X2 login guard] & X3[P1-X3 defaults pack] & TFA[P2-X1 2FA] & AUD[P2-X2 audit]
  K1 --> GW[P2-C2 PHP gateway]
  DOC --> CLI[P2-C1 CLI]
  PC --> CSP[P3-X1 CSP nonces]
  M1 --> WASM[P3-W1 WASM plugins]
```

Critical path: **P0-F2 → P0-E1 → (P1-K0 → P1-K1) + P1-K2 → P2-K1 page cache** (≈ 7–8 weeks with one engineer per
lane). Second path: **P0-F1 → P1-X1 → P1-X2/X3 → P2-X1**. Everything in P0 except P0-H1 can start in parallel once
P0-F2 has merged (day 2).

Cross-cutting interfaces that must be designed first, because several lanes consume them (owner in brackets):

| interface | used by | owner | when |
|---|---|---|---|
| `rf_core::settings` (§2.2) | all S/S\* items | CORE | P0 week 1 |
| `rf_core::edge::{PreDispatch, PostResponse}` (pre-`spawn_blocking` hooks with `&Parts`, client IP, settings) | rf-cache, rf-security, rf-gateway, fast 404 | CORE (trait), EDGE (call sites) | P0 week 1 |
| `rf_core::cache::Backend` (L2 trait) | rf-objcache, later Redis | CORE | P1 week 1 |
| `rf_core::memo` + hook fingerprint / `HookEntry::volatile` | RENDER, CONTENT, WASM | CORE | P1 week 1 |
| `Db::stats()` | perf gates, metrics, Server-Timing | DATA | P1 week 1 (simple counter already in P0) |
| `Request::client_ip` | limiter, audit, analytics, forms | EDGE | P0 |

---

## 5. Work packages and parallelisation

### 5.1 Lanes (one engineer each; a lane owns its crates exclusively)

| lane | owns (crates / paths) | P0 | P1 | P2 | P3 |
|---|---|---|---|---|---|
| **EDGE** | `rf-edge` (new, from `crates/rustfolio/src/http_server.rs`) | F2 (rf-edge split), E1, E2, E3 | E1 precompress, E2 compression, E3 fast 404, O1 logs | K1 integration, X4, C3 content dir, D1 TLS/h2, C2 upstream | HTTP/3 |
| **CORE** | `rf-core` (minus `db`) | F1 settings + config, F2 traits, H1 `http.rs` part (with the hotfix engineer), S1 `http_api.rs`, P4 `options.rs`, E1 `Ctx` deadline | K0 cache API, K1 trait + options routing, K2 cron API, M1 memo, M3 cache/hooks, X3 SameSite, X5 egress hook | support, CSP nonce helper | — |
| **DATA** | `rf-db` (new), `rf-objcache` (new), `rf-cache` (new, P2), `rf-schema` | F2 (rf-db split), P2 no ping, S2 SQL safety | D1 pinned conn/pool, K1 backend, O1 stats | K1 page cache, P1 multi-statement | Redis/CDN, write batching |
| **CONTENT** | `rf-models`, `rf-query`, `rf-rest`, `rf-rest-site`, `rf-rewrite`, `rf-l10n`, `rf-admin`, `rf-media`, `rf-frontend`, `rf-feeds` | P1 regexes, P4 priming, P5 schema cache, S1 rf-media/rest-site, S2 fallback query, S3 adminhash/tempfile | M2 REST routes, M3 caps memo, K0 duplicate removal, X4 own copies | P1 front priming, K1 `CacheHints`, D2 images | X1 template sites |
| **RENDER** | `rf-blocks`, `rf-supports`, `rf-themejson`, `rf-theme`, `rf-assets`, `rf-formatting`, `rf-html`, `rf-blocklib-*`, `rf-widgets` | H1 block cap (with the hotfix engineer), P5 borrow fixes, S3 html panic | M1 memos, M4 Value traffic, X4 canonical escaping + fixtures | — | X1 CSP nonces, D1 inline CSS |
| **SEC** | `rf-security-core`, `rf-security` (new), `rf-auth`, `rf-login`, `rf-xmlrpc`, `rf-install` | S3 (auth/login/install parts), P4 auth memo | X1, X2, X3, X5 | X1 2FA, X2 audit, X3 sessions/app passwords | passkeys, WAF, signed updates |
| **PRODUCT** | `crates/rustfolio` (boot, glue, dispatch), `rf-cli` (new), `rf-gateway` (new), `rf-admin-site`, `rf-admin-content`, `packaging/` | C1 honesty, P3 jemalloc, S3 status page | C1 doctor, K2 cron thread, O1 metrics listener | C1 CLI, C2 gateway (**PO D1**), C3 deployment, X5 Landlock | backups, conversion assistant |
| **QA** | `rf-difftest`, `rf-perfgate` (new), `bench/`, root `Cargo.toml` `[profile]`/`[workspace.lints]`, CI | S4 supply chain, Q1 tooling, Q2 gates, P3 release profile | warm-cache difftest profile, escaping lint, budget ratchets | invalidation property test harness, page-cache bench endpoints | fuzz nightly |
| MODULES (P2+, scales with headcount) | one `rf-mod-*` crate per engineer | — | — | SMTP, redirects, SEO | forms, search, fields, images, analytics |
| PLATFORM (P3) | `rf-plugins-wasm` (new) | — | — | — | WASM v0.1 |

Content is the heaviest lane. With a ninth engineer, split it into CONTENT-A (`rf-models`, `rf-query`, `rf-rest`,
`rf-rest-site`, `rf-rewrite`, `rf-l10n`) and CONTENT-B (`rf-admin`, `rf-media`, `rf-frontend`, `rf-feeds`).

With only three engineers, merge lanes as {EDGE + PRODUCT + QA}, {CORE + DATA}, {CONTENT + RENDER + SEC} and run the
P0 list in table order; P1 then takes ≈ 10 weeks instead of 4.

### 5.2 Why the two crate splits (P0-F2)

`rf-core` (8.4 k lines) and `crates/rustfolio` (2.3 k lines) are where almost every document wants to work: the DB
layer, the HTTP edge, limits, static delivery, compression, TLS, CLI, gateway, settings, caches. Without a split,
the edge, data, core and product lanes would all queue on two crates.

* **`rf-db`**: `rf-core/src/db.rs` is self-contained (it uses `Config`, `RfError`, `php::float_to_string`, `Value`).
  Move it below rf-core with its own `DbOptions` and `DbError` (`From<DbError> for RfError`); rf-core re-exports it as
  `rf_core::db`, so the 51 caller files do not change. S.
* **`rf-edge`**: `http_server.rs` (272 lines) plus the axum/hyper setup in `main.rs` become a library crate that the
  binary calls (`rf_edge::serve(app, settings)`). The binary keeps boot, glue, dispatch, CLI wiring and the
  allocator. S.
* **New crates instead of new modules** for new subsystems: `rf-objcache`, `rf-cache`, `rf-security-core`,
  `rf-security`, `rf-cli`, `rf-gateway`, `rf-perfgate`, `rf-mod-*`, `rf-plugins-wasm`. Each registers through
  `register(b: &mut AppBuilder)` and hooks; the binary only adds one line to `boot.rs` per crate (PRODUCT lane
  merges these one-liners).

### 5.3 Shared-file rules

* **Root `Cargo.toml`**: `[workspace.dependencies]` follows the existing rule (add a dependency only if missing,
  minimal edit). `[profile.*]` and `[workspace.lints]` belong to QA.
* **`crates/rustfolio/src/boot.rs`**: only PRODUCT edits it; other lanes ask for "register crate X after Y".
* **Escaping consolidation (P1-X4)** and **CSP `script_open` (P3-X1)** touch every crate. RENDER publishes the
  canonical API and fixtures first; then each lane migrates its own crates in the same sprint; QA enables the lint
  last. No lane edits another lane's crate.
* **P0-H1** is the only cross-lane PR. It is small, goes in before the lanes start (it is urgent: it crashes the
  server), and is done by one engineer in a window agreed with the wave-3 integrator.
* **Interface changes** in rf-core (settings, edge traits, cache backend, memo) are reviewed by the consuming lanes
  before merge, then frozen for the phase.

### 5.4 Calendar sketch (8 lanes)

| week | EDGE | CORE | DATA | CONTENT | RENDER | SEC | PRODUCT | QA |
|---|---|---|---|---|---|---|---|---|
| 0 | — | H1 hotfix (one engineer, cross-lane) | — | — | — | — | — | S4 CI gates |
| 1 | F2 split, E2 | F1 settings, F2 traits | F2 split, P2 no ping | P1 regexes, P4 priming | P5 borrow fixes | S3 fixes, P4 auth memo | C1 honesty | Q1 tooling |
| 2 | E1, E3 | F1 config, S1 SSRF, P4 options | S2 SQL | S1/S2/S3 parts | S3 html, H1 follow-ups | (start X1 design) | P3 jemalloc, S3 | Q2 gates, P3 profile |
| 3–4 | P1-E1, E2 | K0, M1, M3 | D1 | M3 caps, K0 removal | M1 memos | X1, X2 | C1 doctor, K2 | warm difftest |
| 5–6 | E3, O1 | K1 trait, K2, X3/X5 hooks | K1 backend, O1 stats | M2 REST routes | M4, X4 canonical | X3, X5 | O1 metrics | X4 lint, ratchets |
| 7–12 | D1 TLS, C3, C2 upstream | support | P2-K1 page cache | P2-P1, D2 | — | X1 2FA, X2, X3 | C1 CLI, C3, C2 | property test, bench |

---

## 6. Quick wins (each < 1 day, big impact)

| # | quick win | where | evidence of impact | parity |
|---|---|---|---|---|
| 1 | PHP input limits in `parse_str` (nesting 64, 1,000 vars, O(1) append) | rf-core `http.rs:239-340` (`parse_str`, `insert_php_key`, `normalize_lists`) | closes the one-request whole-server crash (03 S-01, 04 F1) and the 3.3 s CPU body (F2) | A |
| 2 | 64 MiB stacks for request threads | rustfolio `main.rs` (blocking-pool thread builder) | raises the stack budget 32× (2 → 64 MiB) (expected to cover the 2,000-deep S-02 post; the crash corpus verifies it); the block cap finishes the fix | N |
| 3 | IXR duplicate attributes: `with_checks(false)` + `HashSet` | rf-xmlrpc `ixr.rs:606` | 80k-attribute anonymous request 14.7 s CPU → milliseconds (03 S-05) | N |
| 4 | `get_post_mime_types` without 2,443 regex compiles | rf-models `posts/counts.rs:217-228` | options-general 4× faster (measured) | N |
| 5 | Cache `get_file_data` header regexes | rf-l10n `l10n.rs:742-746` | `setup_theme` 7.9 → 0.7 ms, every request (measured) | N |
| 6 | Drop the per-statement `COM_PING` (`with_check_health(false)` + first-statement retry) | rf-core `db.rs:129,172` | −50 % DB round trips, rest-posts −15–20 % (measured) | N |
| 7 | jemalloc + `max_blocking_threads(2×CPU)` + pool max = workers | binary `main.rs`, `db.rs:129` | peak RSS 1.1 GiB → 435 MiB, p99 −23–37 % (measured) | N |
| 8 | REST author/parent priming + `get_post_format` via the term cache | rf-rest `controllers/posts.rs:832`, rf-models `posts/formats.rs:60-90` | rest-posts 61 → ~27 statements | N |
| 9 | Compression predicate: never gzip media or already-compressed types | binary `main.rs:37` `CompressionLayer` | 256 MiB `.mp4`: 7 s CPU → 0; JS 35× less CPU per request | N |
| 10 | hyper `header_read_timeout` + axum `DefaultBodyLimit` 8M (64M on upload routes) | `http_server.rs` / `main.rs` | slowloris and the 2.98 GB RSS POST closed (first cut of P0-E1) | A |
| 11 | Ignore `X-Forwarded-Proto`/`X-Forwarded-For` unless from a configured proxy | `http_server.rs` | removes an output divergence from PHP and a cache-poisoning vector | A |
| 12 | Never deactivate plugins whose files live elsewhere (`validate_active_plugins`) | rf-admin-site `plugin_api.rs:374-388` | prevents switching off every plugin of a PHP site sharing the DB | S (parity = WP) |
| 13 | Refuse to start when `DB_NAME`/salts in wp-config.php are unresolved (instead of `wordpress`/`root`) | rf-core `config.rs:36-80` | Docker/Bedrock configs no longer connect to the wrong DB silently | A |
| 14 | `wp-config.php` 0640; mail log out of the web root | rf-install, rf-login | password-reset links no longer downloadable (04 F10) | N |
| 15 | `cargo audit` + `cargo deny` in CI, `unsafe_code = "forbid"` | root `Cargo.toml`, CI | the next RUSTSEC hit is caught on the PR | N |
| 16 | `adminhash` via `hash_equals`; gate `/rustfolio-status.php` | rf-admin, binary | two small information/timing leaks closed (03 S-14, S-21) | N |
| 17 | `SET SESSION sql_mode` without `NO_BACKSLASH_ESCAPES` at connect | rf-core `db.rs` | SQL escaping safe on servers configured that way (03 S-09) | N |
| 18 | Release profile: thin LTO, `codegen-units = 1` | root `Cargo.toml` | 5–15 % CPU expected (not yet measured; measure in P0-Q1) | N |

Items 1–3 together are the "process safety" PR; items 4–8 together are the measured prototype of 01 §2.6
(byte-identical output).

---

## 7. Decisions for the product owner

Each decision has a recommendation; the roadmap proceeds with the recommendation unless the product owner decides
otherwise. Items marked ⚠ change WordPress-visible behaviour by default (outside parity mode).

| # | decision | options | recommendation | blocks |
|---|---|---|---|---|
| **D1** | **Plugin strategy.** Run real PHP at all? ARCHITECTURE.md says "No PHP is ever executed". | (a) layered: honesty → PHP gateway on the same DB → native modules → WASM plugins (05); (b) no PHP ever: honesty + native modules + WASM only; (c) native modules only | (a). The gateway is the only way the 05 E2-type site (19 plugins, classic theme) migrates this year; it is opt-in, deny-by-default and forced off in parity. If (b), P2-C2 is dropped and classic-theme sites wait for the conversion assistant. | P2-C2, P3-W1 |
| **D2** | **Security defaults (Standard profile) that change behaviour** | per item: on by default / opt-in | On by default as listed in 04 §5, with Compat one click away. The ⚠ items: XML-RPC `restricted` (blocks multicall, pingbacks and password logins over XML-RPC; Jetpack cannot run anyway); REST users without `slug` for anonymous visitors and no users sitemap (headless themes that link author slugs change); generic login/lost-password messages; `SameSite=Lax` (cross-site POSTs into wp-admin from SSO/payment callbacks); `DISALLOW_FILE_EDIT` default true; app-password default expiry 365 d (long-running integrations break after a year — **recommend no expiry by default, warn instead**); emoji script off; Gravatar proxied locally (avatar URLs change); egress "privacy" mode (blocks wordpress.org calls: update checks, events/news, plugin directory); 413 for bodies over 8M/64M | P1-X3, P1-X5, P2-X3 |
| **D3** | **Caches default-on?** | object cache and page cache on/off by default | Object cache `memory` on by default after the P1 exit criteria hold (off automatically when external writers are declared). Page cache off in 0.x, on by default after the P2 exit criteria and 2 weeks of clean shadow verification | P1-K1, P2-K1 |
| **D4** | **Compatibility breaks that cannot be a pure switch** | accept / reject | Accept: refusing to start on multisite DBs (instead of serving the main site and breaking sub-sites); a 503 page for classic themes (instead of a blank 200); the PHP-plugin activation guard (WordPress would store it as active; RustFolio refuses with an explanation); the block nesting cap 512 | P0-C1, P0-H1 |
| **D5** | **Supported platforms**: minimum MySQL/MariaDB (beyond-PHP batched revision counts use window functions: MySQL 8 / MariaDB 10.2+, with a fallback); glibc only or also a musl static build; built-in TLS vs "always behind a reverse proxy" | — | MySQL 5.7+/MariaDB 10.4+ supported with fallbacks, optimised paths on MySQL 8/MariaDB 10.6+; ship glibc first, musl when the bench allows; built-in TLS opt-in, reverse proxy documented as the default | P2-P1, P2-C3, P2-D1 |
| **D6** | **Phone-home**: update checks and signed updates need a RustFolio release endpoint (GitHub releases); WordPress-style update checks to wordpress.org are meaningless for core | no network by default / update check on | Update check on (GitHub releases API, no telemetry, disable with one setting); auto-update security releases only; never send site data | P3-X4, P1-X5 |
| **D7** | **Licences**: module crates re-implement CF7/Yoast/Redirection data formats (not code); WASM plugin SDK licence | GPL-2.0-or-later throughout / permissive SDK | Core and modules GPL-2.0-or-later like WordPress; WASM SDK MIT/Apache-2.0 so plugin authors are not forced into the derivative-work debate | P2-C4, P3-W1 |
| **D8** | **Staffing and order** | 8 lanes in parallel / 3 engineers | With fewer than 8 engineers keep the phase order and merge lanes (§5.1); never start P2 features before the P0 exit criteria hold | all |
| **D9** | **External writers**: is PHP/wp-cli writing to the same DB at the same time a supported setup? | yes (gateway, migrations) / no | Yes, but only when declared (`RUSTFOLIO_EXTERNAL_WRITERS` or gateway on): caches then use TTL caps and the bridge epoch | P1-K1, P2-C2 |
| **D10** | **Image output**: WebP/AVIF by default for new uploads; RustFolio's resize already differs pixel-wise from GD | opt-in / default | Opt-in in 0.x (changes image URLs and file types that themes/CDNs may expect); healing missing sub-sizes on by default | P2-D2 |

---

## 8. Risks

| risk | mitigation |
|---|---|
| A memo or cache serves data a request-local hook would have changed | hook-bypass rule (01 §3.4), `HookEntry::volatile`, warm-cache difftest, shadow verification at 1 % |
| Page cache serves a stale or wrong variant | strict cacheability rules, query string in the key, invalidation property test with spurious-purge counting, `X-RF-Cache` header, off by default in 0.x |
| Parity regressions hidden behind "it's a switch" | registry test (every S has a parity value), "no RustFolio artefacts in parity" difftest check, bench in both modes |
| Lanes block each other on rf-core interfaces | interfaces designed in week 1 and reviewed by consumers (§4 table), then frozen per phase |
| Measurements unreliable on the shared, loaded machine | instruction/query/allocation counts as the tracking metrics; wall-clock only same-window and labelled |
| Security defaults break real sites on migration | Compat profile, `rustfolio doctor` reports which defaults affect the site (e.g. XML-RPC clients seen in logs), everything lockable in wp-config |
| Gateway mode: two runtimes write data the other does not understand; WordPress version skew | modules read canonical data (meta/options), bridge epoch, doctor pins WordPress 7.1.5 on the PHP side and disables its core updates (05 §14) |
| One-process blast radius remains (OOM, stuck thread) | P0 limits + deadline, supervisor/systemd restart policy, metrics and health endpoints (P1-O1), Landlock (P2-X5) |

---

## 9. Scorecard (what to report after every phase)

| metric | today | P0 target | P1 target | P2 target | how measured |
|---|---:|---:|---:|---:|---|
| rest-posts statements / round trips | 61 / 121 | ≤ 27 / ≤ 30 | ≤ 15 / ≤ 12 (≤ 3 warm) | same | performance_schema (bench), `Db::stats` (rf-perfgate) |
| rest-posts instructions / allocations | 498 M / 837 k | ≤ 300 M / — | ≤ 100 M / ≤ 80 k | — | callgrind, counting allocator |
| options-general instructions | ~1.35 G | ≤ 300 M | ≤ 120 M | — | callgrind |
| rest-posts p50 vs PHP (same window, c=1) | 0.86× | ≥ 1.2× | ≥ 4× | ≥ 4× (≥ 8× warm) | bench |
| bootstrap (`bench_bootstrap`) | 4.7 ms | ≤ 1.5 ms | ≤ 1 ms | — | example bench |
| peak / idle RSS at c=64 | 1.1 GiB / 1.1 GiB | ≤ 500 / ≤ 250 MiB | same | same | bench |
| anonymous front page hit CPU | — | — | — | ≤ 0.25 ms | bench, page cache warm |
| crash corpus / cargo audit | 2 crashes / 2 vulns | 0 / 0 | 0 / 0 | 0 / 0 | robustness tests, CI |
| escaping oracle diffs (451 × 3) | up to 21 | — | 0 | 0 | rf-formatting fixtures |
| parity difftest | identical | identical | identical | identical (+ warm profile) | rf-difftest |

---

## Appendix — item index by source document

* 01: P-C1 → P0-P1 · P-DB1 → P0-P2, P1-D1 · P-RT1 → P0-E1 · P-RT2/3 → P0-P3 · P-Q1/2/4/5/6 → P0-P4 · #5 → P0-P5 ·
  P-DB2/3/4 → P1-D1 · P-C3 → P1-M1 · P-C4 → P1-M2 · P-C2/5/6 → P1-M3 · P-C7/8 → P1-M4 · P-Q7 → P1-K1 ·
  P-OBS1 → P1-O1 · P-Q3/8/9 → P2-P1 · P-DB5 → P3-K2 · B1/B3 → P0-Q1 · B2 → P0-Q2.
* 02: #1 → P0-E3 · #2 → P1-K0 · #3 → P1-K1 · #4 → P0-E1/E2 · #5 → P1-K2 · #6 → P2-K1 · #7 → P1-E1 · #8 → P1-E2 ·
  #9 → P1-E3 · #10 → P2-D1 · images → P2-D2 · Redis/CDN/tags → P3-K1 · inline CSS, HTTP/3 → P3-D1.
* 03: S-01/02/05/18 → P0-H1 · S-03/04 → P0-E1 · S-06/07/08 → P0-S1 · S-09/17 → P0-S2 · S-10 → P0-E3 · S-11 → P0-E2 ·
  S-12 → P1-X4 · S-13/14/15/16/19/21 → P0-S3 · S-20 → P0-S4 · §5 parity issues → P1-X2/X3, P2-X3.
* 04: F1/F2 → P0-H1 · F3/F4 → P0-E1 · F5 → P0-E2 · F6 → P0-E3, P2-X4 · F7 → P0-S1 · F8 → P1-X3 · F9 → P1-X2 ·
  F10 → P0-S3, P1-X5 · F11 → P1-X3 · F12 → P1-X5 · F13 → P1-X3 (phase A), P3-X1 · §4.4 → P2-X1, P3-X2 ·
  §4.5/4.6 → P2-X3 · §4.12 → P2-X2 · §4.13/4.16 → P3-X4 · §4.14/4.20 → P2-X5 · §4.21 → P3-X3 · §4.22 → P1-O1.
* 05: #1 → P0-C1 · #2 → P0-F1 · #3 → P1-C1 · #4 → P2-C1 · #5 → P2-C2 · #6 → P2-C3 · #7/#8 → P2-C4 · #9 → P1-O1 ·
  #10 → P3-W1 · modules 11+ → P3-C1 · conversion assistant → P3-C2 · PHP islands, multisite → P4.

---

## 10. Product-owner decisions (2026-12-09)

| # | decision | consequence for the roadmap |
|---|---|---|
| **D1** | **Rust-only + WASM.** No PHP is ever executed (no PHP gateway). | P2-C2 (PHP gateway) is **dropped**. Plugin needs are covered by native modules (P2-C4: SEO, cache, security, forms, redirects, SMTP, backups) and later the WebAssembly plugin system (P3-W1). Classic-theme/PHP-plugin sites are handled by honesty (doctor, badges) and the conversion assistant. `RUSTFOLIO_EXTERNAL_WRITERS` remains only for wp-cli/PHP sharing a DB during migration. |
| **D2** | **Security defaults on** (Standard profile) with a one-click Compat profile; every item individually switchable; all forced to WordPress behaviour in parity mode. | P1-X3, P1-X5, P2-X3 ship default-on as listed in 04 §5 (app-password expiry: no expiry by default, warn instead). |
| **D3** | **Both caches on by default** (object cache `memory` and the anonymous full-page cache). | The P1-K1 and P2-K1 correctness gates (warm-cache difftest, invalidation property test over random write sequences, bypass rules for logged-in/commenter/password/nonce pages) become **release blockers** instead of "default-on after shadow verification". Caches turn off automatically when external writers are declared or in parity mode. |
