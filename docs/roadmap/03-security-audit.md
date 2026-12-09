# 03 — Security audit of the RustFolio code base

Status: read-only audit, 2026-12-09. It covers every crate under `crates/` as of this date. Wave 3 is still being
written and is only partly wired into the binary. Companion document: `04-security-hardening.md`, which designs the
features (rate limiting, 2FA, headers, trusted proxies, and so on). This document reports **vulnerabilities in the
existing code**, with evidence, severity and fixes. Where 04 already designs the fix, this document refers to it
instead of repeating it.

## 0. Summary

| # | Finding | Severity | Pre-auth? | RustFolio-only or also in WordPress | Fix effort | Parity impact |
|---|---|---|---|---|---|---|
| S-01 | A 9 KB GET with deeply nested `a[x][x]…` parameters overflows the stack and **aborts the whole server process** | **Critical** | yes | RustFolio-only (PHP drops anything deeper than level 64) | S | improves parity |
| S-02 | A **contributor** can persistently crash the server with a 70 KB post of nested blocks (a "poison pill") | **Critical** | no (contributor) | RustFolio-only | S–M | neutral |
| S-03 | Unbounded request bodies: one 200 MB POST raises peak RSS to **1.4 GB** (×7) | High | yes | RustFolio-only (PHP `post_max_size` = 8M) | S–M | neutral |
| S-04 | No header/body read timeout and no admission control (slowloris, 512 blocking threads) | High | yes | RustFolio-only (Apache has `mod_reqtimeout`, FPM has `request_terminate_timeout`) | S–M | neutral |
| S-05 | quick-xml 0.38.4, RUSTSEC-2026-0194: duplicate-attribute check is quadratic; reached from unauthenticated `xmlrpc.php` (80k attributes → **14.7 s** of CPU, no time limit) | High | yes | the dependency is RustFolio-only; PHP/expat also slows down (6.6 s), but PHP has `max_execution_time` | S | neutral |
| S-06 | rf-media oEmbed has its own HTTP client: weaker SSRF filter (no 169.254/100.64/IPv6, `user:pass@` allowed), follows 10 redirects without checks | High | no (contributor, via autoembed / oEmbed proxy) | RustFolio-only | S | neutral |
| S-07 | rf-core `wp_safe_remote_*` does not re-check redirect targets, and resolves DNS twice (rebinding) | Medium | partly | RustFolio-only (WP registers `validate_redirects`); rebinding also exists in WP | S | neutral |
| S-08 | Outbound response bodies are unbounded (`limit(u64::MAX)` + gzip); url-details does not apply PHP's 150 KB limit | Medium | no (contributor) | RustFolio-only | S | neutral |
| S-09 | SQL string escaping assumes `NO_BACKSLASH_ESCAPES` is off and a UTF-8/latin1 charset; mysqli handles both cases | Medium (depends on config) | yes when triggered | RustFolio-only | S | neutral |
| S-10 | The static file server ignores `.htaccess` deny files, so backup and log files written by plugins become downloadable | Medium (High for migrated sites) | yes | RustFolio-only (on Apache) | M | behaviour (config) |
| S-11 | `X-Forwarded-Proto` is trusted from any client | Medium | yes | RustFolio-only (WP ignores it) | S | improves parity |
| S-12 | 6–14 copies of each security primitive (`esc_url`, `esc_attr`, `wp_kses_bad_protocol`, `esc_sql`, `wp_strip_all_tags` …) have drifted from PHP: up to 21 of 451 fuzz inputs differ | Medium (latent) | — | RustFolio-only | M | neutral (fixes parity) |
| S-13 | Panics reachable from input (an `rf-html` `esc_url` index panic, about 600 `unwrap()`s). They are caught (500), except stack overflows | Low | — | RustFolio-only | S | neutral |
| S-14 | `options.php?adminhash=` compares with `==` (PHP uses `hash_equals`) | Low | no | RustFolio-only | S | neutral |
| S-15 | Predictable temp file names in the shared `/tmp`, written with `fs::write`, which follows symlinks | Low (local attacker) | — | RustFolio-only | S | neutral |
| S-16 | Hand-rolled `hash_equals`; no `subtle` | Low | — | — | S | neutral |
| S-17 | Fallback REST query strips quotes instead of escaping them (`posts_query.rs:332/379/434`). Latent while the bridge is wired | Low | — | RustFolio-only | S | neutral |
| S-18 | `unserialize()` has no depth limit (PHP: `unserialize_max_depth` = 4096) | Low | — | RustFolio-only | S | neutral |
| S-19 | Request URIs (which can contain reset keys) are logged on errors | Low | — | — | S | neutral |
| S-20 | Dependencies: 2 RustSec vulnerabilities (quick-xml), 5 unmaintained crates | see S-05 / §3.20 | — | — | S | neutral |
| P-* | Issues that WordPress has too: user enumeration, login/XML-RPC brute force, the pingback reflector, the installer takeover window, no SameSite, no security headers, BREACH | Low–Medium | — | parity | see 04 | behind switch |

**Also verified as correct** (details in §4): nonce and capability checks in every one of the 46 ported admin-ajax
handlers, the admin bootstrap (`auth_redirect`, `user_can_access_admin_page`), REST cookie auth requiring a nonce,
no unauthenticated REST write succeeding (sweep of every registered route and method), kses output for contributors
matching PHP byte for byte, no XXE in XML-RPC, `wp_validate_redirect`, password hashing (bcrypt `$wp$`, phpass, md5)
and reset keys, `load-scripts.php` path handling, file-editor path validation, and no reflected XSS across 13 routed
admin screens × 63 parameters.

**The common thread.** Most RustFolio-only issues come from one architectural difference. PHP isolates every request
in a worker that has a memory limit, an execution time limit and input limits, and a crash costs one worker. In
RustFolio, **all requests share one process**: a stack overflow, an out-of-memory condition or a stuck thread
affects every visitor. Section 2 of the action plan ("process safety") is therefore the top priority. It is cheap,
and none of it is visible in normal output.

## 1. Method and scope

