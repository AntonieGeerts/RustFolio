# 04 — Security hardening: what RustFolio can ship natively, beyond WordPress

Status: design / analysis (read-only pass, 2026-12-09). No code was changed. Measurements were taken against the
`target-serve` release binary (built 2026-12-08 22:10) on a private DB copy (`rf_plan_sec`, port 18473), and against
PHP WordPress 7.1.5 (`php -S` on the `wp-eval` tree with `RF_WP_DB=rf_plan_php`, port 18474, plus read-only GETs on
:8081). File:line references are to the current tree. Both private DBs and servers were removed at the end.

---

## 0. Summary

RustFolio's security position differs from PHP WordPress in two ways that set the priorities:

1. **Whole classes of WordPress compromise cannot happen.** No PHP runs. Uploaded or edited `.php` files never
   execute (`http_server.rs:202` refuses to serve them, and nothing interprets them). Plugin and theme zips are never
   installed (`rf-admin-site/src/upgrader.rs:6-11`), and `unserialize()` has no gadget chains. Webshells, malicious
   plugin uploads and RCE through the theme editor are not possible. The remaining risks are account takeover,
   denial of service, data exposure, injected JavaScript, SSRF and stored XSS.
2. **WordPress site owners lose their security plugins on migration.** Wordfence, Limit Login Attempts, Two Factor,
   WP 2FA, Solid Security, WP Activity Log, "Disable XML-RPC", "Disable Emojis" and UpdraftPlus are PHP and cannot run
   on RustFolio. A site that moves from WordPress to RustFolio currently becomes less protected than before. Native
   equivalents are needed for adoption, not as extras. Section 4 designs them so they read and write the same
   usermeta and options as the most common plugins where possible, so a site can move back to PHP.

This pass also found **pre-auth denial-of-service bugs in the current code** (F1–F4). They need fixing before any
feature work. Each fix is parity-neutral: it makes RustFolio behave like PHP (`max_input_nesting_level`,
`max_input_vars`, `post_max_size`) or like Apache (`mod_reqtimeout`, `.htaccess` deny).

| # | Severity | Finding (measured) |
|---|---|---|
| F1 | **Critical** | One unauthenticated 17.5 KB GET (`?a[x][x]…` nested 2,500 deep) **aborts the whole server process** with a stack overflow. PHP answers 200. |
| F2 | High | `a[]=…` repeated is O(n²) in `insert_php_key`: 40k appends (240 KB body) take 3.3 s of CPU versus 0.03 s in PHP. An 8 MB body would take about an hour per request. |
| F3 | High | Every non-static request body is buffered up to 256 MiB, unauthenticated. Four parallel 200 MB POSTs to wp-login.php pushed peak RSS from 40 MB to **2.98 GB**, and RSS stayed at 472 MB afterwards. |
| F4 | High | No header-read timeout (a partial request stayed open more than 47 s, i.e. slowloris works) and no admission control (blocking pool of 512 threads). |
| F5 | Medium | `X-Forwarded-Proto` is trusted from any client. A spoofed header switches URLs in the output to https (PHP ignores it), which enables cache poisoning behind a caching proxy. |
| F6 | Medium | The static server ignores `.htaccess` deny rules, follows symlinks out of the web root, serves `*.bak`, `*.sql.gz` and backup archives, and serves uploaded `.html`/`.svg` inline with no `nosniff`. |
| F7 | Medium | SSRF: `reject_unsafe_urls` is not re-checked on redirects (WordPress does this through `validate_redirects`), and DNS is resolved twice (rebinding). |
| F8 | Medium (parity) | User enumeration via login errors, lost password, `?author=N`, REST `/wp/v2/users`, oEmbed and the users sitemap, plus a ~45 ms timing oracle. Same as WordPress. |
| F9 | Medium | Login costs 64 ms of CPU for an existing user (9 ms for an unknown one), with no rate limiting: about 220 attempts/s saturate 14 cores. |
| F10 | Medium | Secrets: setup-config writes wp-config.php mode 0666 (as WordPress does); the mail log in `wp-content/` (0644) contains password-reset links. |

Top 10 actions, ranked by impact/effort, are at the end (section 7).

---

## 1. Principles and the parity switch

### 1.1 Compatibility rules (unchanged)

* Existing databases, URLs, themes, REST/XML-RPC clients and hook semantics keep working.
* **Parity-neutral** changes (internals, robustness, behaviour PHP or Apache already has) are always on.
* **Output- or behaviour-changing** features (headers, rate limits, hardened defaults, 2FA screens, new admin pages) go
  behind configuration with **secure defaults**.
* `define('RUSTFOLIO_PARITY', true)` turns all of them off. rf-difftest, the parity tests and the benchmark's
  correctness gate set it, so their output stays byte-identical to PHP WordPress. Benchmarks should report both modes.

### 1.2 One configuration model for every feature

`rf_core::security::SecurityConfig` (new module in rf-core, so every crate can read it without depending on the new
crate):

```rust
pub struct SecurityConfig {
    pub parity: bool,                   // RUSTFOLIO_PARITY
    pub profile: Profile,               // Compat | Standard (default) | Strict
    pub login_limit: LoginLimitCfg,     // section 4.3
    pub two_factor: TwoFactorCfg,       // 4.4
    pub headers: HeaderCfg,             // 4.9
    pub xmlrpc: XmlrpcMode,             // 4.8
    pub enumeration: EnumerationCfg,    // 4.7
    pub trusted_proxies: Vec<IpNet>,    // 4.2
    pub privacy: PrivacyCfg,            // 4.19
    // ...
}
impl SecurityConfig {
    /// Effective value: parity forces every output-changing feature off.
    pub fn on(&self, f: Feature) -> bool { !self.parity && self.enabled(f) }
}
```

Precedence:

1. A `RUSTFOLIO_*` constant in wp-config.php, or an environment variable of the same name, **locks** the setting.
   The UI shows it read-only with "Defined in wp-config.php", as WordPress does for `DISALLOW_FILE_EDIT`.
2. The `rustfolio_security` option (autoloaded, a serialized array, edited on Settings → Security).
3. The profile default.

The config is built at boot and kept in an `App` registry slot behind a `RwLock<Arc<SecurityConfig>>`. The
`update_option_rustfolio_security` hook swaps it, so no per-request parsing is needed. Pre-dispatch code
(`http_server.rs`, before `spawn_blocking`) reads it without a `Ctx`.

**Profiles**, so typical site owners make one decision:

* **Standard** (default): every safe default in this document.
* **Strict**: adds enforced CSP on wp-admin, 2FA required for administrators, XML-RPC off, and REST users hidden from
  everyone without `list_users`.
* **Compat**: WordPress behaviour plus only the invisible protections. This is not parity: rate limiting and request
  limits stay on.

### 1.3 Where the code goes

* **`crates/rf-security`** (new, wave 4; may depend on everything up to rf-admin and rf-rest): `config`, `clientip`,
  `ratelimit`, `login_guard`, `twofactor/{totp,recovery,webauthn}`, `sessions`, `app_passwords`, `enumeration`,
  `xmlrpc_guard`, `headers`, `csp`, `audit`, `waf`, `integrity`, `privacy`, `admin/{settings,activity,profile}`.
  It registers through hooks only. The rate limiter core has no `Ctx` dependency, so the HTTP layer can call it.
* **`crates/rustfolio`**: `http_server.rs` (limits, timeouts, admission, client IP, static hardening, pre-dispatch
  lockout check), new `sandbox.rs`, `cli.rs` (subcommands), `update.rs`, and an admin listener for metrics.
* **`crates/rf-core`**: the `http.rs` parse fixes (F1/F2), `http_api.rs` SSRF fixes (F7), `security.rs` config, and a
  CSP nonce helper.

---

## 2. Findings with evidence (current state)

### F1 — Stack overflow kills the process (critical, pre-auth)

`rf_core::http::parse_str` (`crates/rf-core/src/http.rs:239`) builds arbitrarily deep `Value` trees with
`insert_php_key` (`:254`, iterative). `normalize_lists` (`:322`) then recurses once per level, and so do
`serde_json::Value`'s `Drop` and later clones. This runs on a **tokio worker thread**
(`http_server.rs:107/112/157`, before `spawn_blocking`), with a 2 MiB stack. A Rust stack overflow is not a panic: it
aborts the process, and `catch_unwind` in `dispatch.rs:105` cannot help.

```
GET /?a%5Bx%5D%5Bx%5D...=1   depth 1,500 (10.5 KB) → 200
                             depth 2,500 (17.5 KB) → connection reset; log: "thread 'tokio-rt-worker' has
                             overflowed its stack / fatal runtime error: stack overflow, aborting"
PHP WordPress, depth 5,000   → 200 (PHP discards variables deeper than max_input_nesting_level = 64)
```