* **Static review**: grep-driven review of every SQL string built with `format!` (≈400 sites, scratch list
  `sqlfmt.txt`), every nonce/capability site (a script compares the PHP `ajax-actions.php` functions with the Rust
  `wp_ajax_*` functions, and each PHP admin screen's `check_admin_referer` actions with the Rust sources), auth
  cookies, passwords, reset keys, redirects, the HTTP API, uploads, XML parsing, deserialization, the static file
  server, and the use of fancy-regex.
* **Dynamic tests**: a release build in `target-plan-sec/` on 127.0.0.1:18763 against my own copy of `wp_ref`
  (`rf_sec_rs`, since dropped), logged in as admin and as a contributor I created. The PHP oracle (`wp-php` with
  `RF_WP_DB=rf_sec_rs`) gave the comparisons. One read-only `demo.sayHello` timing request went to :8081.
* **Differential fuzz** of the escaping copies: a scratch crate (`scratchpad/escfuzz`) linked every copy and ran
  451 inputs (51 hand-picked, 400 random) through each one, compared with PHP `esc_url` / `esc_attr` / `esc_html`
  run through `wp-php`.
* **cargo audit** 0.23.0 (advisory DB 2026-12-09, 1,629 advisories, 335 crates).
* **Coverage limit**: the binary built from the current `crates/rustfolio` does not yet route wave-3 screens
  (`edit.php`, `upload.php`, `plugins.php`, `themes.php`, `site-health.php`, `nav-menus.php`, the front-end
  templates). They answer 404, so they were reviewed statically only. The front controller is also not wired, so
  front-end rendering was exercised through REST (`content.rendered`).

## 2. Critical and high findings

### S-01 — Stack overflow from query-string or form nesting aborts the process (Critical, pre-auth)

*Evidence.* `rf_core::http::parse_str` (`crates/rf-core/src/http.rs:239`) and `insert_php_key` (`:254`) build an
arbitrarily deep `serde_json::Value`. `normalize_lists` (`:323`) then recurses once per level, and so does the
`Drop` of the tree. This runs on a tokio worker thread (`crates/rustfolio/src/http_server.rs:107` for GET, `:112`
for POST) with a 2 MiB stack. A Rust stack overflow is **not** a panic: `catch_unwind` (`dispatch.rs`) cannot catch
it, and the process aborts.

```
GET /wp-login.php?a[x][x]…(1,000 levels, 3 KB)  → 200
GET /wp-login.php?a[x][x]…(3,000 levels, 9 KB)  → connection reset; server log:
    thread 'tokio-rt-worker' has overflowed its stack
    fatal runtime error: stack overflow, aborting          (process gone)
POST wp-login.php, urlencoded, 10,000 levels (30 KB)        → same
```

PHP stops at `max_input_nesting_level` = 64: deeper variables are dropped. 04/F1 measured the same thing
independently. The related quadratic `a[]=` append is 04/F2.

*Fix* (rf-core `http.rs`, parity-improving): emulate PHP's input limits exactly: nesting 64 (drop the variable),
`max_input_vars` 1000 per source (GET, POST, COOKIE), `nNextFreeElement`-style O(1) append, and an iterative
`normalize_lists`. Apply the same code to cookie names (`parse_cookies`) and multipart field names
(`insert_php_key` in `http_server.rs:parse_multipart`). Add a `cargo fuzz` target for `parse_str`, `parse_cookies`
and multipart. The defence-in-depth measures are in S-02. **Effort S.**

### S-02 — A contributor can crash the server persistently with nested blocks (Critical, authenticated)

*Evidence.* Block rendering is recursive: `rf_blocks::render::render_block` (`crates/rf-blocks/src/render.rs:82`) →
inner blocks → `render_block`, and so are the serializer used by kses (`wp_pre_kses_block_attributes`) and the
`Drop` of `ParsedBlock` trees. No depth limit exists and no thread stack size is configured anywhere
(`grep stack_size|stacker` → none). Tests on my instance:

```
contributor: POST /?rest_route=/wp/v2/posts  content = '<!-- wp:group -->'×2000 + '<p>x</p>' + '<!-- /wp:group -->'×2000  (70 KB)
  → the post is INSERTED (wp_posts ID 8, 70,008 bytes), then the server aborts while rendering the REST response
    ("tokio-rt-worker has overflowed its stack").
admin: depth 500 → 201; depth 5000 (175 KB) → stored, then abort.
admin: GET /?rest_route=/wp/v2/posts/7 (the stored post) → abort again   ← persistent "poison pill"
PHP (wp-php on the same DB): apply_filters('the_content', …) for both posts → renders fine.
```

Every later render of that post (front end, preview, feeds, REST, block editor load, search results) kills the
server again. Only a contributor account is needed (open registration sites, multi-author blogs), and the 2 KB per
level cost means the limit is far below `post_content` limits. The same applies to any other recursive walker over
user-controlled trees: the HTML processor's stack is iterative, but check the Interactivity directives, nav-menu
walkers (`rf-query/src/walker.rs`, which recurse over `menu_item_parent`), comment threading (`thread_comments_depth`
is capped at 10 by WordPress, which is good), and `wp_list_pages` / category walkers over `post_parent` /
`parent` chains. A parent cycle in the DB must not recurse forever.

*Fix* (defence in depth, all parity-neutral for any input that does not crash today):

1. **Big stacks for request threads.** `tokio::runtime::Builder::new_multi_thread().thread_stack_size(64 << 20)`
   applies to workers and the blocking pool. Stack memory is virtual and committed only when touched, so the RSS cost
   is near zero. In `main.rs`, replace `#[tokio::main]`. This raises the crash depth about 32× (to ≈ 60k block
   levels), but it is not sufficient alone.
2. **Depth guards**: `stacker::maybe_grow(64 * 1024, 16 << 20, || …)` at the top of `render_block`,
   `serialize_block(s)`, `normalize_lists`, `php::unserialize::value`, the walkers and `php_json_encode`. Plus a
   hard **block nesting cap** (e.g. `RUSTFOLIO_MAX_BLOCK_DEPTH` = 512). Above it, inner blocks are rendered as their
   raw `innerHTML` (no recursion), and kses treats deeper levels as text. WordPress' editor cannot even display more
   than a few dozen levels, so no real content is affected.
3. **Iterative `Drop`** for the deep containers that come from input (a small `drop_deep(Value)` helper that moves
   children onto a heap `Vec`). Use it where parse results are discarded.
4. **Operations**: document running under a supervisor (`systemd Restart=always`, `RestartSec=1`). Add a
   `catch_unwind` + `tracing::error!` crash breadcrumb, and a test that a known-bad corpus renders without aborting.

**Effort S** (1, 2-cap, 4) **+ M** (stacker across walkers, iterative drop).

### S-03 — Unbounded request bodies (High, pre-auth memory DoS)

*Evidence.* `MAX_BODY = 256 MiB` (`http_server.rs:17`) applies to every dynamic route, read before routing or auth
(`:71`). The body is then copied: decoded by `parse_str` (`:112`), cloned for multipart (`:114`), and copied again
by `r.body = bytes.to_vec()` (`:123`). My measurement: **one** unauthenticated 200 MB POST (multipart to
`wp-login.php`, then urlencoded to `xmlrpc.php`) took VmRSS from 53 MB to a **VmHWM of 1,415 MB**. 04/F3 measured
4 × 200 MB → 2.98 GB. `parse_str` of the 200 MB body also runs on an **async worker thread**, which blocks that
reactor thread for about 2 s. Static files are read whole (`tokio::fs::read`, `:245`), with no `Range` support.

*Fix:* as designed in 04/F3 (`post_max_size` 8 MiB on every route, a per-route upload limit, streaming multipart to
temp files, `Request.body: Bytes`). Also move all body parsing into the `spawn_blocking` closure, and serve static
files with `tower_http::services::ServeFile`, which streams and supports `Range`. **Effort S–M.**

### S-04 — No timeouts and no admission control (High, pre-auth)

*Evidence.* `axum::serve(listener, …)` (`main.rs:44`) runs with no header-read timer and no body-rate limit. My test
script (`scratchpad/scripts/slow.py`) trickled one header line per second, then one body byte per second against
`POST /xmlrpc.php` with `Content-Length: 1000000`: **both connections were still open after 75 s** (04/F4 saw 47.6 s
for the header case). Dynamic work has no deadline either. A blocking thread cannot be cancelled, so S-05-style CPU
work runs to completion while holding one of 512 blocking threads, a DB connection (pool max 64,
`rf-core/src/db.rs:129`) and 5–9 MiB of per-thread caches (bench).

*Fix:* 04/F4 (hyper-util server with `header_read_timeout`, a minimum body rate, connection caps and a semaphore in
front of `spawn_blocking` returning 503). Additionally, a **cooperative deadline**: `Ctx` gets
`deadline: Instant` (default 30 s, `max_execution_time`). `Ctx::check_deadline()?` is called from the hot loops
(the hook iterator, the WP_Query loop, kses tag loop, XML-RPC multicall, block render). On timeout it returns the
PHP-style fatal error page ("Maximum execution time of 30 seconds exceeded" → critical-error response). This is the
equivalent of PHP's `max_execution_time` and the only way to bound pathological CPU in a shared process.
**Effort M.**

### S-05 — Quadratic XML attribute check in unauthenticated XML-RPC (High, pre-auth CPU DoS; RUSTSEC-2026-0194)

*Evidence.* `rf-xmlrpc/src/ixr.rs:606` explicitly calls `e.attributes().with_checks(true)`. In quick-xml < 0.41
the duplicate-name check is O(n²). The `xmlrpc_element_limit` (30,000, `ixr.rs:548`) counts `<` only, so attributes
are not limited.

| attributes on `<methodCall>` | body | RustFolio | PHP (built-in server, :8081) |
|---:|---:|---:|---:|
| 5,000 | 44 KB | 0.04 s | – |
| 20,000 | 189 KB | 0.37 s | – |
| 40,000 | 389 KB | 1.80 s | – |
| 80,000 | 789 KB | **14.7 s** | 6.6 s |

The time is quadratic: an 8 MB body is roughly 25 minutes of CPU per request, with no time limit (S-04). PHP's expat
is also slow on this input, but PHP has `max_execution_time` and its process isolation. The second advisory,
RUSTSEC-2026-0195 (`NsReader` namespace allocation), is **not reachable**: no code uses `NsReader`
(`grep NsReader` → none).

*Fix:* bump `quick-xml` to ≥ 0.41 in the workspace (`Cargo.toml:73`; users are `rf-xmlrpc`, `rf-media`,
`rf-blocklib-query`). Until then, use `with_checks(false)` plus a linear `HashSet` duplicate check, which still
rejects duplicates like expat. Cap the XML-RPC body at 8 MiB (S-03). Also cap the attribute count per element
(PHP/expat accepts any number, so the cap is a hardening knob, off in parity mode). **Effort S.**

### S-06 — rf-media oEmbed has its own HTTP client with a weaker SSRF filter (High, contributor)

*Evidence.* `rf-media/src/oembed.rs:209` (`host_is_safe`) and `:250` (`wp_safe_remote_get`) re-implement
`wp_safe_remote_get` with a raw `ureq::Agent`. They do not go through `rf_core::http_api`. Compared with
`rf_core::http_api::wp_http_validate_url` (`rf-core/src/http_api.rs:598`) and with PHP:

* only `127/8, 10/8, 0/8, 172.16/12, 192.168/16` are blocked: **169.254.0.0/16 (cloud metadata), 100.64/10,
  198.18/15 and multicast pass**;
* IPv6 targets are not checked at all (`if let IpAddr::V4`). A host that resolves to `::1`, `fd00::/8` or `fe80::/10`
  passes;
* `user:pass@` in the URL is not rejected, and neither are hosts containing `:#?[]`;
* ureq's default of **10 redirects** is followed, with no check on any hop;
* `pre_http_request`, `http_request_args`, `http_response`, `WP_HTTP_BLOCK_EXTERNAL`/`WP_ACCESSIBLE_HOSTS` and
  `http_api_debug` are all bypassed, so a plugin that blocks outbound traffic is silently ignored.

Reachability: oEmbed discovery runs for any URL on its own line in post content (autoembed, `embed_oembed_discover`
defaults to true). A contributor's preview or the REST `content.rendered` therefore makes the server fetch the URL,
and `/oembed/1.0/proxy` and `wp_ajax_parse_embed` do the same (edit_posts). Result: blind SSRF to
`http://169.254.169.254/latest/meta-data/…` and to internal HTTP services from a contributor account. PHP blocks
169.254 in `wp_http_validate_url`.

The same bypass exists in `rf-media/src/editor.rs:576` (`fetch_url`, used when an image path is a URL; parity with
GD's `file_get_contents`, but it should still use the safe API) and `rf-install/src/install.rs` (installer only).

*Fix:* delete the private client and call `rf_core::http_api::wp_safe_remote_get` with
`limit_response_size: 150 KB` (PHP's `oembed_remote_get_args` default). Add a CI lint: `ureq::` may only appear in
`rf-core/src/http_api.rs` (a `clippy.toml` `disallowed-methods` / `disallowed-types` entry). **Effort S.**

### S-07 — `wp_safe_remote_*` follows redirects without re-validating them; DNS resolved twice (Medium)

*Evidence and fix:* 04/F7 is correct about rf-core: `ureq_transport` sets `.max_redirects(args.redirection)`
(`http_api.rs:473`) with no per-hop check, whereas WordPress hooks `WP_Http::validate_redirects` on
`requests.before_redirect` whenever `reject_unsafe_urls` is set. Validation resolves with `gethostbyname` (first A
record only, `:583`), and ureq resolves again, so DNS rebinding and A/AAAA splitting are possible.

**Correction to 04/F7:** `pingback.ping` is *not* reachable through redirects. It passes `redirection: Some(0)` and
`limit_response_size: 153_600` (`rf-xmlrpc/src/pingback.rs:165-166`), exactly like PHP. The reachable callers are:
the RSS block (`rf-blocklib-query/src/rss.rs:79`, `redirection: 5`, contributor), REST url-details
(`rf-rest-site/src/misc.rs:220`, edit_posts), pingback **discovery** for outgoing pings
(`rf-xmlrpc/src/pings.rs:164/175`, author publishing a link), widgets/dashboard feeds (admin), and S-06 once it
is routed through rf-core.

*Fix:* follow redirects manually and re-validate each `Location`. Pin the connection to the validated IP with a
custom ureq `Resolver`, validate every resolved address (IPv4 and IPv6), and add the IPv6 ranges (`::1`,
`fc00::/7`, `fe80::/10`, `::ffff:0:0/96` mapped). Parity-neutral (WordPress does this). **Effort S.**

### S-08 — Unbounded outbound response bodies (Medium, contributor memory DoS)

*Evidence.* `ureq_transport` explicitly removes ureq's 10 MB default body limit:
`resp.body_mut().with_config().limit(u64::MAX)` (`http_api.rs:515`). The only bound is `limit_response_size` when
the caller sets one. The `gzip` feature is enabled (`Cargo.toml:84`), so a 10 MB gzip bomb inflates to several GB in
the **shared** process. REST url-details (`rf-rest-site/src/misc.rs:219-222`) fetches without a limit and truncates
to 150 KB *afterwards*. PHP's `WP_REST_URL_Details_Controller::get_remote_url()` passes
`limit_response_size => 150 * KB_IN_BYTES`. The RSS block passes no limit either (parity with SimplePie, but PHP's
`memory_limit` contains the damage).

*Fix:* pass `limit_response_size` in url-details (parity). Add a global ceiling (`RUSTFOLIO_HTTP_MAX_RESPONSE`,
default 32 MiB) applied after decompression, so nothing can exceed it even with `limit_response_size` unset.
**Effort S.**

## 3. Medium and low findings

### S-09 — SQL escaping assumptions (Medium, depends on configuration)

RustFolio has two SQL paths. One sends values as server-side prepared statement parameters (`Db::get_results` with
`?`, `rf-core/src/db.rs:184`), which is safe. The other builds SQL text with `esc_sql()` / `q()` exactly like
`$wpdb` (WP_Query, the meta/date/tax queries, comment/user/term queries, search, canonical, export: ≈400 `format!`
sites). I reviewed the high-risk patterns against the PHP originals: `ORDER BY` (allow-listed `parse_orderby`, `ASC`
or `DESC` only), `IN (...)` lists (escaped or integer-cast), `LIKE` (`esc_like` + `esc_sql`), names and slugs
(`sanitize_title_for_query` strips everything except `[%a-z0-9 _-]`), and identifiers (table names from config). **I
found no injection that differs from WordPress.** The escaping layer itself has two RustFolio-only weaknesses:

1. **`NO_BACKSLASH_ESCAPES`.** All five `esc_sql` copies (`rf-models/src/posts/query.rs:29`,
   `rf-models/src/users/util.rs:17`, `rf-schema/src/util.rs:312`, `rf-query/src/util.rs:209` → rf-models,
   `rf-admin/src/export.rs:451`) escape `'` as `\'`. The connection init `SQL_MODE_FIX` (`db.rs:84`) removes
   WordPress' incompatible modes but **keeps** `NO_BACKSLASH_ESCAPES`. If the DBA sets it globally (some hardened
   MySQL and MariaDB profiles do), `\'` no longer escapes and every escaped string literal becomes an injection
   point (for example `?s=` search). PHP is immune: `mysqli_real_escape_string` checks the server status flag and
   doubles the quote. *Fix:* add `',NO_BACKSLASH_ESCAPES,'` to the `REPLACE` chain in `SQL_MODE_FIX` (one line,
   parity-neutral).
2. **Multi-byte charsets.** `SET NAMES {DB_CHARSET}` (`db.rs:120`) takes any charset from wp-config. With `gbk`,
   `big5`, `sjis` or `cp932`, the byte-level escaper is unsafe: the UTF-8 bytes of `中` followed by `'` become
   `E4 B8 AD 5C 27`, which GBK reads as `[E4B8][AD5C]'`, an unescaped quote. Such a charset would also corrupt all
   data, because Rust strings are UTF-8. *Fix:* at boot, refuse any `DB_CHARSET` other than `utf8mb4`, `utf8`,
   `utf8mb3` or `latin1`.
3. **One escaper.** Consolidate to `rf_core::db::esc_sql` / `quote()`. Deny local copies with a
   `clippy::disallowed_methods` rule, and move query builders to placeholders step by step. That is invisible in
   output if the generated SQL text is kept for the `query` filter, by interpolating only at the final step.
   `rf-admin/src/export.rs:451` escapes only `\` and `'` (NUL and CR/LF are not escaped). That is safe in MySQL
   but should be unified.

### S-10 — The static server ignores `.htaccess` deny files (Medium; High for migrated sites)

04/F6 has the evidence (a `Require all denied` directory served with 200, symlinks followed, no `nosniff`). The
audit view: UpdraftPlus (`wp-content/updraft/`), Duplicator, WooCommerce (`uploads/wc-logs`,
`uploads/woocommerce_uploads`), Gravity Forms and WP Activity Log store **database dumps, logs and customer
downloads** under `wp-content`, protected only by `.htaccess`. A site moved from Apache to RustFolio with its
`wp-content` exposes them immediately, at predictable or brute-forceable URLs. The fix is designed in 04 §4.10
(honour `Deny from all` / `Require all denied` in any ancestor `.htaccess` below `wp-content`; deny-list backup and
log extensions such as `.sql.gz`, `.bak`, `.old`, `.orig`, `.swp`, `~`, `.zip` in plugin data directories;
`nosniff`; `SymLinksIfOwnerMatch`-like behaviour). Apache honours those files, so the default is "on" and parity
mode keeps it on.

### S-11 — `X-Forwarded-Proto` trusted from any client (Medium)

`http_server.rs:102`; `is_ssl()` = `ctx.req.https` (`rf-core/src/links.rs:11`). This changes generated URLs and the
cookie scheme for whoever sends the header, which enables cache poisoning behind a caching proxy, and it differs
from PHP output. The fix (trusted-proxy list, default empty) is in 04 §4.2. It applies equally to the planned
client-IP logic. `REMOTE_ADDR` is currently the TCP peer, which is correct.

### S-12 — Duplicated security primitives have drifted (Medium, latent)

The wave rules ("no same-wave dependencies") produced many independent ports of the same PHP functions:

| function | definitions | independent ports (not one-line wrappers) |
|---|---:|---|
| `esc_url` | 14 | rf-formatting, rf-assets, rf-html, rf-auth, rf-schema, rf-models (comments fallback), rf-blocks (fallback) |
| `esc_attr` / `esc_html` | 14 / 12 | rf-formatting, rf-core (`specialchars` only), rf-html, rf-l10n |
| `wp_kses_bad_protocol` | 6 | rf-core, rf-formatting, rf-auth, rf-schema, rf-html, rf-themejson |
| `wp_strip_all_tags` | 8 | rf-formatting, rf-auth, rf-assets, rf-models (×2), rf-schema, rf-themejson, rf-admin |
| `sanitize_key` / `sanitize_text_field` / `is_email` | 7 / 6 / 4 | — |
| `esc_sql` | 5 | see S-09 |

Differential fuzz with 451 inputs per function, compared with PHP 7.1.5 through `wp-php`:

| implementation | mismatches | example |
|---|---:|---|
| rf-formatting `esc_url` / `esc_attr` / `esc_html`, rf-auth / rf-schema `esc_url`, rf-html / rf-l10n `esc_attr` | **0** | — |
| rf-assets `esc_url` (`rf-assets/src/esc.rs:156`) | **21** | `feed:javascript:alert(1)` → PHP `''`, rf-assets `feed:javascript:alert(1)`; 14 more inputs that PHP rejects come out non-empty |
| rf-core `esc_html` / `esc_attr` (`rf-core/src/escape.rs:79/83`; used by rf-models `esc_attr` and rf-auth nonces/die) | **8** | `javascript&colon;alert(1)` → PHP `javascript&amp;colon;…`, rf-core keeps `&colon;` (no `wp_kses_normalize_entities`), so an HTML5 named entity survives in attributes |
| rf-html `esc_url` (`rf-html/src/esc.rs:673`) | **2 (panic)** | `%0a` → PHP `http://` (with a notice), rf-html **panics** with "index out of bounds" |

None of these is an exploitable XSS today: rf-assets escapes developer-registered `src` values, and rf-core's
`esc_attr` is used for nonces, referer fields and `lang` attributes. They are latent bugs that will turn into
vulnerabilities as soon as someone calls the "wrong" copy on user data, for example an `href` built with
`rf_models::…::esc_attr`.

*Fix:* one implementation per function in `rf-formatting`. It is wave 1, so all later crates can depend on it.
Wave-1 siblings that cannot depend on it get it through the existing hook points, and the fallbacks become
`unimplemented → ""` (fail closed). Make `rf_core::escape` delegate to it after boot. Add the escfuzz harness as a CI
test with recorded PHP fixtures (`tests/fixtures/escaping_oracle.json`). **Effort M.** Parity-neutral (fixes
parity).

### S-13 — Panics reachable from input (Low)

The non-test code has ≈600 `.unwrap()`, ≈220 `.expect(` and ≈320 `[0]` indexes. `dispatch.rs` wraps the handler
in `catch_unwind`, so a panic becomes the critical-error page (500, like a PHP fatal). The exceptions are panics
before `spawn_blocking` (in the async `handle`: the connection is dropped) and **stack overflows** (S-01/S-02),
which abort. One input-reachable panic was found by fuzzing: `rf-html/src/esc.rs:673`
(`url.as_bytes()[0]` after `%0a` stripping). It is reached through `tag_processor_esc_url` when an HTML API
`set_attribute` URL value has no `esc_url` hook installed. *Fix:* `.first()` there. Add `cargo fuzz` targets for
the HTML tag processor, the block parser, kses, `parse_str`, `unserialize`, IXR and `wp_validate_redirect`, and run
them nightly. **Effort S** (+ CI time).

### S-14 — `adminhash` compared with `==` (Low)

`rf-admin/src/settings.rs:207`: `stored.as_deref() == Some(hash.as_str())`. PHP uses
`hash_equals( $new_admin_details['hash'], $_GET['adminhash'] )` and also checks `is_array`. The page requires
`manage_options`, so the timing is barely exploitable, but use `rf_auth::crypto::hash_equals`. **Effort S.**

### S-15 — Predictable temp files in `/tmp` (Low, local attacker)

`rf-media/src/upload.rs:469` (`temp_dir()/php{uniqid}`) and `rf-media/src/async_upload.rs:116`
(`rf-media-check-{uniqid}`) use time-based names and `std::fs::write`, which follows symlinks and does not use
`O_EXCL`. On shared hosting, a local user can pre-create the symlink and make RustFolio overwrite any file it can
write to. PHP uses random `mkstemp` names. *Fix:* the `tempfile` crate (`NamedTempFile::new_in(private_dir)`,
mode 0600), with a private `RUSTFOLIO_TMP_DIR` defaulting to `wp-content/rustfolio-tmp` (0700). **Effort S.**

### S-16 — Constant-time comparison (Low)

`rf-auth/src/crypto.rs:64` is a correct XOR loop, but nothing stops LLVM from adding an early exit in the future.
Use `subtle::ConstantTimeEq` (a tiny dependency). Callers: cookie HMAC (`cookies.rs:212`), nonces
(`nonces.rs:89/92`), reset keys (`reset.rs`), fast hashes. **Effort S.**

### S-17 — REST fallback query strips quotes instead of escaping them (Low, latent)

`rf-rest/src/controllers/posts_query.rs:332, 379, 434` interpolate post types and statuses with
`t.replace('\'', "")`. A trailing backslash would still escape the closing quote. The values come from registered
types and statuses today, and the module only runs when the rf-query bridge is missing
(`rustfolio/src/glue/wave2.rs:871` installs it). *Fix:* `esc_sql`, or delete the fallback once wave 3 is
integrated. **Effort S.**

### S-18 — `unserialize` without a depth limit (Low)

`rf-core/src/php.rs:235` recurses per nesting level. Inputs come from the DB, and WordPress double-serializes
user-supplied serialized strings, so an attacker-controlled depth is unlikely, but a corrupted or imported option can
crash the process. Mirror PHP's `unserialize_max_depth` = 4096 and run under the S-02 stack guard. `entries()`
already caps preallocation at 4096, which is good. **Effort S.**

### S-19 — Secrets in logs (Low)

`dispatch.rs::respond` logs `"{method} {request_uri} failed: {e}"`. Request URIs can carry
`wp-login.php?action=rp&key=…&login=…`, `_wpnonce`, `app_password` (authorize-application) or `token`. Add a
`redact_uri()` helper (keys `key`, `pwd`, `pass*`, `token`, `nonce`, `_wpnonce`, `password`) for every
`tracing` call that includes a URI. DB error messages (for example "Duplicate entry '…'") can contain values. Log
them at `debug` only. **Effort S.**

### S-20 — Dependencies (cargo audit, 2026-12-09)

| crate | version | advisory | reachable? | action |
|---|---|---|---|---|
| quick-xml | 0.38.4 | RUSTSEC-2026-0194 quadratic duplicate-attribute check (7.5) | **yes**: S-05 | upgrade to ≥ 0.41 |
| quick-xml | 0.38.4 | RUSTSEC-2026-0195 `NsReader` namespace allocation (7.5) | no (`NsReader` not used) | the same upgrade |
| chrono / chrono-tz | 0.4.45 / 0.10.4 | unmaintained (2026-09) | n/a | track the successor (jiff); rf-l10n owns the date code |
| rustls-pemfile | 2.2.0 | unmaintained | via `mysql 28` | upgrade mysql when available |
| pin-utils, async-std | — | unmaintained | async-std is dev-only | — |

Add `cargo audit` and `cargo deny check advisories bans sources` (crates.io only, no git dependencies, deny
duplicate majors of `rustls`/`ring`) to CI. The binary should also embed its `Cargo.lock` (`cargo auditable build`)
so that deployed binaries can be scanned. No `unsafe` exists in the crates (only `examples/bench_bootstrap.rs`
`set_var`). Lock that in with `[workspace.lints.rust] unsafe_code = "forbid"`. **Effort S.**

### S-21 — Smaller observations

* `wp_authorize_application_password_request_errors` passes a *copy* of the errors
  (`rf-admin/src/authorize_application.rs:84`, the comment says so): plugins cannot veto an authorization request as
  they can in PHP. This is a hook-semantics gap for security plugins. Pass a shared `WpError` (`Rc<RefCell<…>>`)
  argument.
* Directory redirects (`dispatch.rs:296`) build `Location` from the client's `Host` header. Apache does the same
  with `UseCanonicalName Off`, but once trusted-proxy/host configuration exists, use the canonical `home` host.
* `CompressionLayer` (`main.rs:37`) compresses HTML that contains nonces and reflected input (BREACH). This is the
  same as typical WP deployments with mod_deflate. Hardening option: no compression for `text/html` responses that
  set auth cookies, or length padding. Low priority.
* `RUSTFOLIO_DEBUG_ROUTES=1` exposes `/rustfolio-status.php` without auth (user id, blogname). Gate it to
  `manage_options` or loopback.
* `nav-menus.php`, `link.php` and `network/sites.php` handle no state changes yet. The nav-menus slot is not
  implemented (`rf-admin-content/src/theme_screens.rs:65`). When ported they need the PHP nonce actions
  `update-nav_menu`, `delete-nav_menu-{id}`, `move-menu_item`, `delete-menu_item_{id}`, `save-menu-locations`,
  `nav_menus_bulk_actions` (a review checklist item for the wave-3 reviewer).

## 4. Verified correct (no action needed)

* **admin-ajax**: I compared each of the 46 Rust `wp_ajax_*` handlers with its PHP counterpart for nonce
  (`check_ajax_referer` / `wp_verify_nonce`) and capability checks. Every PHP check is present. The only "missing"
  one, `dismiss-wp-pointer`, is commented out in PHP as well. The dispatcher mirrors `admin-ajax.php` (core action
  allow-lists, `wp_ajax_` vs `wp_ajax_nopriv_`, the 400 for unknown actions).
* **Admin screens**: `admin_bootstrap` calls `auth_redirect` (`rf-admin/src/bootstrap.rs:97`). `build_admin_menu`
  ends with `user_can_access_admin_page` → 403 (`menu.rs:1146`). The routed screens carry the PHP
  `check_admin_referer` actions (script comparison; the remaining differences are unported screens, see S-21).
  `options.php` checks `{option_page}-options` and the per-page capability.
* **REST**: cookie authentication without a `X-WP-Nonce` is treated as logged out (verified:
  `/wp/v2/users/me` → 401, `POST /wp/v2/posts` with a valid admin cookie but no nonce → 401). Unauthenticated sweep
  of every registered route and method (`scratchpad/scripts/restsweep.py`): no POST/PUT/PATCH/DELETE returned < 400.
  A missing `permission_callback` keeps PHP's semantics (public, with a `_doing_it_wrong` notice).
* **XSS**: kses for a contributor (title, content, excerpt with `<script>`, `onerror`, `javascript:`, entity-encoded
  `jav&#x09;ascript:`, an SVG handler, `iframe srcdoc`, `style=url(javascript:)`, `form action`) gave
  **byte-identical** results to PHP `wp_filter_post_kses` / `wp_filter_kses`. The `_wp_unfiltered_html_comment`
  check fails closed (`rf-models/src/comments.rs:1752`, wired in `glue.rs:351/362`). Reflected-XSS probe: 13 routed
  admin screens × 63 parameters with `zq"'><zqx1>`, no unescaped reflection.
* **Auth**: cookie HMAC = PHP's (`pass_frag` rules for `$P$` / `$2y$` vs `$wp$`), constant-time compare, session
  token verification, a 1 h POST/Ajax grace period. `wp_check_password` handles `$wp$2y$` (SHA-384 HMAC prehash),
  `$2y$`, phpass and md5, with the 4096-byte cap. Reset keys use `wp_fast_hash` (BLAKE2b) with expiry and the
  legacy phpass path. Randomness comes from `rand::thread_rng` (ChaCha, OS-seeded) or `OsRng`. Nonces use the PHP
  tick/user/token/action formula. XML-RPC keeps PHP's `auth_failed` multicall brute-force guard
  (`rf-xmlrpc/src/server.rs:606-624`) and recursion ban.
* **Redirects**: `wp_sanitize_redirect` / `wp_validate_redirect` (`rf-auth/src/redirect.rs:102/123`) are faithful
  (CR/LF deep-replace, backslash stripping, `//` handling, `:/?#@` in user/pass/host, `allowed_redirect_hosts`).
  `wp-login.php` uses safe redirects exactly where PHP does. Invalid header values are dropped by `to_axum`, so no
  CRLF injection is possible.
* **XML**: `DocType` and `Decl` events are rejected and only the 5 predefined entities plus character references are
  accepted (`ixr.rs:577-680`), so XXE and billion-laughs are impossible. The `xmlrpc_element_limit` of 30,000 holds
  (a 100k-deep document → parse fault; 7,400-deep arrays processed fine). WXR import is not ported.
* **JSON**: REST bodies go through serde_json (recursion limit 128, safe; PHP allows 512).
  `blockkses::php_json_decode` enforces 512.
* **Paths**: `static_path` rejects `..`, dotfiles, `.php`-family extensions and anything outside
  `wp-admin|wp-includes|wp-content` (`http_server.rs:183-218`). `load-scripts.php` / `load-styles.php` only read
  registered handles with a character allow-list (`rf-assets/src/loader.rs:1089-1200`). The file editors use
  `validate_file` plus allow-lists, and revert PHP edits to the active theme or plugin. No ZIP extraction exists
  (plugin and theme upload are not ported). Upload type checks (`wp_check_filetype_and_ext`, `unfiltered_upload`)
  are ported, and RustFolio never executes uploaded `.php`.
* **Regex**: the `regex` crate is linear time. The 13 fancy-regex sites are fixed patterns, or developer schema
  patterns (`rf-rest/src/schema.rs:401`). fancy-regex has a backtrack limit, and the code handles errors with
  `.ok()` / `unwrap_or(false)`.

## 5. Issues WordPress has too (parity): decide behind the switch

These are WordPress' own behaviours. Fixing them changes output, so each must be a configurable feature with a secure
default and must be off in `RUSTFOLIO_PARITY` mode. All of them are designed in `04-security-hardening.md`.

| issue | where | 04 section |
|---|---|---|
| User enumeration (`/?author=N` redirect, `/wp/v2/users`, login error messages, login timing: unknown user skips bcrypt) | rf-rewrite canonical, rf-rest users, rf-auth authenticate | 4.7 |
| Login, XML-RPC and app-password brute force; bcrypt CPU per attempt (a CPU DoS in a shared process) | rf-login, rf-xmlrpc, rf-auth | 4.3, 4.8 |
| XML-RPC `system.multicall` × `pingback.ping` = reflected DDoS (each entry is an outbound fetch with a 10 s timeout) | rf-xmlrpc | 4.8 |
| Installer and setup-config takeover while not installed or without a config | rf-install | 4.18 |
| No `SameSite` on auth cookies (`rf-core/src/app.rs:534` `set_cookie` has no SameSite parameter) | rf-core, rf-auth | 4.5 |
| No HSTS / CSP / Referrer-Policy / Permissions-Policy; `X-Frame-Options` only on admin and login | rf-core `http_api.rs:840-860` | 4.9 |
| REST CORS reflects any `Origin` with credentials (safe only because of the nonce) | rf-rest server | 4.9 |
| Password reset email flooding and user existence oracle | rf-auth reset | 4.3 / 4.7 |

## 6. Action plan (ranked by impact ÷ effort)

| rank | action | fixes | crate / module | effort | parity |
|---:|---|---|---|---|---|
| 1 | PHP input limits in `parse_str`, cookies and multipart (nesting 64, 1000 vars, O(1) append, iterative normalize) | S-01, 04/F2 | rf-core `http.rs` | S | improves parity |
| 2 | Request thread stacks of 64 MiB + `stacker` guards + block nesting cap (512) in render, serialize and kses; supervisor docs | S-02, S-18 | rustfolio `main.rs`, rf-blocks, rf-formatting, rf-core `php.rs` | S–M | neutral |
| 3 | Body limits (8 MiB default, per-route upload limit, streaming multipart, parse inside `spawn_blocking`, `Bytes` body) | S-03 | rustfolio `http_server.rs`, rf-media `UploadLimits` | S–M | neutral (PHP drops oversized bodies; emulate in parity mode) |
| 4 | Header and body timeouts, connection caps, `spawn_blocking` semaphore → 503, cooperative `max_execution_time` deadline in `Ctx` | S-04, S-05 (CPU) | rustfolio `main.rs`/`http_server.rs`, rf-core `Ctx`/hooks | M | neutral |
| 5 | quick-xml ≥ 0.41 (or linear duplicate check) + XML-RPC body cap + `cargo audit`/`deny` in CI + `unsafe_code = "forbid"` | S-05, S-20 | workspace `Cargo.toml`, rf-xmlrpc `ixr.rs:606` | S | neutral |
| 6 | One outbound HTTP path: delete rf-media's private client; per-hop redirect validation, IP pinning, IPv6 ranges; 32 MiB global response cap; url-details 150 KB | S-06, S-07, S-08 | rf-core `http_api.rs`, rf-media `oembed.rs`/`editor.rs`, rf-rest-site `misc.rs` | S–M | neutral (WordPress behaviour) |
| 7 | SQL: strip `NO_BACKSLASH_ESCAPES`, refuse unsafe `DB_CHARSET`, a single `esc_sql` (clippy `disallowed_methods`) | S-09, S-17 | rf-core `db.rs`, rf-models, rf-schema, rf-admin | S | neutral |
| 8 | Static server: `.htaccess` deny emulation + sensitive-extension deny list + `nosniff` + streaming/`Range` (`ServeFile`) + symlink policy | S-10, S-03 (static) | rustfolio `http_server.rs` | M | Apache parity (on in parity mode) |
| 9 | Consolidate escaping and sanitizing primitives into rf-formatting; fail-closed fallbacks; escfuzz vs PHP fixtures in CI; `cargo fuzz` targets | S-12, S-13 | all crates; new `tests/escaping_oracle` | M | neutral (fixes parity) |
| 10 | Trusted proxies for `X-Forwarded-*` (default none), `subtle` for comparisons, `hash_equals` for adminhash, `tempfile` for uploads, log redaction | S-11, S-14, S-15, S-16, S-19 | rustfolio, rf-auth, rf-admin, rf-media | S | improves parity / neutral |

Suggested order: 1, 2 and 5 together form the first PR ("process safety"). It closes both critical crashes and the
pre-auth CPU DoS with very little code. 3 and 4 follow with the performance work on the blocking pool (01-perf
roadmap items 4 and 5). Then 6, 7 and 10 as one small PR each, and 8 and 9 alongside the wave-3 integration.

**Regression tests to add** (all run without PHP): the crash corpus (nested query string, nested form fields,
nested blocks depth 10k, IXR attributes 80k) must return a response within 2 s and leave the process alive.
Escaping-oracle fixtures (451 inputs × 3 functions, captured from wp-php). An SSRF table (`169.254.169.254`, `[::1]`,
a host with only an AAAA record, `user:pass@`, a 302 to loopback) must give `http_request_failed`. Also `SQL_MODE`
including `NO_BACKSLASH_ESCAPES` → the search query stays correct.

## Appendix A — Reproduction (own instance only; never against :8090/:8081)

```bash
# Server on a copy of wp_ref (RUSTFOLIO_CONFIG = a copy of web/wp-config.php with DB_NAME changed)
RUSTFOLIO_LISTEN=127.0.0.1:18763 RUSTFOLIO_WEB_ROOT=web RUSTFOLIO_CONFIG=/path/cfg/wp-config.php target-plan-sec/release/rustfolio
# S-01 (curl -g: no URL globbing)
curl -g "http://127.0.0.1:18763/wp-login.php?$(python3 -c "print('a'+'[x]'*3000+'=1')")"
# S-02 (contributor cookie jar + REST nonce from admin-ajax.php?action=rest-nonce)
python3 -c "import json;n=2000;print(json.dumps({'title':'d','status':'draft','content':'<!-- wp:group -->'*n+'<p>x</p>'+'<!-- /wp:group -->'*n}))" > deep.json
curl -b contrib.txt -H "X-WP-Nonce: $NONCE" -H 'Content-Type: application/json' --data-binary @deep.json 'http://127.0.0.1:18763/?rest_route=/wp/v2/posts'
# S-05
python3 -c "print('<?xml version=\"1.0\"?><methodCall '+' '.join('a%d=\"\"'%i for i in range(80000))+'><methodName>demo.sayHello</methodName></methodCall>')" > a.xml
curl -X POST -H 'Content-Type: text/xml' --data-binary @a.xml http://127.0.0.1:18763/xmlrpc.php
```

Scratch tooling (not part of the repository) is in the session scratchpad: `scripts/ajaxcmp.py` (ajax
nonce/capability comparison), `scripts/noncecmp.py` (screen nonce actions), `scripts/xss.py` (reflection probe),
`scripts/restsweep.py` (REST unauthenticated sweep), `scripts/slow.py` (slowloris), `escfuzz/` (escaping
differential).