The same applies to urlencoded and multipart POST bodies, and probably to cookies (PHP parses `a[b]` cookie names
too). XML-RPC (20,000-deep arrays) and REST JSON (serde_json's recursion limit of 128) survived.

**Fix (parity-neutral, makes parity better):** emulate PHP exactly.

* `max_input_nesting_level` = 64: a variable whose key nests deeper is dropped entirely (`php_register_variable_ex`).
* `max_input_vars` = 1000: stop after 1000 variables per source (GET, POST, COOKIE), with a `tracing::warn!` like
  PHP's warning.
* `normalize_lists` becomes iterative, or is bounded by the guaranteed depth of 64.
* Expose both limits as `RUSTFOLIO_MAX_INPUT_NESTING_LEVEL` / `RUSTFOLIO_MAX_INPUT_VARS` (php.ini names in Site
  Health).
* Add `cargo fuzz` targets for `parse_str`, `parse_cookies`, multipart and the IXR parser. Effort **S**.

### F2 — Quadratic `[]` append (high, pre-auth CPU DoS)

`insert_php_key` (`http.rs:281-285`) computes the next index of an object container by scanning and parsing **every
key** on each append: `m.keys().filter_map(parse).max()`.

| `a[]=1` × n (POST wp-login.php) | RustFolio | PHP |
|---:|---:|---:|
| 10,000 (60 KB) | 0.19 s | 0.03 s |
| 20,000 (120 KB) | 0.75 s | 0.03 s |
| 40,000 (240 KB) | 3.28 s | (1000-var limit) |

Extrapolated: an 8 MB body is about 1.4 M appends, roughly an hour of CPU in a single request.

**Fix:** keep a `next_index` per container (PHP's `nNextFreeElement`) in a side map during parsing, plus the
`max_input_vars` cap from F1. Parity-neutral. Effort **S**.

### F3 — Unbounded request bodies (high, pre-auth memory DoS)

`MAX_BODY = 256 MiB` (`http_server.rs:17`), and `to_bytes` reads the whole body for **every** non-static request,
before routing or authentication (`:71`). The body is then copied several times: `parse_str` owns a decoded copy,
the multipart path clones it (`:114`), and `r.body = bytes.to_vec()` makes another (`:123`).

```
4 × 200 MB POST /wp-login.php (unauthenticated, in parallel)
VmRSS before 40 MB → VmHWM 2,980 MB → VmRSS after 472 MB (memory not returned to the OS)
```

PHP's php.ini-production has `post_max_size = 8M`. Above it, PHP **discards** the body (`$_POST` empty, a warning)
and runs the script anyway, and Apache's `LimitRequestBody` caps the request.

**Fix (parity-neutral):**

* `post_max_size` (default 8 MiB) applies to every route. In parity mode an oversized body is drained and dropped
  (`$_POST`/`$_FILES` empty, like PHP). In other modes the answer is **413** before reading further. A
  `Content-Length` above the limit is rejected before the first byte.
* A larger `upload_max_filesize` (default 64 MiB, configurable) applies only to upload routes:
  `wp-admin/async-upload.php`, `media-new.php`, `update.php?action=upload-*`, `admin.php?import=`, REST
  `POST /wp/v2/media`, and XML-RPC `metaWeblog.newMediaObject`. Large multipart files are **streamed to a temp file**
  (multer already streams) instead of `Vec<u8>`.
* rf-media's `UploadLimits` registry (`rf-media/src/upload.rs:46`) becomes the single source, so
  `wp_max_upload_size()` and the HTTP layer agree.
* Stop the `bytes.to_vec()` duplication (make `Request.body` a `Bytes`).

Effort **S–M**.

### F4 — No timeouts, no admission control (high)

`axum::serve(...)` (`main.rs:44`) runs with hyper defaults and no header-read timer. A raw socket that sent
`GET /wp-login.php HTTP/1.1\r\nHost: x\r\n` and stopped was **still open after 47.6 s**. Dynamic requests go to
`spawn_blocking` (`http_server.rs:126`), whose pool grows to 512 threads. The bench already measured 5–9 MiB per
worker and pool exhaustion at c=64 (bench SUMMARY; post-integration TODO "Performance" items 4–5).

**Fix:**

* Build the server with `hyper_util` and a `TokioTimer`: `header_read_timeout` 20 s, the
  `mod_reqtimeout`-equivalent body minimum rate (500 B/s after 20 s), and HTTP/2 keep-alive and max-streams limits.
* Set a global connection cap and a per-IP connection cap (default 64).
* Put a `tokio::sync::Semaphore` in front of `spawn_blocking`: permits = 2 × DB pool size; queue wait timeout 10 s,
  then **503 + `Retry-After`**.
* Add a per-IP cap on concurrent dynamic requests (default 16).

These change nothing under normal load. They are parity-neutral, because difftest never reaches the limits. Effort
**S–M**. Coordinate the pool and thread sizes with the performance roadmap.

### F5 — Spoofable `X-Forwarded-Proto` (medium; also a parity bug)

`http_server.rs:102` sets `r.https` from `x-forwarded-proto` for **any** peer. `is_ssl()` is simply `ctx.req.https`
(`rf-core/src/links.rs:11`).

```
curl -H 'X-Forwarded-Proto: https' http://127.0.0.1:18473/wp-login.php   → action="https://127.0.0.1:18473/wp-login.php"
same against PHP WordPress                                               → action="http://127.0.0.1:8081/wp-login.php"
```

Consequences: output differs from PHP. A caching reverse proxy can be poisoned with https URLs on an http-only site.
Auth cookies get the secure scheme and the `Secure` flag on a plain-http connection (the browser then drops them).

**Fix:** honour forwarding headers only from `trusted_proxies` (section 4.2). The default is an empty list, which
matches PHP exactly. Effort **S**.

### F6 — Static file server gaps (medium)

`static_path` (`http_server.rs:183-218`) is a good base: it refuses dotfiles, `..`, `.php`, `.sql`, `.log`, `.ini`
and `.sh`, and only serves `wp-admin`, `wp-includes` and `wp-content`. A scratch web root (core symlinked) showed:

| request | RustFolio | Apache (`AllowOverride All`, as in `bench/templates/httpd.conf.tmpl:57`) |
|---|---|---|
| `uploads/protected/backup.sql.gz` with `protected/.htaccess` = `Require all denied` | **200** (content served) | 403 |
| `uploads/protected/export.csv` (same dir) | **200** | 403 |
| `uploads/2026/link.txt` → symlink to `/etc/hostname` | **200** (host name leaked) | 200 with `FollowSymLinks`, 403 with `SymLinksIfOwnerMatch` |
| `uploads/2026/wp-config.php.bak` | **200** | 200 |
| `uploads/2026/x.html` / `x.svg` with `<script>` | 200 `text/html` / `image/svg+xml`, inline, no `nosniff`, no CSP | same |

Backup and security plugins (UpdraftPlus, Duplicator, WooCommerce logs, Gravity Forms uploads, WP Activity Log
exports) rely on `.htaccess` deny files to protect what they write under `wp-content`. **A WordPress database moved
to RustFolio exposes those files.** Static responses also send no `X-Content-Type-Options`, and `serve_static` reads
the whole file into memory (`:245`) with no `Range` support, which is a memory and DoS issue for large media.

### F7 — SSRF: redirects not re-validated, DNS resolved twice (medium)

`wp_safe_remote_*` sets `reject_unsafe_urls`. `wp_http_validate_url` (`rf-core/src/http_api.rs:598`) checks the
**first** URL only. `ureq_transport` (`:468-475`) then follows up to 5 redirects internally, and no hook
re-validates them. WordPress registers `WP_Http::validate_redirects` on `requests.before_redirect` whenever
`reject_unsafe_urls` is set, and nothing in rf-core does (`grep validate_redirects` → none).

Reachable unauthenticated through `pingback.ping` (`rf-xmlrpc/src/pingback.rs:171`): a public URL that 302s to
`http://169.254.169.254/…`, `http://127.0.0.1:3306`, etc. Validation also resolves the host with `gethostbyname`
(`:625`), and ureq resolves it again, so DNS rebinding works. A host with a public A record and an `::1` AAAA record
also passes.

**Fix (parity-neutral; WordPress does this):**

* Set ureq `max_redirects(0)` and follow redirects manually: re-run `wp_http_validate_url` on every `Location` when
  `reject_unsafe_urls`, as `validate_redirects` does.
* Add a custom `ureq` resolver that connects to the **already validated IP** (pinning) and validates IPv6 ranges too
  (`::1`, `fc00::/7`, `fe80::/10`, `::ffff:0:0/96` mapped private ranges).

Effort **S**.

### F8 — User enumeration (parity with WordPress)

Confirmed identical on both sides:

* `POST wp-login.php log=admin&pwd=x` → "The password you entered for the username **admin** is incorrect".
* `log=nosuchuser` → "The username nosuchuser is not registered on this site".
* `?action=lostpassword` → "There is no account with that username or email address".
* `/?author=1` → 301 `/author/admin/`: the nicename, which defaults to the login.
* `/?rest_route=/wp/v2/users` lists every author with `slug`.
* `/oembed/1.0/embed` returns `author_name`/`author_url`.
* The users sitemap lists the same author URLs.
* `body_class` / `comment_class` (`author-admin`, `comment-author-admin`) contain the nicename.
* Timing: a wrong password for an existing user took 66–88 ms in RustFolio and 72–168 ms in PHP; an unknown user took
  21–49 ms and 20–26 ms. That is a gap of about 45 ms (bcrypt only runs for existing users).

### F9 — Login brute force and CPU exhaustion

Measured with oha against wp-login.php, `-n 200 -c 8`. CPU is taken from `/proc/<pid>/stat`, so it holds even on the
loaded machine.

| attempt | RustFolio req/s | CPU ms / attempt |
|---|---:|---:|
| existing user, wrong password (bcrypt `$wp$2y$10$`) | 116 | **64** |
| unknown user | 659 | 9 |

About 220 failed logins per second saturate all 14 cores, which is a login DoS on top of password guessing. Nothing
throttles wp-login.php, REST Basic auth or XML-RPC. XML-RPC `system.multicall` amplification **is** already
neutralised: the `auth_failed` port (`rf-xmlrpc/src/server.rs:350`) makes 500 guesses in one request cost one
bcrypt. Both sides answered 500 × `faultCode 403` (RustFolio 0.10 s, PHP 0.15 s). Without limits,
`retrieve_password()` can also mail-bomb any user: every lost-password POST sends an email.

### F10 — Secrets on disk

* `rf-install/src/setup_config.rs:725` chmods the generated wp-config.php to **0666**, a faithful port of
  WordPress' `chmod( $path_to_wp_config, 0666 )`. That makes the DB password and salts world-writable.
* The mail fallback log is `wp-content/rustfolio-mail.log` by default (`rf-login/src/mail.rs:564-572`). The dev copy is
  0644, 25 KB, and contains a password-reset link. RustFolio's own static server refuses `.log`, but an nginx/Apache
  front that serves `wp-content` statically (the common deployment) would expose it.
* `Config::parse_wp_config` (`rf-core/src/config.rs:36-66`) is a regex scan. It also matches `define()`s inside
  `/* … */` blocks, and it does not support `getenv()` / `getenv_docker()` (the official Docker image's wp-config).
  Those installs get default credentials instead of the intended ones.

### F11 — Installer takeover window

With no wp-config.php, `boot_any` serves rf-install's setup-config.php to anyone (`main.rs`, `dispatch_no_config`).
This is a known WordPress problem: bots scan for `/wp-admin/setup-config.php` and point fresh installs at their own
database. The same applies to `install.php` while the DB is empty.

### F12 — External requests (privacy)

* Front end: the emoji module and settings point at `https://s.w.org/images/core/emoji/17.0.2/` (fetched only on
  browsers without emoji support).
* Avatars come from `secure.gravatar.com` (front comments and every admin page). They send a hash of the commenter's
  or user's email and the visitor's IP to a third party.
* The dashboard "Events and News" widget sends the admin's anonymised IP to api.wordpress.org
  (`rf-admin/src/dashboard.rs:753-763`).
* Site Health contacts `core/serve-happy` and `core/checksums` (`rf-admin-site/src/site_health.rs:338,1631`).
* Positive: no outbound connection was observed while loading the dashboard (`ss -tnp` sampling for 6 s), and the
  default theme "RustFolio One" bundles its fonts.

### F13 — CSP feasibility (measured on PHP WordPress 7.1.5; RustFolio is byte-identical where ported)

| page | `<script>` | inline exec | inline data (JSON, importmap, speculationrules, templates) | inline KB | `on*=` handlers | `style=""` |
|---|---:|---:|---:|---:|---:|---:|
| `/` (TT5 front) | 6 | 1 (emoji module) | 2 (+ `wp-emoji-settings`) | 3 | 0 | 9 |
| `/wp-login.php` | 16 | 7 | 0 | <1 | 0 | 0 |
| `/wp-admin/` | 118 | 34 | 6 | 19 | 2 | 9 |
| `/wp-admin/post-new.php` (block editor) | 161 | 40 | 26 | 620 | 4 | 33 |
| `/wp-admin/site-editor.php` | 147 | 33 | 27 | 649 | 1 | 78 |
| `/wp-admin/upload.php` | 131 | 29 | 27 | 78 | 1 | 9 |
| `/wp-admin/customize.php` | 116 | 16 | 66 | 167 | 0 | 22 |
| `/wp-admin/options-general.php` | 132 | 29 | 27 | 80 | 1 | 9 |

The handlers are a small, fixed set: `onclick="window.commentReply && commentReply.open('1','1');"` and
`onsubmit="return false;"`. `new Function` appears in `underscore.min.js` (`_.template`, used by `wp.template` in
wp-util for the media modal, customizer and themes screen) and `colorpicker.min.js`. The editor's
`dist/script-modules/vips/worker.min.js` needs `'wasm-unsafe-eval'` and a worker source. The Rust code base has **145
literal `<script` strings in 57 files** (admin screens echo them as WordPress' PHP templates do). rf-assets already
runs WordPress' `wp_script_attributes` / `wp_inline_script_attributes` / `script_loader_tag` filters
(`rf-assets/src/tags.rs:266,288`, `scripts.rs:767`), which are the natural nonce injection points.

---

## 3. What already exists (reuse, don't rebuild)

* WordPress' hook surface is fully ported, so the audit log and guards attach to existing hooks: `wp_login`,
  `wp_logout`, `wp_login_failed`, `authenticate`, `set_user_role`, `user_register`, `delete_user`, `profile_update`,
  `after_password_reset`, `updated_option`, `activated_plugin`, `switch_theme`, `transition_post_status`,
  `deleted_post`, `wp_set_password`, `application_password_did_authenticate`, `wp_create_application_password`,
  `wp_delete_application_password`, `retrieve_password_key` (verified by grep across rf-auth, rf-models, rf-core,
  rf-theme and rf-admin-site).
* `send_frame_options_header` / `wp_admin_headers` (`rf-core/src/http_api.rs:846-856`): X-Frame-Options, CSP
  `frame-ancestors`, Referrer-Policy on admin and login.
* Session tokens store `ip`, `ua`, `login` and `expiration` (`rf-auth/src/sessions.rs:207-240`), which is the data the
  session-management UI needs.
* `DISALLOW_FILE_EDIT` / `DISALLOW_FILE_MODS` are mapped in `map_meta_cap` (`rf-models/src/capabilities.rs:50,305`).
* Application passwords use the WP 6.8+ format and are available only on https or local environments.
* XML-RPC `auth_failed` (multicall brute force) and `wp_maybe_disable_xmlrpc_pingback_for_environment` are ported.
* RustFolio is one long-lived process. Rate-limit counters, lockouts, CSP nonces and audit buffers can live **in
  memory**, with no transient or DB round trips. PHP security plugins have to store all of that in the options table.

---

## 4. Feature designs

Each feature lists its default (Standard profile), parity behaviour, UX, implementation, impact, risk and effort
(S ≤ 3 days, M ≤ 2 weeks, L > 2 weeks).

### 4.1 Request robustness (F1–F4)

Covered above. **Default:** always on. **Parity:** on (PHP and Apache behave this way). **Impact:** removes every
measured pre-auth crash and DoS. **Effort:** S–M in total. **Ranked #1–#2.**

### 4.2 Client IP and trusted proxies

* **Config:**
  * `RUSTFOLIO_TRUSTED_PROXIES` = list of CIDRs or presets (`cloudflare`, `loopback`, `private`). Cloudflare ranges are
    shipped in the binary and refreshed with each release, with no runtime fetch.
  * `RUSTFOLIO_CLIENT_IP_HEADER` = `x-forwarded-for` (default) | `forwarded` | `cf-connecting-ip` | `x-real-ip`.
* **Algorithm:** only if the socket peer is trusted, walk `X-Forwarded-For` from the right and take the first address
  that is not a trusted proxy. RFC 7239 `Forwarded` is parsed the same way. `X-Forwarded-Proto` / `X-Forwarded-Host`
  are honoured only from trusted peers, which fixes F5. The result goes into `Request.remote_addr` (so
  `$_SERVER['REMOTE_ADDR']` semantics, comments' `comment_author_IP`, session `ip` and the rate limiter all agree) and
  `Request.https`. The raw peer address is kept in `Request.peer_addr` for the audit log.
* **IPv6:** rate-limit keys use the /64 prefix. Addresses are normalised; IPv4-mapped IPv6 becomes IPv4.
* **UX:** Settings → Security → "Reverse proxy". It shows the detected peer and the headers of the current request,
  and offers a one-click "I'm behind Cloudflare / nginx on this machine" button.
* **Parity:** an empty list is exactly PHP's behaviour, so it is parity-safe. **Effort:** S. **Impact:** a
  prerequisite for every per-IP feature. Without it, behind a proxy everyone is one IP and the rate limiter locks out
  the whole site.

### 4.3 Login brute-force protection

**Goal:** make online password guessing infeasible and keep login from being a CPU DoS, without letting an attacker
lock the real admin out.

* **Where failures are recorded:** `wp_login_failed` (wp-login.php, XML-RPC, REST Basic),
  `application_password_failed_authentication`, 2FA code failures (4.4) and lost-password requests.
* **Enforcement:**
  1. A **pre-dispatch check** in `http_server.rs` for `POST wp-login.php`, `POST xmlrpc.php`, and requests with
     `Authorization: Basic`. A locked IP gets **429** before bcrypt or a DB round trip. The body is a minimal page
     styled like WordPress (`wp_die` look), with `Retry-After`.
  2. An `authenticate` filter at priority 1 for the username-level checks.
* **Policy:** defaults, all configurable.
  * Per IP (/64 for v6): 5 failures in 15 min → lockout 1 min, doubling each time (exponential backoff), capped at
    24 h. Counters decay after 24 h without failures.
  * Per username, from **unrecognised devices only**: 10 failures per hour → the username is locked for new devices
    for 15 min, doubling. Recognised devices still log in. A recognised device is one that carries a signed
    `rf_known_device` cookie (HMAC with the `auth` salt, user id and expiry), set after a successful login (and 2FA)
    on that browser. This is OWASP's device-cookie pattern, and it is what prevents attackers from locking the admin
    out.
  * Global "under attack" mode: more than 200 failures per minute site-wide → new-device logins for privileged roles
    need a second factor (email link, if 2FA is not enrolled) until the rate falls. Off in Compat.
  * Lost password: 3 emails per user per hour and 10 requests per IP per hour. The response is always the generic
    "check your email" page (4.7).
* **Timing equalisation:** for an unknown user, verify the password against a fixed dummy hash of the same algorithm
  and cost, so unknown and known users cost the same. This is not observable in the HTML, so it is parity-neutral,
  but it is on only outside parity because it costs CPU. It is cheap once the limiter caps attempts.
* **Storage:** an in-process sharded map (`parking_lot::Mutex<HashMap>` × 64 shards) with an LRU cap of 100k keys
  (about 10 MB). It is optionally persisted to `{prefix}rf_security_state` for multi-instance deployments
  (`RUSTFOLIO_SECURITY_STATE=memory|db`). Restarting clears memory state; this is documented.
* **Allowlist:** CIDRs in settings plus `RUSTFOLIO_LOGIN_ALLOWLIST`. Loopback and the admin listener are always
  allowed.
* **UX:**
  * The login error becomes "Too many failed login attempts. Please try again in 4 minutes."
  * Settings → Security → "Login protection": thresholds and allowlist, plus a table of current lockouts with an
    **Unlock** button.
  * Dashboard widget "Security": failed logins in the last 24 h, active lockouts and 2FA coverage.
  * CLI: `rustfolio security unlock --ip 1.2.3.4 | --user admin` (recovery without a working admin session).
* **Parity:** off. **Effort:** M. **Impact:** very high. This is the number one WordPress security-plugin feature, and
  it also removes the 64 ms-per-attempt CPU DoS (F9). **Risk:** shared NAT (offices) → mitigated by device cookies
  and per-username logic.

### 4.4 Two-factor authentication (TOTP, recovery codes, passkeys)

**Compatibility choice:** use the usermeta schema of the canonical **Two Factor** plugin (WordPress.org
`two-factor`): `_two_factor_enabled_providers`, `_two_factor_provider`, `_two_factor_totp_key`, and backup codes
hashed with `wp_hash_password`. Verify the exact keys against the plugin source before implementing. Users who had 2FA
on PHP WordPress keep it after migrating, and the site can move back. An optional `RUSTFOLIO_DATA_KEY` encrypts the
TOTP secret at rest (AES-256-GCM, separate meta key `_rf_totp_key_enc`). That gives up two-way compatibility and is
documented as such.

* **TOTP** (RFC 6238, SHA-1, 6 digits, 30 s, ±1 step). It needs only `hmac` + `sha1`, which are already workspace
  dependencies, and about 80 lines. Replay protection: store the last accepted time step per user. The QR code is
  rendered **server-side as SVG**, with no external QR service (some plugins call Google Charts). That needs the small
  pure-Rust `qrcode` crate, or a 300-line encoder.
* **Recovery codes:** 10 single-use codes of 10 characters, hashed. They are shown once with
  "Download / Print / Copy" buttons. A notice appears when 2 or fewer remain.
* **Passkeys / WebAuthn**, phase 2:
  * Registration on profile.php and authentication as a second factor. Passwordless "Sign in with a passkey" on
    wp-login.php uses conditional mediation (`autocomplete="username webauthn"`).
  * Verification needs ES256 (`p256`), EdDSA (`ed25519-dalek`), RS256 (`rsa`, for Windows Hello) and CBOR
    (`ciborium`). `webauthn-rs` pulls in OpenSSL, which conflicts with the rustls/ring-only stack. Evaluate a pure-Rust
    RP crate or write about 800 lines in-house.
  * Credentials are stored in usermeta `_rf_webauthn_credentials` (id, public key, sign count, name, created,
    last_used).
  * A small `wp-includes/js/rustfolio/webauthn.js` asset goes through rf-assets.
* **Login flow** (wp-login.php, rf-login):
  * After the password is accepted and **before** `wp_set_auth_cookie`, if the user has 2FA, show an interstitial
    `wp-login.php?action=rf_2fa` instead of setting cookies. It renders with `login_header()` so themes and plugins'
    `login_enqueue_scripts` still apply.
  * Its form carries a short-lived **login token**: 32 random bytes, stored hashed in usermeta with a 10-minute
    expiry, bound to the user and to `redirect_to` / `rememberme`.
  * Each token allows 5 code attempts, then the user must log in again. Failures feed the limiter.
  * On success, the normal `wp_set_auth_cookie` and `wp_login` run, so plugins' hooks see a normal login. The session
    token records `2fa: provider`.
* **API access:** when a user has 2FA, account-password auth over XML-RPC and REST Basic is refused
  (`authenticate` @ 9999 with `application_password_is_api_request`), and **application passwords** must be used. The
  Two Factor plugin does the same.
* **Policy:** Settings → Security → "Two-factor":
  * Default: **optional for everyone, recommended for administrators**. An admin notice nags administrators without
    2FA.
  * Strict profile: required for `administrator` / `editor`, with a 7-day grace period, after which login goes
    straight to enrollment.
  * Notification emails on enabling or disabling 2FA and on recovery-code use.
* **Recovery:** a user with `edit_users` can reset another user's 2FA (audited). CLI:
  `rustfolio user reset-2fa <login>`.
* **Profile UX** (profile.php / user-edit.php, section "Two-Factor Authentication"): an "Authenticator app" row
  (Set up → QR + confirm code → recovery codes), a "Passkeys" list (Add / Rename / Remove, last used), "Recovery
  codes: 8 left · Regenerate", and an `is_enabled` state that admins can see on users.php as a column.
* **Parity:** off, so no extra profile sections or login steps are added. **Effort:** M for TOTP and recovery codes;
  L for passkeys. **Impact:** very high. Stolen and reused passwords are the most common WordPress account takeover.

### 4.5 Session management

* **profile.php "Sessions" section:** replaces WordPress' single "Log Out Everywhere Else" button with a list. Each
  row shows device and browser (parsed from `ua`), IP (with optional reverse-DNS or GeoIP off by default, so no
  external calls), signed-in time, last activity, 2FA used, "This device", and a **Revoke** button per row. WordPress
  stores sessions keyed by `hash(token)`. The UI addresses them by that verifier and never exposes tokens.
* **Idle timeout** (default: off in Compat, 12 h for privileged roles in Standard, configurable per role):
  * Each session gets a `last_seen` key, an extra key inside the WordPress-format `session_tokens` meta. PHP ignores
    unknown keys, so this stays compatible.
  * Requests update an in-memory map. It is flushed to usermeta at most once every 5 minutes per session, to avoid
    write amplification on every request.
  * `wp_validate_auth_cookie` rejects a session idle longer than the timeout, using the existing `auth_cookie_*`
    hooks.
* **Absolute lifetime:** `auth_cookie_expiration` defaults stay (2 days, or 14 with "remember me"). Strict profile:
  "remember me" is capped at 7 days for administrators.
* **Re-authentication for sensitive actions** ("sudo mode"): changing email or password, creating application
  passwords, managing users or roles, Security settings, backup download. Recent authentication (default 15 min, by
  password or 2FA) is required, through an interstitial modelled on wp-login's `reauth=1`.
* **Cookies:** add `SameSite=Lax` to the auth and logged-in cookies (WordPress sets none) in non-parity mode. This
  stops cross-site POSTs carrying auth even where a nonce check is missing. Keep `HttpOnly`/`Secure` as now
  (`rf-core/src/app.rs:534-559`). Add the `__Host-` prefix only as an opt-in, because it renames cookies and breaks
  existing sessions and plugins that read `LOGGED_IN_COOKIE`.
* **Events:** login, logout, revoke and expiry go to the audit log.
* **Effort:** S–M. **Parity:** off.

### 4.6 Application password hardening

WordPress' application passwords never expire, have full user scope, work on REST and XML-RPC, and their "last used"
is updated once a day. The additions are stored as **extra keys in the same `_application_passwords` items**.
WordPress' `update_application_password` preserves unknown keys, so this stays compatible.

* `rf_expires` (date; the UI offers "never / 30 / 90 / 365 days", default 365 days for new passwords in Standard).
* `rf_scope`: `full` (default) | `read` (only safe methods: GET/HEAD/OPTIONS in REST, `*.get*` XML-RPC methods) |
  `rest` | `xmlrpc`.
* `rf_ips`: optional CIDR allowlist.
* Enforcement uses `wp_authenticate_application_password_errors`, already ported as a filter
  (`rf-auth/src/authenticate.rs:350-370`). Scope is checked in `rest_pre_dispatch` and in the XML-RPC method dispatch.
* An email to the user when an application password is created, and when one is first used from a new IP. Every
  use is audited (deduplicated per IP per hour). A failure-limit bucket applies per user.
* Administrators can restrict application passwords to roles, through the `wp_is_application_passwords_available_for_user`
  filter that WordPress already provides.
* **Effort:** S–M. **Parity:** off. **Impact:** medium. Application passwords are the credential that headless,
  mobile and n8n/Zapier integrations use.

### 4.7 User enumeration protection

All of these are off in parity mode and on in Standard unless noted:

| vector | hardened behaviour |
|---|---|
| Login error messages | Generic: "**Error:** The username or password you entered is incorrect." (the `login_errors` path, `rf-login/src/login.rs:239`). The username field is still pre-filled (harmless; WordPress UX). |
| Lost password | Always redirect to `checkemail=confirm` (the same response whether or not the account exists); rate-limited (4.3). |
| Timing | Dummy hash verification (4.3). |
| `?author=N` (numeric) for visitors | 404 instead of the canonical 301 to `/author/<nicename>/`. Logged-in users keep the redirect. |
| REST `/wp/v2/users` | Anonymous: only users who have published posts in a `show_in_rest` post type, which is already WordPress' rule, **minus** the `slug` field and `?search=`/`?slug=` lookups. Strict: 401 for anyone without `list_users`. A "Headless site" toggle restores WordPress behaviour for `_embed=author`. |
| oEmbed `author_name/author_url` | Keep `author_name` (display name) and drop `author_url`, so the nicename is not leaked. |
| Users sitemap | Off unless enabled (`wp_sitemaps_add_provider` filter returns false for `users`). |
| Nicename = login | New users get `user_nicename` = sanitized **display name** (or `user-<random6>` if that collides), never the login. A Tools page offers "Decouple author slugs from logins" for existing users. That changes author URLs, so it adds 301 redirects from old slugs (stored in usermeta `_rf_old_nicename`). Opt-in, because it changes URLs. |
| `body_class` / `comment_class` `author-<nicename>` | Unchanged; fixed by decoupling nicenames. |

**Effort:** S (except the nicename tool: M). **Impact:** medium. It does not stop attacks, but it removes the first
step of every credential-stuffing script. Combined with 4.3, a guessed username no longer helps.

### 4.8 XML-RPC controls

Jetpack is the main legitimate XML-RPC user, and it is a PHP plugin that cannot run on RustFolio. The official
mobile apps use REST with application passwords. What remains are desktop blog editors (MarsEdit, Open Live Writer)
and pingbacks. Modes (`RUSTFOLIO_XMLRPC`):

* `on`: WordPress behaviour (parity).
* `restricted` (**Standard default**):
  * `system.multicall` disabled (fault 405).
  * `pingback.ping` disabled: not offered in `system.listMethods`, and the `X-Pingback` header and the `pingback` link
    in `<head>` removed.
  * Authenticated methods accept **application passwords only**, so the account password cannot be guessed here.
    This uses the WordPress filter `xmlrpc_login_error` / the `authenticate` priority.
  * Per-IP rate limit of 30 calls/min.
* `off` (Strict): `xmlrpc.php` answers **403** with an XML-RPC fault body, and the RSD `<link rel="EditURI">` is
  removed.

UI: Settings → Security → "XML-RPC" radio buttons with an explanation of who needs it. Outgoing pingbacks (sending
pings when publishing) are a separate checkbox (default on), because they are the site's own behaviour. **Effort:** S.

### 4.9 Security headers and CSP

**Baseline headers** (non-parity, Standard). Every header goes through a `rustfolio_security_headers` filter, so
plugins can adjust them.

| header | scope | value | notes |
|---|---|---|---|
| `X-Content-Type-Options` | all dynamic + static | `nosniff` | WordPress only sends it on REST, die pages and async-upload. Static files today: none. |
| `Referrer-Policy` | all | `strict-origin-when-cross-origin` | already on admin/login (`http_api.rs:853`); add to front. |
| `X-Frame-Options` + CSP `frame-ancestors 'self'` | admin, login (existing), front **except** `/embed/` and `?embed=true` | | oEmbed iframes must stay frameable cross-origin. Front framing protection is a checkbox (default on). |
| `Strict-Transport-Security` | only when `home` and `siteurl` are https **and** the request arrived over https (trusted, 4.2) | `max-age=31536000` | `includeSubDomains` / `preload` opt-in, with a warning that it is sticky. |
| `Permissions-Policy` | all | `camera=(), microphone=(), geolocation=(), payment=(), usb=(), browsing-topics=()` | Never restrict `fullscreen`, `autoplay`, `encrypted-media` or `picture-in-picture`: embeds (YouTube, Vimeo) need them, and a top-level policy limits iframes. |
| `Cross-Origin-Opener-Policy` | admin, login | `same-origin` | Post preview tabs are same-origin, so they keep working. |
| `Cross-Origin-Resource-Policy` | admin and login HTML only | `same-origin` | **Not** on uploads: images are hot-linked and used by feed readers. |
| `X-Pingback`, generator `<meta>` | | removed when pingbacks are off / "hide version" is on | version hiding is low value; default on in Strict only. |

**CSP plan.** The F13 measurements make a phased approach necessary:

1. **Phase A, enforce everywhere (Standard):** `object-src 'none'; base-uri 'self'` added to the existing
   `frame-ancestors`. This is zero-risk and blocks `<base>` hijacking and plugin-object attacks. **S.**
2. **Phase B, nonce plumbing:**
   * `rf_core::csp::nonce(ctx)` returns a 128-bit per-response random value, base64.
   * rf-assets adds `nonce` in its own tag builders (`tags.rs:266/288`), the same place WordPress' attribute filters
     apply. That covers the importmap, `speculationrules`, script modules, the emoji module and every enqueued or
     inline script.
   * The 145 literal `<script` sites move to a helper `script_open(ctx, attrs)`, with a CI grep test that fails on new
     bare literals.
   * **Never** add nonces by post-processing the output buffer: that would bless injected scripts.
   * Full-page caches (performance roadmap) must re-stamp the nonce on a cache hit, or serve the page with a
     hash-based policy. **M–L.**
3. **Phase C, enforce on wp-login.php (Standard):**
   `script-src 'nonce-…' 'strict-dynamic'; style-src 'self' 'unsafe-inline'`. All 7 inline scripts are RustFolio's,
   with no handlers. Plugins hooking `login_enqueue_scripts` go through rf-assets, so they get nonces. **S once B
   exists.**
4. **Phase D, wp-admin:** `script-src 'nonce-…' 'strict-dynamic' 'unsafe-eval' 'wasm-unsafe-eval' 'unsafe-hashes'
   'sha256-<onclick>' 'sha256-<onsubmit>'; worker-src 'self' blob:`.
   * `'unsafe-eval'` is unavoidable while `wp.template` uses `_.template`. A CSP-safe precompiled `wp.template` (an
     L-sized project) would remove it.
   * The handlers stay byte-identical by using `'unsafe-hashes'` with their hashes instead of rewriting markup.
   * Rollout: **Report-Only by default** in Standard, enforced in Strict. Reports go to
     `/wp-json/rustfolio/v1/csp-report` (rate-limited) → audit log → "CSP violations" tab, which tells users which
     plugin or snippet would break.
5. **Phase E, front end:** core output is fully nonce-able. **User content is not**: Custom HTML blocks by
   `unfiltered_html` users, and embeds with inline `<script>` such as the Twitter widget, would break under
   `strict-dynamic`. Front: **Report-Only by default**, enforce opt-in. An optional "trust scripts in content by
   authors with `unfiltered_html`" mode adds nonces to those scripts when rendering (WordPress' own trust model). This
   is opt-in and documented as weakening.

**Styles:** `style-src 'self' 'unsafe-inline'` permanently. Block supports emit `style=""` attributes (9–78 per page)
and inline `<style>` (up to 24 per page). Hashing them is impractical, and style injection is low risk once scripts
are locked.

**Effort:** A S, B M–L, C S, D M, E M. **Impact:** high for admin XSS (an XSS in a plugin's admin screen leads to
admin takeover). **Parity:** off (headers only; phase B nonces change markup, so they are also off in parity).

### 4.10 Static file hardening (F6)

All in `http_server.rs::static_path` / `serve_static`:

1. **Deny files:**
   * Honour `.htaccess` deny rules: for every directory from the file up to `wp-content`, if a `.htaccess` contains
     `Deny from all` / `Require all denied` (optionally inside `<Files>` / `<FilesMatch>` blocks, parsed with a small
     matcher), answer 403. Results are cached per directory with an mtime check. Only explicit deny rules count.
   * **Parity-neutral** (Apache behaviour).
2. **Symlink containment:** canonicalise the path and require it to lie under one of the canonicalised allowed roots
   (`web_root/wp-admin`, `wp-includes`, `content_dir`, `uploads` basedir, plus symlinked roots configured at boot,
   since deployments often symlink `uploads`). Otherwise 404. Default on.
3. **Sensitive patterns, 404:** `*.bak`, `*.old`, `*.orig`, `*.swp`, `*~`, `*.sql*`, `*.tar*`, `*.zip` and `*.gz`
   outside `uploads/<yyyy>/<mm>`, `*.wpress`, `*.dist`, `composer.*`, `package*.json` outside `wp-includes`,
   `*.md`/`*.txt` under `wp-content/plugins|themes` (readmes leak versions), and the `wp-content/upgrade`,
   `wp-content/backups*` and `updraft` directories. A configurable list. Non-parity (Apache would serve some of
   these).
4. **Active content from uploads:**
   * `text/html`, `image/svg+xml`, `application/xhtml+xml`, `text/xml` and `application/javascript` under `uploads`
     get `Content-Security-Policy: sandbox; default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'` plus
     `nosniff`. HTML can then be viewed but cannot run scripts with the site's origin.
   * Option "Force download of HTML/SVG uploads" sends `Content-Disposition: attachment`.
   * Admins uploading HTML is by WordPress design (`unfiltered_html`). This contains the blast radius of a stolen
     admin account or a malicious editor upload.
5. **`nosniff` on every static response**, plus `Range`/`206` support and streaming from disk (`ReaderStream`) instead
   of `tokio::fs::read`. The memory and range part is parity-neutral; the headers are not.
6. Keep the extension blocklist, and add the PHP mapper extensions Apache would hand to PHP: `phtml`, `php3`–`php8`,
   `phps`, `pht`, `phar`.

**Effort:** S–M. **Impact:** high for migrated sites with backup or log plugins' leftovers.

### 4.11 Outbound HTTP / SSRF (F7) and an egress policy

* F7 fixes: manual redirect validation and DNS pinning. Always on. **S.**
* **Egress policy** (non-parity): `RUSTFOLIO_HTTP_EGRESS = open | privacy (default) | allowlist | off`.
  * `privacy` blocks WordPress.org telemetry and phone-home endpoints that do nothing useful for RustFolio: `core/version-check`,
    `core/browse-happy` (it sends the admin's user agent), `core/serve-happy` (PHP version), `events` (community
    events), plugin and theme update checks for PHP plugins, and `planet.wordpress.org` dashboard news. It allows
    oEmbed providers, pingbacks if enabled, theme or font downloads an admin starts, and SMTP.
  * Implemented as an `http_api` pre-request filter. It produces the same `WP_Error` as `WP_HTTP_BLOCK_EXTERNAL`, so
    screens degrade the way WordPress' do.
* Every outbound request is logged in the audit log (host, initiator, status) at debug level, with a
  "Connections" tab in Site Health.

### 4.12 Audit / activity log

* **Storage:** table `{prefix}rf_audit_log`, created by rf-security's activation and upgrade routine (extra tables
  are invisible to WordPress and dbDelta):
  `(id BIGINT PK, created_gmt DATETIME, user_id BIGINT, ip VARBINARY(16), event VARCHAR(64), object_type VARCHAR(32),
  object_id BIGINT, severity TINYINT, summary VARCHAR(255), data JSON)`, indexed on `created_gmt`,
  `(user_id, created_gmt)` and `(event, created_gmt)`.
* **Writes never block requests:** hooks push records onto a bounded `crossbeam`/std channel, and a background writer
  thread batch-inserts every 1 s or 100 records. On overflow it drops records and keeps a counter, exported as a
  metric.
* **Events (first set):**
  * logins: success, failure, lockout, 2FA success/failure/enrol/reset, logout, session revoke;
  * `user_register`, `delete_user`, `set_user_role`/`add_user_role`, password change and reset, email change;
  * application password created, deleted, used (deduplicated), scope violation;
  * `updated_option` for an allowlist (`siteurl`, `home`, `admin_email`, `users_can_register`, `default_role`,
    `active_plugins`, `template`, `stylesheet`, `permalink_structure`, `rustfolio_security`, `blog_public`), storing
    old and new values; secrets redacted;
  * `activated_plugin`/`deactivated_plugin`, `switch_theme`, theme file edits;
  * `transition_post_status` (publish, unpublish, trash) and `deleted_post`;
  * `export_wp`, privacy exports and erasures;
  * backups (4.21), CSP violations (sampled), WAF blocks (aggregated), integrity alerts.
* **Sinks:** DB (default), plus `RUSTFOLIO_AUDIT_SINK=stdout-json|file:<path>|syslog` for SIEM and journald.
* **Retention:** 90 days (configurable). A daily WP-Cron event purges in chunks.
* **UX:**
  * Tools → **Activity Log**: a `WP_List_Table`-style screen with filters (user, event type, severity, date range,
    IP), search, and CSV/JSON export.
  * A per-user "Recent activity" box on user-edit.php.
  * Dashboard "Security" widget (shared with 4.3).
  * Capability `rf_view_audit_log`, granted to administrators.
* **Privacy:** IPs are anonymised after 30 days (4.19). The log is included in the personal-data exporter and eraser
  (`wp_privacy_personal_data_exporters`).
* **Parity:** off. **Effort:** M. **Impact:** high. It is needed for incident response and it is the second most
  requested security-plugin feature.

### 4.13 WAF-lite (request filtering)

Without PHP, the classic WAF targets (LFI/RFI, PHP object injection, `eval` payloads, uploaded webshells) do not apply.
The remaining value is cheap rejection of scanner noise and defence in depth against SQLi and XSS in ported code.

* **Normalisation** (always on, parity-neutral): reject NUL bytes and overlong or invalid UTF-8 in the path (400), and
  any path containing `..` after decoding (`static_path` already does this for statics).
* **Scanner short-circuit** (non-parity): `*.php` paths under `wp-content/plugins|themes|uploads|upgrade` and well-known
  probe paths (`/.env`, `/.git/`, `/vendor/phpunit`, `/wp-config.php.*`, `/phpmyadmin`, `/xmlrpc.php` when off) get a
  **static 404 without bootstrap**. Today they run the full WordPress bootstrap and front controller: the benchmark's
  `robots.txt` "Missing" route costs 11 SQL statements and 21 DB round trips. Repeated probes (20 x 404 per minute)
  raise the IP's ban score (4.3 buckets), and banned IPs get 403 for 10 minutes.
* **Rules:** a small, low-false-positive set in the OWASP CRS paranoia-level-1 spirit, applied only to query strings
  and form fields of **unauthenticated** requests:
  * SQLi tautologies with `UNION SELECT`, `information_schema`, `sleep(`/`benchmark(`;
  * `<script`/`javascript:` in parameters that are never HTML (`p`, `page_id`, `cat`, `s` excluded since search is
    echoed escaped);
  * oversized parameters (more than 64 KB in a single query parameter).
  * Mode `log` (default for the first release) → `block`.
  * Rules are data (TOML embedded in the binary, overridable by a file).
* **Effort:** M. **Impact:** medium. It cuts bot load more than it adds security, and it pairs with the performance
  roadmap.

### 4.14 File integrity

* **Core assets:** at build time, `build.rs` in `crates/rustfolio` hashes every file of `web/wp-admin`,
  `web/wp-includes` and the bundled themes (SHA-256; 2,021 non-PHP core files, 77 MB) into an embedded manifest
  (about 150 KB).
  * At startup, and every 6 h in a background thread, compare and report **modified**, **missing** and **unknown**
    files, especially `.js`, `.css`, `.html` and `.svg`.
  * Without PHP, the realistic threat is **JavaScript tampering**, such as a card-skimmer injected into
    `wp-includes/js/jquery/jquery.min.js`.
  * Hashing 77 MB took 0.05 s user CPU (3.3 s wall on the loaded machine, I/O bound), so a background run is fine.
* **Stronger option** (`RUSTFOLIO_CORE_ASSETS=embedded`): serve `wp-admin` and `wp-includes` static files from a
  zstd-compressed archive inside the binary (estimated 15–20 MB) or a read-only image. Core files on disk then cannot
  be tampered with, deployments become a single file, and the server can serve precompressed responses (performance).
  `web/` then holds only `wp-content` and the config.
* **Themes and uploads:** baseline hashes of theme directories (recorded on theme activation or install) are re-checked
  daily. New `.js`/`.html`/`.svg` files in `uploads` are reported to the audit log.
* **UX:** Site Health gets a "File integrity" test (good / recommended / critical) listing the files, with "Restore
  original" for core files when embedded copies exist, and an "Accept change" button for theme files.
  CLI: `rustfolio verify`.
* **Parity:** reporting only; no output change. **Effort:** S–M (manifest + check), M (embedded assets).

### 4.15 File editing defaults

In RustFolio, the theme and plugin editors (`rf-admin-site/src/file_editor.rs`) cannot usefully edit PHP: edits to
active PHP files are reverted (`:586-597`). What they **can** do is write `.js`, `.html` and `.svg` into served theme
directories, which is a persistence vector for a hijacked admin account.

**Default:** `DISALLOW_FILE_EDIT` = true unless explicitly defined false. This is implemented in the
`map_meta_cap` check (`rf-models/src/capabilities.rs:305`) as "constant, or security default". **Parity:** WordPress
behaviour (editor enabled). **Effort:** S. A note on the Theme File Editor menu explains how to re-enable it.

### 4.16 Updates: what "update" means for RustFolio

There are no PHP core files to update. A RustFolio release is **the binary plus the matching static `web/` assets**
(or only the binary when 4.14's embedded assets are used). Themes are static data and may still be updated
individually from their source.

* **Release metadata:** a signed JSON manifest (version, minimum DB version, per-target artifact URLs, SHA-256, notes,
  `security: true|false`), signed with **Ed25519 / minisign** (`ed25519-dalek`). The public key is compiled into the
  binary, with rotation through a key list in the manifest that the old key signs.
* **Check:** daily, by a WP-Cron event (or the admin listener). Network access is opt-out (it is security relevant)
  but **minimal**: version and target triple in the user agent; no site URL, no PHP/MySQL stats, no user counts.
  Unlike WordPress' `version-check`. Disabled by `RUSTFOLIO_UPDATE_CHECK=false`, by egress `off`, and in parity
  mode.
* **Apply:** RustFolio should not overwrite its own executable while sandboxed (4.20). Instead:
  1. download into `<state_dir>/updates/`, verify the signature and hash, and unpack assets alongside
     (`web-<version>/`);
  2. the admin clicks "Install update", which writes `<state_dir>/updates/pending` and performs a **graceful
     restart**: the listening socket is passed through systemd socket activation or `SO_REUSEPORT`, the new process
     takes it, and the old one drains;
  3. a small privileged `rustfolio-updater` (systemd `.path` unit or `rustfolio update apply` run by the service
     manager) swaps the symlink `current -> releases/<version>` and keeps N-1 for rollback;
  4. the new binary runs the DB upgrade (`wp_upgrade` equivalent) on boot only when `db_version` needs it, after
     taking a pre-upgrade backup (4.21).
* **Auto-updates:** `RUSTFOLIO_AUTO_UPDATE = security (default) | minor | off`, mirroring WordPress' "minor and
  security updates automatically" default. The UI goes on wp-admin/update-core.php, which today shows WordPress'
  screen ported offline: replace it with the RustFolio release in non-parity mode.
* **Supply chain:** reproducible builds, `cargo-auditable` embedded dependency list, `cargo deny` /
  `cargo audit` in CI, SBOM published with releases.
* **Effort:** L (manifest + check: M). **Impact:** high in the long term. Most hacked WordPress sites run outdated
  code.

### 4.17 Secrets management

* **wp-config.php permissions:** write it with **0640** (or 0600) in setup-config (`setup_config.rs:725`) instead of
  0666. File modes are not observable over HTTP, so this is parity-neutral. Site Health warns when wp-config.php is
  world-readable or writable, or when it sits inside a directory that a front web server serves.
* **More config sources:**
  * Parse `getenv('X') ?: 'default'`, `getenv_docker('X', 'default')` (the official Docker image) and `$_ENV['X']` in
    `define()` values.
  * Support `RUSTFOLIO_CONST_<NAME>` environment overrides and `<NAME>_FILE` (Docker / Kubernetes secrets) for
    `DB_PASSWORD`, salts and SMTP passwords.
  * `RUSTFOLIO_SECRETS_FILE` (TOML, mode 0600 enforced: refuse to start if it is group- or world-readable) overrides
    wp-config.
  * Fix the regex parser to skip `/* */` and `#` comments. **S.**
* **Salt rotation:** Settings → Security → "Log out everyone":
  * If the salts live in DB site options (WordPress' fallback when constants are placeholders), regenerate them there.
  * If they are constants, write new values to `RUSTFOLIO_SECRETS_FILE` when configured, or show copy-paste values
    for wp-config.php, as WordPress' `secret-key` service does but generated locally (`wp_generate_password(64)`, no
    request to api.wordpress.org).
  * CLI: `rustfolio salts rotate [--write-config]`.
  * Effects (verified against `wp_salt` usage): all auth and logged-in cookies and all nonces become invalid.
    Application passwords and password-reset keys use `wp_fast_hash` without salt, so they are unaffected and
    documented as such.
  * Site Health check: salts missing, duplicated, or still the placeholder phrase (this logic is already in
    `rf-auth/src/salt.rs:19-39`).
* **Mail log:** default to `<state_dir>/mail.log` (outside the web root, 0600). Optionally redact reset keys
  (`key=…` → `key=[redacted]`). **S.**
* **DB least privilege:** Site Health checks `SHOW GRANTS` for `SUPER`, `FILE`, `GRANT OPTION` and global `*.*`
  privileges and recommends the minimum (`SELECT, INSERT, UPDATE, DELETE, CREATE, ALTER, INDEX, DROP` on the site DB
  only). It also warns when `DB_HOST` is remote without TLS (the `mysql` crate already has rustls).

### 4.18 Installer protection (F11)

When RustFolio boots with no wp-config.php, or with an empty DB, outside parity mode:

* Print a one-time **setup token** to the log and stdout (`RustFolio setup: http://host/wp-admin/setup-config.php?token=…`)
  and require it in a cookie or query for setup-config.php and install.php. Requests from loopback are exempt.
* Close the installer automatically after 60 minutes (`RUSTFOLIO_INSTALL_WINDOW`).
* **Parity:** off (rf-install's PHP-comparison tests set parity). **Effort:** S. **Impact:** high for new installs on
  public hosts.

### 4.19 Privacy

| feature | default (Standard) | parity |
|---|---|---|
| **Comment IP / UA retention:** store full, then anonymise after 30 days (IPv4 /24, IPv6 /48 via `wp_privacy_anonymize_ip`) by a daily cron, also for `session_tokens` `ip` and the audit log. Flood and disallowed-IP checks keep full IPs for the window when they matter. Options: `keep` / `anonymize-after-N-days` / `anonymize-immediately` (through `pre_comment_user_ip`). | anonymise after 30 days | keep |
| **Emoji:** remove the emoji detection module and `wp-emoji-settings` (modern browsers render emoji natively; this is the 1M+-install "Disable Emojis" plugin). Option: serve the twemoji assets locally. | disabled | WordPress |
| **Avatars:** `local` (initials or identicon SVG generated by RustFolio: no external request, no hash leak) \| `proxy` (server fetches Gravatar, caches under `uploads/rf-avatars/<sha256>-<size>` for 24 h, and serves from the site's origin, so the visitor's IP and referer never reach Gravatar) \| `gravatar` (WordPress behaviour). The existing `pre_get_avatar_data` / `get_avatar_url` filters carry it. | `proxy` | gravatar |
| **Egress privacy mode** (4.11) | on | off |
| **External fonts:** core and RustFolio One are already local. The Font Library "Google Fonts" collection downloads the files into `wp-content/fonts` (WordPress behaviour, kept). A Site Health check flags themes enqueueing `fonts.googleapis.com`, with a "localize" action. | report only | – |
| **Privacy tools:** the audit log and 2FA/session metadata are added to the personal data exporters and erasers. | on | – |

**Effort:** S each (avatar proxy: M). **Impact:** high for EU site owners (GDPR complaints about Gravatar and Google
Fonts are a common problem).

### 4.20 Sandboxing and process hardening

RustFolio's needs are small and known: read the web root and config; write uploads, the languages directory (when
installing translations), temp, the state directory, and the mail log; connect to MySQL, SMTP, and outbound HTTP; run
`sendmail` only if that transport is used. The code base also runs `gs` and `df`, in Site Health only
(`rf-admin-site/src/php_env.rs:130,140`).

* **Privileges:** refuse to run as root unless `RUSTFOLIO_ALLOW_ROOT=1`. Alternatively, bind the port as root and then
  drop to `RUSTFOLIO_USER` (setuid/setgid through `nix`'s safe API, keeping the workspace's no-`unsafe` rule) and
  clear supplementary groups.
* **Landlock** (Linux ≥ 5.13, crate `landlock`, safe API), applied after boot and before serving:
  * read-only: web root, config/secrets files, `/etc/ssl`, `/etc/resolv.conf`, `/etc/hosts`, `/usr/share/zoneinfo`;
  * read-write: uploads basedir, `wp-content/languages`, `wp-content/fonts`, temp, state, mail log, backups;
  * execute: only the configured sendmail;
  * theme directories become writable only if the file editor is enabled.
  * In no-config mode the web root must stay writable until wp-config.php is written, then the process re-execs into
    the sandbox (the boot reload already exists in `http_server.rs:37-53`).
  * Best-effort: log the ABI level, and Site Health reports "Sandbox: full / partial / unavailable".
* **seccomp** (crate `seccompiler`, pure Rust): a default-deny allowlist built from strace of the test suite. Deny
  `execve` entirely unless sendmail is configured, plus `ptrace`, `mount`, `bpf`, `kexec*`, `userfaultfd`,
  `perf_event_open`, etc. Opt-in at first (`RUSTFOLIO_SECCOMP=1`), default on after a release of soak time.
* **Shipped `contrib/systemd/rustfolio.service`:** `User=rustfolio`, `NoNewPrivileges=yes`, `ProtectSystem=strict`,
  `ReadWritePaths=` (uploads/state), `PrivateTmp=yes`, `ProtectHome=yes`, `PrivateDevices=yes`,
  `ProtectKernel*=yes`, `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`, `MemoryDenyWriteExecute=yes`,
  `LockPersonality=yes`, `SystemCallFilter=@system-service`, `CapabilityBoundingSet=` (port 80/443 through socket
  activation or `AmbientCapabilities=CAP_NET_BIND_SERVICE`), `UMask=0027`. Also a distroless container image (static
  musl build, read-only root FS, non-root UID).
* **Effort:** M. **Parity:** neutral (no HTTP output change). **Impact:** high when it counts: it contains any future
  memory-safety or logic bug.

### 4.21 Backups (DB + uploads, encrypted)

* **Engine:**
  * Native logical dump through the existing `mysql` pool: `SHOW CREATE TABLE` plus chunked `SELECT` by primary key,
    in a consistent snapshot (`START TRANSACTION WITH CONSISTENT SNAPSHOT`, InnoDB). Output is mysqldump-compatible
    SQL, zstd-compressed, restorable with `mysql` without RustFolio.
  * Uploads: an incremental `tar`, plus a manifest of SHA-256 hashes, so unchanged files are skipped against the
    previous backup.
* **Encryption:** **age** (X25519 recipients, or a passphrase through scrypt; crate `age`). The default is a
  recipient public key the admin pastes, so the server can write backups but **cannot decrypt** them: a stolen server
  does not expose old backups. Passphrase mode is the simpler alternative.
* **Destinations:** `<state_dir>/backups` (outside the web root, 0700, never under `wp-content`; see F6), plus
  optional S3-compatible storage (object lock / WORM recommended) or SFTP. A destination that rejects deletion
  survives ransomware.
* **Schedule and retention:** daily DB, weekly uploads; keep 7 daily, 4 weekly and 6 monthly. A pre-upgrade backup
  runs automatically (4.16).
* **UX:** Tools → **Backups**:
  * the list (size, duration, verified ✓) with "Back up now" and "Download" (sudo-mode re-auth, 4.5, and audited);
  * **Restore** through the CLI only, by default (`rustfolio backup restore <file> [--db-only]`). A web restore is
    opt-in and never available in the Strict profile, because a web-triggered restore is a powerful attack primitive.
  * a monthly automatic **restore test** into a scratch DB, which is what proves a backup works.
* **Effort:** M–L. **Impact:** high. It replaces UpdraftPlus and Duplicator, which cannot run, and those plugins'
  leftovers are exactly what F6 exposes.

### 4.22 Health checks and metrics

* **Separate admin listener** `RUSTFOLIO_ADMIN_LISTEN=127.0.0.1:9180` (off by default; enabled by the systemd unit).
  WordPress' URL space stays untouched, so the listener is parity-safe, and metrics are never exposed publicly by
  accident.
  * `GET /healthz`: liveness, no DB.
  * `GET /readyz`: DB ping plus pool status; 503 while draining or upgrading.
  * `GET /metrics`: Prometheus text.
    * Requests by route class (static, front, admin, rest, xmlrpc, login, ajax, cron) × status.
    * Latency histograms; DB queries and round trips per request (the counts the benchmark already uses).
    * DB pool in use / wait; blocking-pool queue and admission rejects (F4); RSS and allocator stats.
    * Login failures, lockouts, 2FA failures, WAF blocks, audit queue drops, integrity status, last backup age,
      update available.
* **Main listener alternative** for hosts that cannot expose a second port: `/wp-json/rustfolio/v1/health` (public:
  `{"status":"ok"}` only) and `/wp-json/rustfolio/v1/metrics`, with a bearer token (`RUSTFOLIO_METRICS_TOKEN`,
  compared in constant time) or `manage_options`. Off in parity.
* Site Health gets a "RustFolio" section that summarises the same data.
* **Effort:** S–M. **Impact:** medium; operations and alerting on attacks.

---

## 5. Configuration reference (proposed)

| setting (constant / env) | Standard default | Strict | Compat | parity |
|---|---|---|---|---|
| `RUSTFOLIO_PARITY` | false | – | – | **true** |
| `RUSTFOLIO_SECURITY_PROFILE` | standard | strict | compat | (ignored) |
| `RUSTFOLIO_MAX_INPUT_VARS` / `_NESTING_LEVEL` | 1000 / 64 | 1000 / 64 | 1000 / 64 | 1000 / 64 |
| `RUSTFOLIO_POST_MAX_SIZE` / `_UPLOAD_MAX_FILESIZE` | 8M / 64M (413) | same | same | 8M / 64M (PHP-style discard) |
| header timeout / admission control | 20 s / 2 × pool | same | same | same |
| `RUSTFOLIO_TRUSTED_PROXIES` | empty | empty | empty | empty |
| login limiting | on | on + under-attack mode | on | off |
| 2FA | optional, admin nag | required for admins/editors | optional | off |
| `SameSite=Lax` cookies, idle timeout | on / 12 h (privileged) | on / 4 h | off / off | off |
| application password expiry/scopes | 365 d default expiry | 90 d | off | off |
| enumeration protection | on (REST users minus slug) | on (REST users 401) | off | off |
| `RUSTFOLIO_XMLRPC` | restricted | off | on | on |
| baseline headers | on | on | nosniff only | off |
| CSP | A enforced; login enforced; admin/front report-only | admin enforced | A only | off |
| static hardening (`.htaccess` deny, symlinks) | on | on | on | `.htaccess` deny on (Apache parity), rest off |
| uploads HTML/SVG sandbox | on | attachment | off | off |
| `DISALLOW_FILE_EDIT` default | true | true | false | false |
| `RUSTFOLIO_HTTP_EGRESS` | privacy | allowlist | open | open |
| audit log | on (DB, 90 d) | on | on | off |
| WAF-lite | log + scanner short-circuit | block | off | off |
| integrity check | on (report) | on + embedded assets | on | report only |
| privacy (IP retention, emoji, avatars) | 30 d / off / proxy | 7 d / off / local | keep / WordPress / gravatar | WordPress |
| installer token | on | on | on | off |
| update check / auto-update | on / security | on / minor | on / off | off |
| sandbox (Landlock / seccomp) | Landlock on, seccomp opt-in | both | Landlock on | unchanged |

Constants lock the setting and show it read-only in Settings → Security. Everything else is editable there. The
screen is a regular admin page registered through `add_options_page` (`rf-admin/src/menu.rs`), sectioned like
Settings → Privacy, with a top "Security status" summary (score + checklist). Site Health also gets these items as
tests, so they appear in the familiar UI.

---

## 6. Testing strategy

* **Parity:** rf-difftest's config sets `RUSTFOLIO_PARITY` true. Add a difftest check that **no** `rustfolio_*`
  header, cookie attribute or markup appears in parity mode.
* **Security regression suite** (`crates/rf-security/tests/`, plus `crates/rustfolio/tests/robustness.rs`):
  * F1/F2 inputs: depth 10k query, 100k appends, 1M-variable body, deep cookies; the server must answer and stay alive.
  * Body limits: 413, and PHP-style discard in parity.
  * Slowloris timeout; admission 503.
  * XFP from untrusted and trusted peers.
  * `.htaccess` deny, symlink escape, sensitive extensions, upload HTML sandbox headers.
  * SSRF redirect to 127.0.0.1 / 169.254.169.254 (local test server redirector), and DNS pinning with a mock resolver.
  * Rate-limit math (backoff, decay, device cookie bypass); 2FA flows (TOTP vectors from RFC 6238 Appendix B,
    recovery-code single use, login token expiry and attempts).
  * XML-RPC modes; enumeration responses; CSP nonce present on every script tag of the login, admin and front
    fixtures. The CI grep allows no bare `<script` literals outside `script_open`.
* **Fuzzing:** `cargo fuzz` targets for `parse_str`, `parse_cookies`, multipart, IXR, `unserialize`, and the block
  parser, run nightly.
* **Browser tests** (Playwright, already practical against :8091) for CSP report-only, then enforced, on login,
  dashboard, block editor, site editor, media modal and customizer before promoting a phase.

---

## 7. Roadmap and ranked actions

**Phase 0, bugs (now, wave-4 fix pass; all parity-neutral):** F1, F2, F3, F4, F5, F7, the `.htaccess` deny part of F6,
and wp-config mode / mail-log location (F10).
**Phase 1, the "must-have plugin replacements":** client IP, login protection, enumeration, XML-RPC restricted,
baseline headers + CSP phase A, static hardening, TOTP 2FA + recovery codes, `DISALLOW_FILE_EDIT`, installer token,
Settings → Security screen.
**Phase 2:** audit log, sessions UI + sudo mode, application-password scopes, egress and privacy defaults, integrity
manifest, metrics listener, Landlock + systemd unit.
**Phase 3:** CSP nonces (B–E), passkeys, backups, signed updates, embedded assets, WAF rules, seccomp.

### Top 10 actions, ranked by impact/effort

| rank | action | where | impact | effort | parity |
|---:|---|---|---|---|---|
| 1 | **Fix `parse_str`**: PHP `max_input_nesting_level` 64 and `max_input_vars` 1000, iterative normalise, O(1) append index, fuzz targets. A 17.5 KB GET currently aborts the server; 240 KB burns 3.3 s CPU. | rf-core `http.rs` | critical | S | neutral (improves parity) |
| 2 | **Request limits**: `post_max_size`/upload limits (413, or PHP-style discard in parity), streamed uploads, header-read timeout, per-IP connection caps, admission semaphore before `spawn_blocking`. 4 × 200 MB POST reached 2.98 GB RSS. | rustfolio `http_server.rs`, `main.rs` | high | S–M | neutral |
| 3 | **Trusted proxies / client IP**, and stop trusting `X-Forwarded-Proto` from anyone. A prerequisite for every per-IP feature; fixes an output divergence. | rustfolio + rf-security `clientip` | high | S | neutral (empty default = PHP) |
| 4 | **SSRF fixes**: re-validate every redirect under `reject_unsafe_urls` (WordPress' `validate_redirects`), pin the resolved IP, IPv6 private ranges. Reachable unauthenticated through `pingback.ping`. | rf-core `http_api.rs` | high | S | neutral |
| 5 | **Static hardening**: honour `.htaccess` deny, contain symlinks, 404 backups and dumps, `nosniff` everywhere, sandbox CSP for HTML/SVG in uploads, streaming + Range. Migrated sites currently leak plugins' protected backups and logs. | rustfolio `http_server.rs` | high | S–M | `.htaccess` part neutral; rest gated |
| 6 | **Login brute-force protection**: in-memory limiter with exponential backoff, device-cookie-aware username lockouts, pre-dispatch 429, lost-password throttle, timing equalisation, CLI unlock. Removes the 64 ms/attempt CPU DoS. | rf-security + http_server | very high | M | gated |
| 7 | **Hardened defaults pack**: XML-RPC `restricted` (no multicall or pingback, app passwords only), enumeration protection (generic login and lost-password messages, `?author=N` 404, REST users without slugs, no users sitemap), baseline headers + CSP phase A, `DISALLOW_FILE_EDIT` default, installer setup token. | rf-security, rf-login, rf-xmlrpc hooks | high | S–M | gated |
| 8 | **TOTP 2FA + recovery codes**, compatible with the Two Factor plugin's usermeta, integrated in wp-login.php and profile.php, with API password lockout and an admin nag or requirement. | rf-security `twofactor`, rf-login | very high | M | gated |
| 9 | **Audit log** (async writer, DB table, Tools → Activity Log, SIEM sink, retention) on the existing hook surface. | rf-security `audit` | high | M | gated |
| 10 | **Secrets and privacy quick wins**: wp-config 0640, mail log outside the web root with redaction, `getenv`/`_FILE`/secrets-file config sources and a comment-aware parser, salt rotation button and CLI, Gravatar proxy, emoji off, egress privacy mode, comment-IP retention. | rf-core config, rf-install, rf-login, rf-security `privacy` | medium-high | S–M | mostly gated (file modes neutral) |

Next after the top 10: the sessions UI with idle timeout and sudo mode (S–M), Landlock + systemd hardening (M),
integrity manifest (S–M), metrics/health listener (S–M), application-password scopes and expiry (S–M), CSP nonce
plumbing and admin report-only (M–L), passkeys (L), backups (M–L), signed binary updates (L), WAF-lite (M).

---

## Appendix A — Reproduction commands (private instances only)

```bash
# F1: crash (do NOT run against :8090)
q=$(python3 -c "print('a'+'%5Bx%5D'*2500+'=1')"); curl "http://127.0.0.1:<port>/?$q"   # → connection reset, server aborted
# F2: quadratic
python3 -c "print('&'.join(['a[]=1']*40000))" > q.txt
curl -H 'Content-Type: application/x-www-form-urlencoded' --data-binary @q.txt http://127.0.0.1:<port>/wp-login.php
# F3: memory
head -c 200000000 /dev/zero | tr '\0' a > big; for i in 1 2 3 4; do curl --data-binary @big -H 'Content-Type: application/x-www-form-urlencoded' http://127.0.0.1:<port>/wp-login.php & done; grep VmHWM /proc/<pid>/status
# F4: slowloris (socket stays open > 45 s)
python3 -c "import socket;s=socket.create_connection(('127.0.0.1',<port>));s.sendall(b'GET / HTTP/1.1\r\nHost: x\r\n');s.settimeout(45);print(s.recv(1))"
# F5
curl -s -H 'X-Forwarded-Proto: https' http://127.0.0.1:<port>/wp-login.php | grep -o 'action="[^"]*"'
# F9: CPU per failed login
oha -n 200 -c 8 -m POST -H 'Content-Type: application/x-www-form-urlencoded' -d 'log=admin&pwd=x' http://127.0.0.1:<port>/wp-login.php   # with /proc/<pid>/stat utime+stime deltas
```
