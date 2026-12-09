# 05 — CMS improvements, plugin strategy and adoption

Status: design / analysis (read-only audit, 2026-12-09). Author: roadmap workflow `rustfolio-optimize-plan`.
Related docs: 01 performance/DB, 02 caching and delivery, 03 security audit, 04 hardening features, 00 prioritised roadmap.

The question: **what makes RustFolio a better CMS for WordPress users, and what stops them adopting it?**
The biggest blocker is plugins. RustFolio cannot run PHP, so the WordPress plugin ecosystem does not
work. Second come classic (PHP) themes, then migration, operations and developer tooling.

---

## 0. Summary and recommendation

**Recommended plugin strategy: a layered strategy with no single mechanism.** Each layer is justified by
the measurements in §1.

| Layer | What | When | Verdict |
|---|---|---|---|
| L0 Honesty | Never pretend a PHP plugin or classic theme runs. Show a compatibility status on the Plugins and Themes screens, add a `rustfolio doctor` compatibility checker, and refuse to start on multisite DBs. | now (S) | **Do first** |
| L1 PHP gateway | Forward whole requests that RustFolio cannot serve (plugin admin pages, plugin REST namespaces, `admin-ajax`/`admin-post` actions, plugin PHP endpoints, optionally classic-theme front ends) to a stock PHP-FPM WordPress on the **same DB and salts**. A small bridge mu-plugin exports the PHP side's routes/hooks and bumps a cache epoch. | next (M) | **Do**. This is the migration bridge that lets existing sites move now. |
| L2 Native modules | First-party Rust modules for the plugin categories almost every site installs (SEO, page cache, security, forms, redirects, SMTP, search, image optimisation, backups, analytics-lite, custom fields). Each module **reads the data of the incumbent plugins** (Yoast/Rank Math meta, Redirection table, CF7 forms, ACF field groups), so switching costs one click. | ongoing (L in total, S–M each) | **Do**. This is the long-term reason to choose RustFolio. |
| L3 WASM plugins | A sandboxed, capability-scoped plugin system on wasmtime (component model + WIT). Its host API mirrors `add_filter`/`add_action`, options, meta, query and REST. Plugins can be written in Rust, JS, Go or Python. | after L1/L2 basics (L) | **Do** for the new ecosystem. Not a PHP-compatibility path. |
| L3b Native build | `rustfolio build --with <crate>` (xcaddy-style custom binaries) for trusted, compiled-in Rust plugins. | with L3 (S–M) | Do (cheap) |
| L4 PHP islands | Narrow render bridge: unknown shortcodes and dynamic blocks of *PHP* plugins are rendered by a persistent PHP worker, batched once per page and cached. | research (M–L) | Optional, after L1 |
| ✗ | Per-hook PHP RPC bridge for arbitrary plugins; PHP embedded through FFI; PHP compiled to WASM as a compatibility layer; dynamically loaded Rust `dylib` plugins. | — | **Reject** (§3) |

For themes: block themes already work. For classic themes the options are L1 (front end through the PHP
gateway) or an assisted classic-to-block conversion tool. A subset PHP interpreter is not viable (§5).

The top 10 actions, ranked by impact/effort, are in §12.

---

## 1. Evidence (measurements made for this document)

All measurements ran on the loaded dev machine (load average 14–21). Counts are reliable; read wall-clock
numbers as relative values within the same window. Everything ran against a private DB copy
(`rf_plan05` = `wp_ref` dump) and private servers on ports 18555–18558. Nothing in the repository was modified.

### E1 — Hook traffic per request in PHP WordPress 7.1.5 (no plugins, TT5)

A `php -S` router pre-seeds `$wp_filter['all']` before WordPress loads (so `WP_Hook::build_preinitialized_hooks`
keeps it) and counts every `apply_filters`/`do_action`:

| request | hooks fired | distinct hooks | firings that had callbacks | registered callbacks | SQL queries |
|---|---:|---:|---:|---:|---:|
| front page `/` | 10,654 | 604 | 1,198 | 887 | 26 |
| single post `/?p=1` | 11,723 | 733 | 1,390 | 889 | 30 |
| search `/?s=hello` | 10,757 | 615 | 1,263 | 887 | 27 |
| feed `/?feed=rss2` | 5,853 | 474 | 660 | 889 | 15 |
| REST `/wp/v2/posts` | 9,156 | 522 | 675 | 903 | 17 |
| wp-login.php | 5,745 | 379 | 629 | 892 | 7 |
| options-general.php | 20,474 | 647 | 1,139 | 1,040 | 31 |
| post.php (editor) | 44,617 | 1,025 | 2,123 | 1,052 | 86 |

So a bridge that forwards *every* hook firing would cross the language boundary 10k–45k times per request.

### E2 — Static scan of a real production plugin set (19 plugins, 608k lines of PHP)

This machine holds a production WordPress site (WP 6.9) with 19 plugins: Yoast SEO 26.0, ACF Pro (+2 add-ons),
Contact Form 7, Cookie Law Info, Relevanssi, WP Super Cache, Duplicator, WP All Export Pro, wp-geo, …. The
scanner prototype (`scan.py`, the seed of the compatibility checker in §6) found:

* **Hook names:** across all plugins, the core hooks the plugins attach to almost all exist in RustFolio. Yoast
  attaches to 125 core hooks, and 9 have no literal in RustFolio, all multisite/updater/TinyMCE (`network_admin_menu`,
  `wp_initialize_site`, `mce_css`, `upgrader_source_selection`, …). ACF: 7 of 93 missing (customizer, nav-menu
  walker, multisite). Overall, **1,948 of 2,404 (81 %) literal core hook names** of WordPress 7.1.5 appear in the
  RustFolio sources. Of the 456 missing, 169 are multisite, 48 updater, and the rest mostly customizer, deprecated and
  PHP-runtime hooks (`http_api_curl`, `*_memory_limit`).
* **API surface:** the 19 plugins call **708 distinct WordPress core functions** (148 are used by ≥5 plugins).
  **600 of the 708 (85 %)** exist as a `pub fn` with the same name in RustFolio. The top ones are `add_action`,
  `add_filter`, `apply_filters`, `current_user_can`, `__`, `get_option`, `esc_url`, `wp_enqueue_script`,
  `admin_url`, `esc_attr`, `get_post`, ….
* **Capability profile** (per plugin: raw `$wpdb` calls / `CREATE TABLE` / filesystem writes / `exec`-family /
  `eval`): Yoast 197/1/16/0/0, Duplicator 72/12/146/**14**/0, WP All Export 115/8/161/3/**33**,
  Cookie Law Info 99/8/1/0/0, Relevanssi 105/4/0/0/0, WP Super Cache 3/0/139/0/0. Real plugins rely on raw SQL,
  their own tables, the filesystem and even `eval`/`exec`. A capability-scoped plugin system therefore needs
  explicit, consented grants for these.
* The site's custom **classic theme** (`aie2023`): 58 PHP files, 19k lines, ~1,970 `if`, 92 `WP_Query`,
  38 `$wpdb`, 52 ACF `get_field()` calls, plus `print_r`, closures and switch statements. This is a full PHP
  program, not a template language.

### E3 — Plugin callback invocations with 5 popular plugins active (PHP)

Yoast SEO, CF7, ACF Pro, Cookie Law Info and Relevanssi were activated on the DB copy (`WP_PLUGIN_DIR` pointed at
the site's plugins, read-only). The plugin callbacks on each hook were found by reflection, multiplied by firings:

| request | hooks fired (vs no plugins) | plugin callbacks registered | plugin-callback invocations | SQL queries (vs no plugins) |
|---|---:|---:|---:|---:|
| `/` | 16,745 (10,654) | 1,240 | **~950** | 41–53 (26) |
| `/?p=1` | 18,112 (11,723) | 1,241 | **~1,020** | 48–58 (30) |
| REST posts | 15,946 (9,156) | 1,255 | ~800 | 30 (17) |
| edit.php | 10,460 | 1,415 | ~1,350 | 95 (41) |

The top hooks are `block_type_metadata` (235), `block_type_metadata_settings` (119), `registered_post_type` (114),
`render_block` (74–105) and `map_meta_cap` (up to 246). Boot-time registration hooks make up about half.

### E4 — Cost of crossing a language boundary

| mechanism | small value (40 B) | `the_content`-sized (20 KB) |
|---|---:|---:|
| PHP worker over pipes, length-prefixed JSON (`worker.php` + Rust client) | **12.6 µs p50** (p99 45 µs) | **155 µs p50** |
| wasmtime 40: host→guest call | **0.02 µs** | 21.7 µs incl. copy in/out + a naive byte loop in WAT |
| wasmtime 40: guest→host import call | 0.02 µs | — |
| wasmtime 40: fresh `Store` + instantiate from `InstancePre` (default allocator) | 11–12 µs per request | — |
| native Rust `FilterFn` call (today) | tens of ns | — |

A per-hook PHP bridge with ~1,000 crossings per request (E3) costs **≥13 ms per request in transport alone**,
before the reverse calls that each PHP callback makes back into WordPress APIs (`get_option`, `get_post_meta`,
`WP_Query` …), each another round trip. That is more than PHP WordPress needs to render the page itself.
WASM crossings are ~600× cheaper.

### E5 — PHP compiled to WebAssembly

`php-cgi 8.2.6` WASI build (vmware-labs) under wasmtime 40 against native PHP 8.3 CLI (opcache off), same
window:

| workload | native PHP | PHP-in-WASM | slowdown |
|---|---:|---:|---:|
| WP-like string/array/regex loop (`bench2.php`) | 32 ms | 179 ms | 5.6× |
| interpreter loop + 300k-entry hash (`bench3.php`) | 145 ms | 911 ms | 6.3× |
| 21 MB string built by `.=` (`bench.php`) | 80 ms | 5,617 ms | 70× |
| startup (`echo "hi"`) | ~0 ms | 130 ms | — |

Booting WordPress plus 5 plugins in *native* PHP CLI takes 260–270 ms, 55 MiB peak and 1,212 included files.
**PHP-in-WASM is a sandbox, not a performance or compatibility path.**

### E6 — RustFolio and PHP WordPress can share sessions on one database

RustFolio (the `target-serve` release binary, copied) on :18555 and PHP WordPress on :18556 ran against the
same DB with the same salts:
* A RustFolio login (`POST /wp-login.php` → 302) produced `wordpress_logged_in_*` cookies, and **PHP accepted them**:
  `/wp-admin/` → 200 "Dashboard".
* A REST nonce issued by RustFolio's admin page (`createNonceMiddleware( "8afd890414" )`) was **valid in PHP**:
  `GET /wp/v2/users/me` with `X-WP-Nonce` → `{"id":1,"name":"admin",…}`.

So a gateway that sends some requests to PHP and serves the rest itself is transparent to the user.

### E7 — Binary and deployment facts

* `rustfolio` release binary: 53.5 MB, **43.7 MB stripped**. Dynamic dependencies are only libc, libm and libgcc_s
  (rustls, no OpenSSL), so a fully static musl build is realistic.
* A wasmtime runtime with cranelift adds about **12 MB** stripped (16.6 MB unstripped test binary).
* `web/` = 118 MB: 92 MB non-PHP static assets plus 1,553 `.php` files. A few of those are read *as data* at runtime
  (`blocks-json.php`, `*.asset.php`, theme patterns).

---

## 2. Current state of the code (what the recommendations build on)

| # | Finding | Evidence | Consequence |
|---|---|---|---|
| C1 | `Plugin` trait: `file`, `header`, `boot(&mut AppBuilder)`, `load(&Ctx)`, `activate`, `deactivate`. It has no API version, uninstall or capability information, and `boot` runs for every *installed* plugin, active or not. | `crates/rf-core/src/plugin.rs:22-36`; `crates/rustfolio/src/boot.rs:157-160` | Fine for first-party code. Third-party code gets full trust, and its boot-time hooks run even when inactive, so each callback must check activation itself. |
| C2 | Hooks are `Fn(&Ctx, Value, &[Value]) -> Value` with string ids. Values are `serde_json::Value`. | `crates/rf-core/src/hooks.rs:31-38` | **Hook payloads are already serialisable**, so a WASM or RPC host can marshal them generically. That is a large advantage. |
| C3 | Hooks that pass `&$this` (`pre_get_posts`, `posts_clauses`, `the_post`, …) get a `to_value()` snapshot. The live object is reached via `hooked_query(ctx)`. | `crates/rf-query/src/lib.rs:24-28`, `crates/rf-query/src/state.rs:192-205` | A guest API needs handle-based methods for live objects (`query.set(var, v)`), not only values. |
| C4 | 147 typed registries (`b.registry::<T>()`, e.g. `Routes`, `BlockTypeRegistry`, `RestBridges`, `ContentBridges`) are Rust-only extension points. | `grep registry::<` | A stable plugin API must expose a curated facade, never these internal registries. |
| C5 | The Plugins screen lists PHP plugin files and `activate_plugin()` stores them in `active_plugins`, but the bootstrap only `load()`s compiled-in plugins. **Activating a PHP plugin silently does nothing.** | `crates/rf-admin-site/src/plugin_api.rs:516-553`; `crates/rustfolio/src/bootstrap.rs:148-160` | A user who activates a security, cookie-consent or SEO plugin believes it is protecting or serving the site. This is a GDPR and SEO risk and the top trust problem. |
| C6 | `validate_active_plugins()` deactivates every active plugin whose file is missing under RustFolio's `WP_PLUGIN_DIR` (faithful WP behaviour). | `crates/rf-admin-site/src/plugin_api.rs:374-388` | **Migration hazard:** pointing RustFolio at an existing DB with a different web root and opening Plugins once deactivates every PHP plugin, for the PHP site too if the DB is shared. |
| C7 | A classic theme template renders through the `render_classic_template` slot. Without one, **the body is empty** and only a log line at `warn` is written. | `crates/rf-frontend/src/controller.rs:383-388`, `crates/rf-frontend/src/lib.rs:104-110` | A migrated classic-theme site shows white pages. |
| C8 | mu-plugins and drop-ins are ignored (`muplugins_loaded` still fires). | `crates/rustfolio/src/bootstrap.rs:145-146` | `advanced-cache.php`, `object-cache.php` and mu-plugins (common on managed hosts) are silently inert. |
| C9 | Multisite: `is_multisite()` is hard-coded to `false`. | `crates/rf-admin/src/util.rs:608`, `crates/rf-auth/src/request.rs:146` | A multisite DB would be served as its main site only. Sub-sites break silently. |
| C10 | `wp-config.php` is parsed with a regex that only accepts literal values. `define('DB_NAME', getenv('X') ?: 'y')`, the official Docker image's `getenv_docker(...)`, `__DIR__ . '/x'` and conditionals are not understood. Unmatched constants **fall back to defaults** (`DB_NAME` → `wordpress`, `DB_USER` → `root`). | `crates/rf-core/src/config.rs:36-40, 49-80` | Docker, Bedrock and 12-factor configs fail confusingly or connect to the wrong DB. There are only 3 env vars (`RUSTFOLIO_CONFIG/WEB_ROOT/LISTEN`) plus the `RUSTFOLIO_SMTP_*` constants. |
| C11 | Static files are served from `web_root` only, while `WP_CONTENT_DIR` is honoured for paths. | `crates/rustfolio/src/http_server.rs:67`; `crates/rf-core/src/config.rs:136-155` | A `wp-content` kept outside the web root (the natural migration layout) would not have its assets served. |
| C12 | The `App` is immutable after boot, but `Served` already swaps `RwLock<Arc<App>>` atomically (used for the setup-config → booted transition). | `crates/rustfolio/src/http_server.rs:20-50` | This is the mechanism for hot-reloading the App on plugin install/activate (WASM or modules) without a restart. |
| C13 | `Ctx::cli(app)` exists (a headless context). | `crates/rf-core/src/app.rs:352` | A wp-cli-style CLI is mostly wiring. |
| C14 | Mail already supports SMTP, sendmail and a log transport through `RUSTFOLIO_SMTP_*` constants. | `crates/rf-login/src/lib.rs:22` | A native SMTP module is mostly a settings UI plus DKIM and a test-send button. |
| C15 | Image codecs: jpeg, png, gif, webp, bmp, ico. **No AVIF.** | `crates/rf-media/Cargo.toml:28-30` | The image optimisation module needs an encoder decision (§4.7). |
| C16 | No Dockerfile, no systemd unit, no CLI subcommands. `main.rs` only serves. | `crates/rustfolio/src/main.rs`, `scripts/serve.sh` | The deployment story has to be built (§8). |

---

## 3. Plugin strategy — the options in depth

### 3.1 Native Rust plugins

**(a) Compile-time plugins (today's model).** These are crates implementing `rf_core::plugin::Plugin` and linked into
the binary (Hello Dolly: `crates/rf-install/src/hello_dolly.rs`).
* Performance: best possible (zero-cost hooks, shared caches).
* Security: full trust. A plugin can do anything the server can, including `unsafe` in its dependencies, and a panic
  in a request path is caught per request, but UB is not.
* Distribution: a plugin set requires a rebuild. That is acceptable for first-party modules and agencies, not for
  end users clicking "Install".
* **Make it practical with `rustfolio build`** (the model of Caddy's `xcaddy`): `rustfolio build --with
  rf-plugin-acme@1.4 --with ./my-plugin` generates a tiny workspace whose `main.rs` calls
  `rustfolio::run(|b| { acme::register(b); my_plugin::register(b); })`, then runs `cargo build --release`. Ship a
  builder Docker image so users need no toolchain. Effort **S–M**. Parity-neutral.

**(b) Dynamically loaded Rust (`cdylib`/`dylib` + `libloading`).** **Reject.**
* Rust has no stable ABI. `dyn Plugin`, `Value`, `Ctx`, `String` and `Arc` layouts may change with each compiler
  version and with each RustFolio build. A plugin would have to be compiled with the exact same toolchain and the exact
  same rf-core build: the same constraint as (a), plus a loader.
* Workarounds exist: `abi_stable`/`stabby` (heavy macro systems, every type mirrored), or a C ABI with JSON buffers.
  The C-ABI variant is exactly a WASM host interface *without the sandbox*. Calling into a loaded library also needs
  `unsafe`, which the project bans.
* A crashing or UB plugin takes down the whole multi-threaded server process. PHP's share-nothing request model
  gave WordPress fault isolation, and dylibs lose it.

### 3.2 WebAssembly plugins (wasmtime, component model)

**Feasibility: high.** The hook layer is already value-based (C2), and 85 % of the WP function names that real
plugins call already exist in Rust (E2). Crossings cost ~20 ns (E4).

**Design:**

* **Runtime:** `wasmtime` (Bytecode Alliance, the most mature component-model implementation, cranelift JIT, plus
  `Module::serialize` for AOT caches). `wasmer` is a viable alternative, but its component-model support lags.
  Put the runtime in a new crate **`rf-plugins-wasm`** (wave 4) that depends on rf-core plus the model crates. Gate it
  behind a Cargo feature `wasm-plugins` (+12 MB binary).
* **Interface:** WIT world `rustfolio:plugin@0.1`. Values cross as JSON-encoded `Value` strings at first, which is
  simple and matches C2. Typed records (post, user, term, rest-request) follow for hot paths.

```wit
package rustfolio:plugin@0.1.0;

interface types {
  /// JSON-encoded PHP value (rf_core::Value). Lists/maps keep PHP ordering.
  type value = string;
  variant error { denied(string), not-found, invalid(string), internal(string) }
}

interface hooks {                         // host-implemented, mirrors rf_core::hooks
  use types.{value};
  add-filter:    func(tag: string, id: string, priority: s32, accepted-args: u32);
  add-action:    func(tag: string, id: string, priority: s32, accepted-args: u32);
  remove-filter: func(tag: string, id: string, priority: option<s32>) -> bool;
  apply-filters: func(tag: string, value: value, args: list<value>) -> value;
  do-action:     func(tag: string, args: list<value>);
  did-action:    func(tag: string) -> u64;
  current-filter: func() -> option<string>;
}
interface options  { use types.{value, error};
  get-option: func(name: string, default: value) -> value;
  update-option: func(name: string, v: value, autoload: option<bool>) -> result<bool, error>;
  delete-option: func(name: string) -> result<bool, error>;
  get-transient: func(name: string) -> option<value>;
  set-transient: func(name: string, v: value, ttl: u32) -> result<bool, error>; }
interface content  { use types.{value, error};
  get-post: func(id: u64) -> option<value>;
  query-posts: func(args: value) -> result<value, error>;       // WP_Query args → posts + found_posts
  insert-post: func(postarr: value) -> result<u64, error>;
  get-meta: func(kind: string, id: u64, key: string, single: bool) -> value;
  update-meta: func(kind: string, id: u64, key: string, v: value) -> result<bool, error>;
  get-terms: func(args: value) -> result<value, error>;
  /// live-object handle for hooks that pass &$this (pre_get_posts …): C3
  query-set: func(var: string, v: value) -> result<_, error>;
  query-get: func(var: string) -> value; }
interface users    { current-user-id: func() -> u64;
  current-user-can: func(cap: string, args: list<string>) -> bool; }
interface output   { echo: func(s: string); }                     // into ctx output buffer
interface i18n     { translate: func(text: string, domain: string, context: option<string>) -> string; }
interface http-out { use types.{value, error}; fetch: func(req: value) -> result<value, error>; } // allowlisted hosts
interface db       { use types.{value, error};                     // only with capability `db`
  query: func(sql: string, params: list<value>) -> result<list<value>, error>;
  db-delta: func(create-sql: string) -> result<_, error>; }
interface log      { log: func(level: u8, msg: string); }

world plugin {
  import hooks; import options; import content; import users; import output;
  import i18n; import http-out; import db; import log;
  export init: func();                         // = including the plugin file: register hooks
  export call: func(id: string, value: types.value, args: list<types.value>) -> types.value; // hook dispatch
  export activate: func() -> result<_, string>;
  export deactivate: func();
  export uninstall: func();
}
```

* **Manifest** (`wp-content/plugins/<slug>/rustfolio-plugin.toml`, stored next to the `.wasm`):

```toml
[plugin]
slug = "acme-seo"; name = "Acme SEO"; version = "1.2.0"; api = "0.1"; requires_rustfolio = ">=1.1"
entry = "acme-seo.wasm"; file = "acme-seo/acme-seo.php"   # basename stored in active_plugins (see below)
[capabilities]                       # shown to the admin at install/activation, enforced by the host
hooks   = ["wp_head", "document_title_parts", "the_content", "rest_api_init", "save_post"]
options = { read = ["blogname", "blogdescription", "acme_seo_*"], write = ["acme_seo_*"] }
meta    = { read = ["_acme_seo_*", "_yoast_wpseo_*"], write = ["_acme_seo_*"] }
posts   = { read = true, write = false }
http    = ["api.acme.example"]
db      = { tables = ["{prefix}acme_seo_*"] }   # own tables only; "unrestricted" needs explicit admin consent
admin_pages = ["acme-seo"]
[limits]
memory_mb = 32; deadline_ms = 50; fuel = 50_000_000
```

* **Execution model:** this mirrors PHP's share-nothing model, which is also the best isolation model.
  * Boot: compile each active plugin once, with the AOT cache on disk, into `InstancePre`. Run `init()` once in a boot
    store to record the plugin's hook registrations. Install a proxy `FilterFn` per hook in the boot `Hooks`, with id
    `wasm:<slug>:<id>`. Proxies only exist for hooks the plugin registered, so the cost is zero for the ~10k other
    firings (E1).
  * Request: on the first proxied hook, instantiate the plugin for this request (measured 11–12 µs with the default
    allocator; use wasmtime's **pooling allocator** to make this a memory-slot reuse). The instance lives in a
    `ctx.st::<WasmInstances>()` slot and is dropped at the end of the request, so there is no cross-request state and no
    leaks (PHP semantics). Persistent state goes through options, transients and the object cache, as in WordPress.
  * Host functions need the current `Ctx`. Handlers run on one blocking thread per request and the project bans
    `unsafe`, so keep only `ctx.app` plus a per-request handle in the `Store` data, and pass the `&Ctx` through a scoped
    thread-local around each `call`.
  * Limits: epoch interruption for deadlines (cheap), `ResourceLimiter` for memory, optional fuel. On a trap, a filter
    returns its input unchanged and an action is skipped, and both are logged. After *N* traps the plugin is
    auto-paused, which is WordPress' fatal-error "recovery mode" without the white screen.
* **Activation and storage:** keep using `active_plugins` with the plugin's `file`, so the Plugins screen, REST
  `/wp/v2/plugins` and `activate_{$plugin}` hooks work unchanged. Every active WASM plugin must also ship a 1-line stub
  `<slug>/<slug>.php` with a valid plugin header and a body that does nothing in PHP (a "this plugin needs RustFolio"
  admin notice). A PHP WordPress on the same DB then does not deactivate it (C6), and the header is readable by both.
  Install, activate and deactivate trigger an App rebuild and an atomic swap (C12), so boot happens only for active
  plugins. This fixes C1's "boot for installed" footgun.
* **Admin UI for plugins:** in phase 1, settings are declarative: the plugin exports a JSON schema of
  `register_setting` + fields, and RustFolio renders a standard settings page (safe, consistent, accessible).
  Free-form admin pages come in phase 2 (guest echoes HTML; requires the `admin_html` capability; served with a strict CSP from
  doc 04). REST routes come from `rest_api_init` with `register_rest_route`, mirrored as `rest.register-route`.
  Blocks: a plugin ships `block.json` + JS (static, served from its folder) and a server `render` callback id.
* **Languages:** Rust (`wit-bindgen`, first-class SDK `rustfolio-plugin-sdk` with `#[filter("the_content")]`
  macros), JavaScript/TypeScript (ComponentizeJS/StarlingMonkey, which matters most because WP developers know JS),
  Go (TinyGo/wasip2), Python (componentize-py), C#, AssemblyScript.
  * **PHP compiled to WASM is not a compatibility path.** It is 5.6–6.3× slower than native PHP on interpreter-bound
    code, 70× on string-growth patterns, and has 130 ms instance start-up (E5). A real plugin also needs all of WordPress
    core loaded inside the guest, which is ~1,200 files and 260 ms of boot (E5). Running *new* small PHP-syntax plugins
    against the WIT API, with no WP core, is technically possible but serves nobody: existing PHP plugins need WP core,
    and new authors can use JS.
* **Security:** much better than WordPress. Today a WP plugin can `eval`, `exec` and write anywhere (E2: Duplicator
  has 14 `exec`-family calls, WP All Export 33 `eval`). WASM plugins get only the capabilities in the manifest. Signed
  packages (ed25519/minisign; a later directory uses sigstore) are verified at install. Uploading a plugin needs
  `install_plugins` and is disabled by `DISALLOW_FILE_MODS` as in WP.
* **Performance:** for a plugin with ~50 hook firings per request: 50 × (20 ns call + marshal) + one instantiate
  (~2–12 µs) adds **well under 1 ms**, compared with ≥13 ms for a PHP RPC bridge (E3/E4). JSON marshalling of
  `the_content` costs microseconds per 20 KB.
* **Risks:** API design lock-in (version the world as `@0.x` and keep old worlds as adapters); maintaining the
  host API (start with the ~150 functions used by ≥5 plugins in E2); binary size (+12 MB, behind a feature); systemd
  `MemoryDenyWriteExecute=yes` is incompatible with JIT (§8), but loading AOT `.cwasm` still needs executable mappings.
  Document it.
* **Effort: L** (MVP host + Rust SDK + manifest + Plugins screen integration ≈ 4–6 engineer-weeks; JS SDK + docs
  site + signing ≈ +4 weeks). Parity: the plugin system adds nothing unless a WASM plugin is active, so it is
  **parity-neutral** (parity tests run with no WASM plugins).

### 3.3 Running real PHP plugins

**(a) PHP gateway — whole-request fallback to PHP-FPM WordPress.** **Recommended (L1).**

RustFolio stays the front server. A request goes to a stock WordPress 7.1.5 (php-fpm) that shares the **same DB,
`wp-config` salts and `wp-content`** when RustFolio cannot serve it:

| request class | RustFolio knows it is unhandled because … | default |
|---|---|---|
| `wp-admin/admin.php?page=<slug>` and `wp-admin/<x>.php` without a handler | no `Routes` script / no `admin_page_hooks` entry | → PHP |
| `/wp-json/<ns>/…` (non-core namespace) | `rest_no_route` before the 404 is emitted | → PHP |
| `admin-ajax.php` / `admin-post.php` with an action that has no `wp_ajax_*`/`admin_post_*` callback | `has_action()` false (today the response is `400`/`0`) | → PHP |
| `/wp-content/plugins/**.php` (direct endpoints) | `.php` file exists and no handler (dispatch.rs: "→ 404 (not ported)") | allowlist only |
| front end | per-site switch: `front = "rust" \| "php" \| "auto"` (`auto` = PHP when the doctor says active PHP plugins or a classic theme affect rendering) | `auto` |
| `wp-cron.php` events with no Rust callback | the cron runner finds hooks with no Rust callbacks | → PHP `wp-cron.php?doing_wp_cron` |

* **Verified prerequisite:** sessions, auth cookies and REST nonces are interchangeable (E6).
* **Bridge mu-plugin** (`rustfolio-bridge.php`, shipped by RustFolio and installed into the PHP side's
  `mu-plugins`). This is the one piece of PHP that RustFolio ships. It is ~200 lines:
  1. `GET /?rustfolio_manifest=<token>`: returns JSON with the PHP side's registered REST namespaces and routes,
     `wp_ajax_*`/`admin_post_*` actions, admin page hooks, shortcodes, dynamic block types, cron hooks, rewrite rules
     added by plugins, and the callbacks attached to front-end-affecting hooks (`wp_head`, `the_content`,
     `template_redirect`, `wp_footer`, …) by file. RustFolio fetches it after every plugin activation or update and
     uses it for routing (**deny by default**: only manifest-declared plugin routes are forwarded) and for the doctor
     report.
  2. On writes (`save_post`, `updated_option`, `deleted_post`, `edited_term`, …) it bumps `rustfolio_cache_epoch`, so
     the persistent caches from doc 02 stay coherent when PHP writes. Without the bridge, RustFolio must disable
     persistent object and page caching in gateway mode.
* **Transport:** start with HTTP to a local Apache/nginx+php-fpm (reuse `bench/templates/httpd.conf.tmpl` and
  `php-fpm.conf.tmpl`), then add a native FastCGI client (`unix:/run/php/php-fpm.sock`) to skip the extra hop. Forward
  the original Host, scheme, client IP (`X-Forwarded-*`, with the PHP side trusting only the gateway), cookies and body.
  Stream responses.
* **Security:** better than plain WordPress. RustFolio's rate limiting, WAF rules and security headers (doc 04)
  apply in front, and direct access to plugin PHP files is denied unless the manifest declares it. A large share of
  plugin CVEs (unauthenticated AJAX/REST endpoints, direct-file includes) becomes reachable only through declared
  routes. The PHP side still exists, so it must be patched.
* **Performance:** forwarded requests cost PHP speed, plus a ~0.1–0.3 ms proxy hop. Anonymous front-end traffic stays
  in Rust (`front = "rust"`) or behind the page cache (doc 02). The admin of plugin screens is PHP-speed, which users
  already accept.
* **Limits:** with `front = "rust"`, front-end filters of PHP plugins (SEO meta in `wp_head`, cookie banners, CF7
  shortcodes in `the_content`) **do not apply**. The doctor must report this per plugin, and the native modules (L2)
  are what make `front = "rust"` possible for most sites.
* **Effort: M** (gateway routing + HTTP proxy + config ≈ 1.5–2 weeks; bridge mu-plugin + manifest + epoch ≈ 1 week;
  FastCGI client ≈ 1 week). **Behind config** (off by default; `RUSTFOLIO_PARITY` forces it off).

**(b) Per-hook RPC bridge (persistent PHP worker that runs plugin callbacks on demand).** **Reject as a general
mechanism.**
* Transport alone is ≥13 ms per request for 5 plugins (E3 × E4). Each PHP callback then calls back into WP APIs; the
  19-plugin set uses 708 distinct core functions (E2), each a reverse RPC or a second WordPress core inside the worker.
* With WP core loaded in the worker (260 ms boot, 55 MiB, E5), state coherence is unsolvable in general.
  Plugins read globals (`$post`, `$wp_query`, `$wp_scripts`, current user, `did_action()` counters) and expect the
  enqueued assets, output buffers and `exit` semantics of *the same* request. Reconstructing that per request means
  re-running `wp()`, which is the PHP request again. The speed benefit disappears and two sources of truth remain.
* **Narrow exception, L4 "PHP islands":** a page contains unknown shortcodes or dynamic blocks whose type is registered
  by a PHP plugin (from the bridge manifest), e.g. `[contact-form-7 id="12"]`. RustFolio sends **one batched** call per
  page (`/?rustfolio_render` on the bridge, persistent worker) with `{post_id, user, islands:[…]}`. The response is
  `{html per island, enqueued scripts/styles/inline/modules}`, which RustFolio merges into its asset queues. The result
  can be cached per post and user role. One round trip of ~20–60 ms (WP boot in a warm worker) on pages that need it,
  or zero with the cache. Effort M–L; research after L1.

**(c) Embedding PHP through FFI (php `embed` SAPI / `ext-php-rs`).** **Reject.**
It needs `unsafe` (banned), a ZTS PHP build for a multi-threaded server, and PHP's per-request global state. Any PHP
fatal or segfault takes down the Rust server, which loses the isolation php-fpm gives. It still does not solve the
state problem of (b). FrankenPHP (Go) shows the embedding is possible, but what it embeds is *WordPress itself*. That
is the gateway (a) in one process, with worse fault isolation.

### 3.4 Built-in native modules (L2)

The goal is that a typical small-business or blog site needs **zero plugins**. The design rules are:
* Every module is a first-party `Plugin` impl in its own crate (`rf-mod-seo`, …). It is enabled in
  `rustfolio.toml` / the Plugins screen, stored in **its own option `rustfolio_modules`** (not `active_plugins`, so a
  PHP WordPress on the same DB never sees or deactivates it), and listed on the Plugins screen as a "RustFolio module".
* **Data compatibility first:** each module reads the incumbent plugin's data in place, or imports it, so switching
  needs no re-entry of content.
* Everything that changes output is behind config, with a secure or helpful default, and **forced off by
  `RUSTFOLIO_PARITY`**.

| module | replaces (sample site E2 in bold) | data compatibility | scope MVP | effort | parity |
|---|---|---|---|---|---|
| SEO | **Yoast** (#1 plugin by installs), Rank Math, AIOSEO | read `_yoast_wpseo_{title,metadesc,canonical,meta-robots-noindex,opengraph-*,focuskw}` meta and the `wpseo_titles` option; Rank Math `rank_math_*` meta; import AIOSEO `{prefix}aioseo_posts` | title templates (`document_title_parts`), meta description, canonical, `wp_robots`, OpenGraph/Twitter, JSON-LD graph (WebSite, Organization, Article, BreadcrumbList), breadcrumbs block, sitemap tweaks on core `wp-sitemap` (exclusions, noindex), editor sidebar panel | M | switch |
| Page cache | **WP Super Cache**, W3TC, WP Rocket | honour `DONOTCACHEPAGE`; purge on the same events | see doc 02 | — | switch |
| Security | Wordfence, iThemes, Limit Login Attempts | read Limit Login lockout options where present | see doc 04: login throttling, 2FA (TOTP + passkeys/WebAuthn), security headers, XML-RPC controls, audit log, core asset integrity check (`web/` checksums) | M | switch |
| Forms | **Contact Form 7**, WPForms, Gravity | **render CF7 forms natively**: forms are data (`wpcf7_contact_form` posts, `_form`/`_mail`/`_messages` meta, verified in CF7 source), so parse the CF7 tag grammar (`[text* your-name]`, `[email*]`, `[textarea]`, `[submit]` …) and register the `contact-form-7` shortcode in Rust | form block + CF7 shortcode compat, submissions as CPT `rf_form_entry`, mail via `wp_mail`, honeypot + rate limit + optional Turnstile/hCaptcha, GDPR retention | M | switch |
| Redirects | Redirection, Yoast Premium redirects | import `{prefix}redirection_items` (source/regex/target/code) | 301/302/307/410, regex, 404 log with "create redirect", hooks `template_redirect`@1 | S | switch |
| SMTP / mail | WP Mail SMTP, Post SMTP | read WP Mail SMTP `wp_mail_smtp` option (host/port/auth) | settings UI over existing `RUSTFOLIO_SMTP_*` transport (C14), test email, mail log (exists), DKIM signing, failure alerts | S | neutral (mail path only) |
| Search | **Relevanssi**, SearchWP | none needed (index from content) | relevance-ranked search via `posts_pre_query` short-circuit: MySQL FULLTEXT first, optional in-process index (tantivy) with fuzzy match and highlight; also a speed win | M | switch |
| Custom fields | **ACF Pro** (+add-ons) | read ACF field groups (`acf-field-group`/`acf-field` posts) and values (`name` + `_name` → field key) | auto-`register_post_meta(show_in_rest)` for ACF fields, so **block bindings (`core/post-meta`, already in rf-blocks) display them in block themes with no PHP**; editor sidebar panel for simple field types; repeater/flexible read-only via REST | M–L | switch |
| Image optimisation | Smush, EWWW, ShortPixel, **Force Regenerate Thumbnails** | works on existing attachments and metadata | on-upload WebP (codec present), AVIF optional (`ravif`, pure Rust; slow encode → background job), lossless recompress (oxipng), EXIF/GPS strip (privacy), `rustfolio media regenerate`; delivery via `<picture>`/`image_editor_output_format` or `Accept` negotiation | M | switch |
| Backups / migration | **Duplicator**, UpdraftPlus, All-in-One WP Migration | reads nothing; produces a standard dump + uploads archive | `rustfolio backup/restore`, scheduled, local + S3-compatible targets, retention, consistent dump (single transaction), search-replace on restore | M | neutral (CLI/cron) |
| Analytics-lite | Jetpack Stats, MonsterInsights | — | server-side counting in the request path (no JS, no cookies): daily path/referrer/UA-class counters, bot filter, hashed IP with daily salt, `{prefix}rf_stats_daily` table, dashboard widget. Removes the need for a cookie banner for analytics | S–M | switch (the request path only writes counters; no output change) |
| Cookie consent | **Cookie Law Info**, Complianz | read the banner text options | simple consent banner with script blocking by category; low priority when analytics-lite is used | M | switch |

Module effort in total is **L**, delivered incrementally. Priority: SMTP → Redirects → SEO → Forms (CF7) → Search
→ Image optimisation → Backups → Custom fields → Analytics-lite → Consent.

### 3.5 Comparison of the plugin options

| option | runs existing PHP plugins? | per-request overhead | isolation/security | effort | verdict |
|---|---|---|---|---|---|
| compile-time Rust | no | none | none (full trust) | S (exists) + S–M `rustfolio build` | keep for first-party and agencies |
| dylib Rust | no | none | none, plus ABI UB risk | M + permanent pain | reject |
| WASM component | no (new ecosystem) | <1 ms typical | **strong** (capabilities, limits) | L | do (L3) |
| PHP-in-WASM | in theory | 5.6–70× slower PHP + WP boot in guest | strong | XL | reject |
| PHP gateway (whole request) | **yes, for plugin-owned routes/admin; front end optional** | PHP speed for forwarded requests only | better than WP (deny-by-default routes) | M | **do first (L1)** |
| PHP per-hook RPC | partially, fragile | ≥13 ms + reverse calls | weak | XL | reject |
| PHP islands | shortcodes/dynamic blocks | 1 batched call per uncached page | medium | M–L | optional (L4) |
| PHP FFI embed | yes (it is WordPress) | — | worst (crash domain) | L | reject |
| native modules | n/a (replace plugins) | none | strong (reviewed first-party code) | L total | **do (L2)** |

---

## 4. Theme compatibility

**Block themes (theme.json, templates, parts, patterns): supported.** TT3, TT4, TT5 and RustFolio One are verified
by the parity suites. Patterns written in PHP are evaluated by the safe subset interpreter
(`crates/rf-theme/src/php_template.rs`: echo, assignments, string ops, ~40 whitelisted functions, no control flow).
A block theme's `functions.php` must be ported as a `ThemeFunctions` impl (`crates/rf-theme/src/functions.rs:13-22`),
or it does nothing.

**Classic themes do not work (C7)**, and real ones are full PHP programs (E2: 19k LOC, ~2k conditionals, 92 `WP_Query`,
38 raw `$wpdb`). The options:

| option | how | verdict |
|---|---|---|
| A. Honest failure | When the active theme is classic: render a branded "This theme needs PHP" page to admins (with a link to the doctor report and the theme switcher), log at `error`, and show visitors a 503 maintenance page instead of a blank 200. Fill the existing `render_classic_template` slot. | **S, do now** (behind parity: parity mode keeps today's behaviour) |
| B. Front end through the PHP gateway | `front = "php"`/`auto`: classic-theme pages render in PHP and RustFolio serves static, REST, login, XML-RPC, admin core screens, and the page cache in front. | **M (part of L1)**, recommended for migrations |
| C. Assisted classic → block conversion | `rustfolio theme convert <classic>` generates a block child/sibling theme: `theme.json` from `add_theme_support` calls (parsed statically), `get_theme_mods` (colors, header image, custom logo) and `editor-style.css` tokens; `templates/*.html` per hierarchy file using core blocks (header/footer template parts, `core/query` + `core/post-template` where the PHP loop is a plain `have_posts()` loop); sidebars → widget-area-to-template-part; menus → `core/navigation` from `nav_menu_locations`; ACF `get_field()` in templates → `core/post-meta` bindings (needs the custom-fields module). Everything it cannot map becomes a marked `<!-- wp:html -->` placeholder plus a TODO report. Like "Create Block Theme" but from source. | **M–L, do after L1**: a migration aid, not an automatic conversion |
| D. Extend the subset interpreter to "real" PHP templates | control flow, arrays, closures, classes, 700+ WP functions, `$wpdb` … | **reject**: this means writing a PHP interpreter |
| E. Twig/Handlebars-style RustFolio templates | a new theme format | reject. Block themes are WordPress' own direction and already work. |

Also: theme `comments.php` currently falls back to `theme-compat/comments.php`. Custom `walker` classes are
unsupported (rf-frontend lib.rs docs). The doctor reports both.

---

## 5. Migration tooling — "point RustFolio at an existing WordPress"

### 5.1 `rustfolio doctor` (compatibility checker)

A subcommand of the binary (and later a Tools → RustFolio Compatibility screen). It is read-only and **parity-neutral**.

Inputs: `--wp-config <path>` (or env/toml), `--wp-content <dir>`, the DB.

Checks and report sections:
1. **Environment:** DB reachable, `db_version` vs 7.1.5 (`wp_upgrade` needed?), charset/collation, table prefix,
   `MULTISITE`/`wp_blogs` → **hard stop** (C9) until multisite exists, `CUSTOM_USER_TABLE`, object-cache and
   page-cache drop-ins present (C8), mu-plugins (C8), and **wp-config constants that RustFolio could not parse**
   (C10: list each `define()` whose value is an expression).
2. **Plugins** (from `active_plugins` plus mu-plugins plus drop-ins). Status per plugin:
   * `native` (a RustFolio module covers it; import available), `wasm` (a RustFolio build exists),
     `gateway` (works through L1, with the list of front-end hooks it would miss in `front = "rust"`),
     `harmless` (only affects things RustFolio does natively, e.g. Disable Embeds, Disable Gutenberg),
     `unsupported` (needs PHP in the front end and has no module).
   * Status comes from (a) a **curated known-plugins database**, a JSON file shipped with the binary: slug → status,
     module, importer, notes, starting with the top 200 wp.org plugins; (b) a **static scan** (the E2 prototype):
     hooks used vs hooks RustFolio fires, front-end hooks, shortcodes, REST namespaces, AJAX actions, custom tables,
     `exec`/`eval`/filesystem writes (shown as a security note); (c) with a PHP side available, the bridge manifest
     (dynamic truth).
3. **Theme:** block or classic, `functions.php` present (block themes need a `ThemeFunctions` port when it does more
   than enqueue/patterns), template files, custom walkers, and `comments.php`.
4. **Content:** shortcodes used in published content (`SELECT … WHERE post_content LIKE '%[%'`, then parse) that no Rust
   or manifest code registers. They would print as literal text, so the report says "N posts contain [foo]". Unknown
   block types (`<!-- wp:acf/… -->` etc.).
5. **Verdict and plan:** "Ready", "Ready with gateway", or "Blocked". Concrete steps follow, e.g. "enable module SEO and import
   Yoast data (1,234 posts)", "front = php until theme converted".

Output formats: table, JSON (`--format=json`, for CI) and HTML. Effort: **S** for the environment, plugins (static plus
DB) and theme checks; **M** with the curated DB, the content scan and the HTML report.

### 5.2 Layout and safe pointing

* **Assets vs content separation.** RustFolio ships its own version-locked core assets (`wp-admin`, `wp-includes`
  static files, embedded or alongside the binary) and serves **`wp-content` from the site's directory**. This needs the
  static server to map `WP_CONTENT_DIR`/`WP_CONTENT_URL` (C11). Effort S.
* **Never deactivate PHP plugins as a side effect.** In RustFolio, `validate_active_plugins()` must treat a plugin that
  is missing *only because RustFolio's plugin dir differs* as "not available here", not as "deactivate". With
  `[compat] keep_foreign_plugins = true` (the default whenever a PHP gateway is configured or the doctor detected a
  PHP-run site), skip the deactivation and show a notice (C6). Parity mode keeps WP behaviour.
* **Read-only trial mode:** `rustfolio serve --read-only` (S–M) rejects every write path (POST on admin/REST/XML-RPC,
  option updates, cron) with a notice. The user can run RustFolio side by side with the live PHP site on the
  production DB and compare. Optionally add `--compare-with http://php-site` for a page-by-page visual/HTML diff report
  (reuse rf-difftest's normalisation).
* **Upgrade from older WP:** `rf-schema`'s `wp_upgrade` already handles DB versions from 2.3+. `rustfolio db upgrade`
  runs it explicitly with a backup first.

---

## 6. Multisite

Not ported. `is_multisite()` is hard-coded to `false` in two crates (C9), and 169 core multisite hooks are missing (E2).
Recommendation:
* **Now (S):** hard stop with a clear message when `MULTISITE` is defined or `{prefix}blogs` exists
  (doctor plus boot check). Parity-neutral, because the tests never use multisite.
* **Later (L, wave 5+):** subdirectory multisite first (most common), then subdomain. Port order: `ms-settings`
  bootstrap (site/network detection) → `switch_to_blog` (per-request table-prefix switching in `Db` + cache
  namespacing) → `ms-functions`/`ms-blogs` → network admin (`wp-admin/network/*`) → super-admin capabilities → sign-up
  flow. The differential harness (rf-difftest) must gain a multisite reference DB. Main cost: **every** cache and
  registry keyed by site. rf-core's typed caches need a blog-id dimension before the port starts. Doc 02's
  persistent caches should be designed with a `blog_id` key from day one, which is cheap now and expensive later.

---

## 7. Configuration

Problem C10: regex-parsed `wp-config.php` with silent defaults, plus 3 env vars. Proposal (crate rf-core `config`,
binary):

* **`rustfolio.toml`** (path: `--config`, `RUSTFOLIO_TOML`, `/etc/rustfolio/rustfolio.toml`, `<web_root>/../rustfolio.toml`).
  Precedence: **CLI flag > env `RUSTFOLIO_*` > toml > wp-config.php > defaults**. Keep reading `wp-config.php`
  for DB credentials, salts and WordPress constants. That is what makes an existing install work unchanged.
* **Accept the env conventions of the official WordPress Docker image** (`WORDPRESS_DB_HOST`, `WORDPRESS_DB_USER`,
  `WORDPRESS_DB_PASSWORD`, `WORDPRESS_DB_NAME`, `WORDPRESS_TABLE_PREFIX`, `WORDPRESS_AUTH_KEY` …,
  `WORDPRESS_CONFIG_EXTRA` is not supported) so `docker-compose.yml` files swap the image name only.
* **Tiny evaluator for common wp-config expressions:** `getenv('X')`, `getenv_docker('X','d')`, `?:`/`??`, `__DIR__`,
  `dirname(__FILE__)`, `ABSPATH`, string concatenation, `true/false/null`, integer literals, and the `$_SERVER['HTTP_HOST']`
  idiom for `WP_HOME`/`WP_SITEURL`. Anything else is **reported loudly** at startup and in the doctor (never silently
  defaulted). `DB_NAME` and the salts unresolved → refuse to start. Effort S.
* Sections (sketch):

```toml
parity = false                 # = RUSTFOLIO_PARITY; true disables every behaviour/output-changing feature
[server]   listen = "0.0.0.0:8080"; workers = 0; max_body_mb = 256; trusted_proxies = ["127.0.0.1/32"]
[paths]    web_root = "/usr/share/rustfolio/web"; wp_content = "/srv/site/wp-content"; assets = "embedded"
[db]       pool_max = 16                                    # see doc 01
[cache]    object = "memory"; page = "off"                  # see doc 02
[security] headers = true; login_throttle = true            # see doc 04
[php_gateway] enabled = false; upstream = "unix:/run/php/php8.3-fpm.sock"; front = "auto"; bridge_token_file = "…"
[modules]  seo = true; redirects = true; smtp = true; forms = false; search = false
[plugins.wasm] enabled = true; dir = "wp-content/plugins"; require_signature = true
[observability] log_format = "json"; metrics = "127.0.0.1:9187"; server_timing = "admins"
[branding] enabled = true                                   # = RUSTFOLIO_BRANDING
```

* `rustfolio config check` validates and prints the effective config with secrets redacted and the source of each
  value.

---

## 8. Deployment story

Effort S–M in total. All of it is parity-neutral (packaging).

1. **Single binary.** Build target `x86_64/aarch64-unknown-linux-musl` (deps are rustls/pure Rust, E7). Use
   mimalloc or jemalloc, which also helps the memory growth tracked in doc 01, because musl's allocator is slow.
   **Embed the core assets** (`assets = "embedded"`): `rust-embed`/`include_dir` over `web/wp-admin` +
   `web/wp-includes` static files (~92 MB raw), stored **pre-compressed** (brotli + gzip variants generated at build
   time, served by `Accept-Encoding` without runtime compression; a delivery win for doc 02). The PHP *data* files
   that are read at runtime (`blocks-json.php`, `*.asset.php`) can be converted to JSON at build time. The expected
   binary is ~70–90 MB. The `assets = "dir"` mode stays for development.
2. **Docker image** `ghcr.io/<org>/rustfolio:<ver>`: `FROM scratch` or distroless/static. The image holds the binary
   only, with volume `/var/www/wp-content`, env config (§7), `HEALTHCHECK` on `/.well-known/rustfolio/health`, non-root
   UID, read-only root filesystem. A `docker-compose.yml` example has MariaDB/MySQL and an optional `php-fpm` sidecar
   service for the gateway (official `wordpress:fpm` image, same volume, same env), which is the L1 story in one
   compose file. A `rustfolio-builder` image serves `rustfolio build --with …` (§3.1).
3. **systemd unit** (`packaging/rustfolio.service`): `Type=notify` (sd_notify after boot), `DynamicUser=yes` or a
   dedicated user, `ProtectSystem=strict`, `ReadWritePaths=/srv/site/wp-content/uploads /var/lib/rustfolio`,
   `PrivateTmp`, `NoNewPrivileges`, `ProtectHome`, `RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX`,
   `SystemCallFilter=@system-service`, `LimitNOFILE=65536`, socket activation optional. `MemoryDenyWriteExecute=yes`
   only when WASM plugins are disabled, because the JIT needs executable memory. `ExecReload` sends SIGHUP, which
   rebuilds the App and swaps it atomically (C12).
4. **Cron:** ship `rustfolio-cron.timer` (every minute → `rustfolio cron run --due`) and recommend
   `DISABLE_WP_CRON`. This removes WP-Cron's dependence on traffic and its loopback requests.
5. **Packages:** `.deb`/`.rpm` (cargo-deb), Homebrew tap for local dev, and a one-line installer script that downloads
   the binary and verifies its checksum and signature.
6. **Upgrades:** `rustfolio self-update` (optional, signature-checked) or package manager. DB upgrades are explicit
   (`rustfolio db upgrade`), as in WordPress' upgrade.php.

---

## 9. Developer experience — `rustfolio` CLI (wp-cli compatible)

This is very high value: every WordPress operator scripts wp-cli. Build it as subcommands of the same binary, and
add a **multi-call `wp` symlink** (argv[0] = `wp`) so existing scripts run unchanged for supported commands. Use the
same command names, flags and output (`--format=table|json|csv|yaml|ids|count`, `--fields`, `--porcelain`,
`--url`, `--user`, `--skip-plugins`). The foundation exists: `Ctx::cli` (C13) plus `bootstrap(ctx, "wp-cli")`.
Commands run through the ported APIs, so hooks fire as with wp-cli (`save_post`, `profile_update` …).

| command group | notes | effort |
|---|---|---|
| `user list/get/create/update/delete/set-role/reset-password`, `user application-password …`, `user session destroy` | rf-models/rf-auth APIs | S |
| `option get/update/add/delete/list [--autoload=on] [--search]`, `transient delete --expired/--all` | rf-core options | S |
| `post list/get/create/update/delete/generate`, `post meta …`, `term …`, `comment …` | rf-models, rf-query | S–M |
| `cache flush`, `rewrite flush/list`, `cron event list/run/schedule/delete`, `cron run --due` | rf-core cron, rf-rewrite | S |
| **`search-replace <old> <new> [tables] --dry-run --precise --skip-columns=guid`**, serialization-aware (fix `s:N:` lengths through `rf_core::php::{unserialize, serialize}`, recursive through nested arrays/objects, JSON-in-meta aware) | the most-used migration command; must match wp-cli byte for byte (test against wp-cli on fixtures) | M |
| `export` (WXR) / `import` (WXR, attachments fetched) | reuse rf-admin export/importer | M |
| `db check/optimize/query/export/import/size`, `db upgrade` | native client; `export` = consistent dump | M |
| `media regenerate [--only-missing] [--image_size=…]`, `media import` | rf-media | S–M |
| `theme list/activate/convert`, `plugin list/activate/deactivate/status` (with compat status), `module …` | rf-theme, plugin API | S |
| `doctor`, `config check`, `backup/restore`, `maintenance-mode on/off/status`, `core verify-assets` (checksums of embedded/`web/` assets) | §5, §8, doc 04 | S–M |
| `profile request <url>` (hooks/queries/time per stage) | uses the observability spans (§11) | S |

No `eval`/`shell` (there is no PHP). A `rhai`/`lua` scripting command could come later if users ask for it.

Other developer-experience items:
* **Hook catalogue:** generate `hooks.json` and a docs page from the Rust sources: every `apply_filters`/`do_action` (1,563
  literal names today), file:line, argument names and types where known, and whether it is fired. WordPress has no typed
  hook reference, so this improves on it and feeds the WASM SDK's typed helpers. Effort S–M.
* **Plugin SDK + scaffolding:** `rustfolio plugin new --lang rust|js`, `rustfolio plugin build`, `rustfolio plugin test`
  (reuses `rf_core::testing::test_builder` DB-copy harness), and a dev server that hot-reloads `.wasm`.
* **A "Query Monitor" built in for admins** (one of the most popular developer plugins): an admin-bar panel with
  queries (SQL, caller, time, duplicates), hooks fired with timings, HTTP calls, template hierarchy, enqueued assets
  and REST/AJAX request details. Admin-only and opt-in. **Switch** (changes admin output; off in parity).

---

## 10. Admin UX improvements that do not break plugin expectations

Rule: keep wp-admin's DOM, ids/classes, screen ids, hook names and form field names. Plugins (and PHP plugins in
gateway mode) inject into them. Add, don't restructure. Everything visible is **behind config / parity switch**.

* **Plugins/Themes screens:** status badge per row (native module / WASM / gateway / not running), "why" link to the
  doctor, and an activation confirm dialog for PHP plugins that cannot run (fixes C5). A "RustFolio modules" filter
  view. Effort S.
* **Tools → RustFolio:** doctor report, module toggles, cache stats and purge, gateway status, version and parity
  flag. Also a Site Health tab (`site_status_tests`/`debug_information` filters) so it shows in the familiar place.
  Effort S–M.
* **Speed is the UX win:** fix the slow screens from the bench first (options-general 0.36×, see doc 01). An admin
  that is faster than PHP is the most visible improvement.
* **Command palette** (`core/commands` exists in WP): register RustFolio commands (purge cache, run doctor, toggle
  maintenance). Uses WP's own API, so it is safe.
* **Native settings UI** for modules through the Settings API (`register_setting` + `add_settings_section`), so
  plugins that filter settings pages keep working.
* **Editor:** module panels (SEO, fields) as standard `PluginSidebar`/`PluginDocumentSettingPanel` JS, loaded through
  `enqueue_block_editor_assets`. No editor fork.
* Avoid: replacing list tables with a SPA, changing menu slugs, or a custom dashboard. Each of these breaks plugin
  integrations and the "it's still WordPress" promise.

---

## 11. Observability

Everything here is either on a separate listener/path or admin-only. All of it is **off or neutral in parity mode**.

* **Structured logs:** `tracing` JSON format option, one line per request (method, path class, status, duration, DB
  queries, DB time, cache hits, user id hashed), request id (`X-Request-Id` honoured/propagated, also through the PHP
  gateway). Effort S.
* **Metrics:** Prometheus endpoint on a separate listen address (default `127.0.0.1:9187`, so no URL conflicts with
  permalinks). Request rate and latency histograms by route class (front/admin/rest/ajax/xmlrpc/static/gateway),
  DB pool (in use, waits), queries per request, object/page cache hit ratio, cron backlog and lag, mail
  sent/failed, WASM traps/fuel, gateway forwards/errors, login failures (for doc 04). Effort S–M.
* **Tracing spans:** `bootstrap`, `parse_request`, `main_query`, `template`, `render_block:<name>`, `hook:<tag>`
  (sampled), `db.query`. Optional OpenTelemetry exporter behind a Cargo feature. These feed `rustfolio profile request` and the
  admin Query-Monitor panel. Effort M.
* **Health:** `/.well-known/rustfolio/health` (liveness) and `…/ready` (DB reachable, migrations current), or on the
  metrics listener only. Do not add `/healthz`: it could collide with a page slug. Effort S.
* **`Server-Timing` header** for logged-in admins (`db;dur=…, render;dur=…`). Visible in browser devtools. Switch.
* **Slow-query log:** threshold in config, with the caller resolved from the span stack (the `SAVEQUERIES` equivalent
  without the memory cost). Effort S.

---

## 12. Top 10 actions, ranked by impact/effort

| rank | action | where | impact | effort | parity |
|---|---|---|---|---|---|
| 1 | **Compatibility honesty:** status badges and an activation guard for PHP plugins on the Plugins screen (C5); a classic theme gets an admin notice plus a 503 page instead of a blank 200 (C7); hard stop on multisite DBs (C9); `validate_active_plugins` never deactivates foreign plugins (C6) | rf-admin-site `plugin_api.rs`/`plugins_screen.rs`, rf-frontend `render_classic_template` slot, rustfolio boot | very high (trust, prevents silent SEO/GDPR/security loss) | S | switch for output changes; multisite guard neutral |
| 2 | **Config overhaul:** `rustfolio.toml` + `RUSTFOLIO_*` + `WORDPRESS_*` Docker env, a small wp-config expression evaluator, loud errors for unparsed `define()`s (C10) | rf-core `config.rs`, binary | high (Docker/Bedrock users today get the wrong DB) | S | neutral |
| 3 | **`rustfolio doctor`** compatibility checker: env/DB/multisite/drop-ins, plugins (static scan + curated known-plugin JSON), theme, unknown shortcodes in content, verdict and plan; JSON/HTML output | binary (new `cli` module), prototype = this audit's `scan.py` | very high (the adoption funnel starts here) | S → M | neutral |
| 4 | **wp-cli-compatible CLI** (`user/option/post/term/cache/cron/rewrite/search-replace/export/import/db/media`) + `wp` multi-call alias | binary `cli/*` over `Ctx::cli` | very high (operators and scripts) | M | neutral |
| 5 | **PHP gateway (L1)** with the deny-by-default allowlist from the `rustfolio-bridge.php` manifest, cache-epoch coherence, `front = rust\|php\|auto`; HTTP upstream first, FastCGI later | binary `dispatch.rs` (fallback targets) + new `gateway` module; mu-plugin shipped in `packaging/` | very high (existing sites can migrate now) | M | switch (off by default, forced off in parity) |
| 6 | **Deployment pack:** static musl binary + mimalloc, embedded pre-compressed assets, `WP_CONTENT_DIR` static serving (C11), Docker image + compose (with optional php-fpm sidecar), hardened systemd unit + cron timer | binary, `packaging/` | high | S–M | neutral |
| 7 | **SEO module with Yoast/Rank Math data compatibility** (titles, meta, canonical, robots, OG, JSON-LD, breadcrumbs) | new `rf-mod-seo` | high (Yoast is on most WP sites; removes the main reason for `front = php`) | M | switch |
| 8 | **Quick-win modules:** SMTP settings UI + DKIM + test mail (C14); redirects with Redirection import + 404 log; CF7-compatible native forms | `rf-mod-smtp`, `rf-mod-redirects`, `rf-mod-forms` | high | S, S, M | SMTP neutral; others switch |
| 9 | **Observability:** JSON request logs + request id, Prometheus metrics on a side listener, health endpoints, admin `Server-Timing`; later spans + the admin Query-Monitor panel | rf-core (spans), binary | medium-high (operators; also feeds docs 01/02) | S → M | neutral / switch (admin panel, header) |
| 10 | **WASM plugin system v0.1:** `rf-plugins-wasm` (wasmtime, WIT world above, manifest capabilities, per-request instances, epoch deadlines, trap → recovery mode), Rust SDK, the stub-PHP-header convention, App hot swap on activation (C12); then the JS SDK and signing | new crate + binary feature `wasm-plugins` | high long-term (a new, safe ecosystem) | L | neutral (inactive without plugins) |

Next in line (11+): search module (`posts_pre_query`, FULLTEXT/tantivy), image optimisation (WebP/AVIF, recompress,
EXIF strip), backups/restore, ACF-compatible fields through block bindings, `rustfolio build` (xcaddy-style), classic→block
conversion assistant, analytics-lite, hook catalogue/docs site, PHP islands (L4), multisite.

---

## 13. Phased plan

| phase | contents | exit criteria |
|---|---|---|
| **P0 (after wave 3 integration, ~1–2 weeks)** | Actions 1, 2, 3 (env/plugins/theme part), observability basics (logs, metrics, health), `RUSTFOLIO_PARITY` plumbing for every new switch | Existing WP DB + wp-content: RustFolio starts with a clear report and never silently drops a plugin or theme; difftest still byte-identical with parity on |
| **P1 (~3–5 weeks)** | Action 4 (CLI core + search-replace + export/import), action 5 (gateway + bridge mu-plugin), action 6 (deployment pack), SMTP + redirects modules | A real site (e.g. the 19-plugin set from E2) runs with `front = php` and core screens/REST/login in Rust; its operators' scripts run under the `wp` alias |
| **P2 (~6–10 weeks, incremental)** | SEO (Yoast import), forms (CF7 compat), search, image optimisation, backups, custom fields (ACF → bindings), doctor's curated DB for the top 200 plugins, classic→block conversion assistant | The doctor says "Ready, `front = rust`" for a typical blog or small-business site; Yoast/CF7/Relevanssi/WP Super Cache/Duplicator sites have one-click module replacements |
| **P3 (~2–3 months)** | WASM plugin system v0.1 + Rust SDK, then JS SDK, signing, plugin docs site, hook catalogue, `rustfolio build` | Third-party developers can ship a sandboxed plugin; a sample SEO-lite and a sample REST plugin are built in Rust and JS |
| **P4 (research)** | PHP islands for shortcodes and dynamic blocks; multisite (subdirectory); WASM plugin directory | — |

---

## 14. Risks and open questions

* **Two runtimes in gateway mode:** PHP plugins write data RustFolio may not understand. A Yoast indexable
  rebuild, for example, is not visible to RustFolio's SEO module, and the reverse holds too. Mitigation: modules read
  the plugin's *canonical* data (post meta/options), not caches. The bridge epoch keeps caches coherent.
* **WordPress version skew:** the PHP side must run exactly the WordPress version RustFolio ports (7.1.5). The doctor
  enforces this, and the Docker compose pins `wordpress:7.1.5-fpm`. WordPress core updates through the PHP side must
  be disabled (`AUTOMATIC_UPDATER_DISABLED`, `DISALLOW_FILE_MODS` on the PHP side), because RustFolio owns the core
  version.
* **Module scope creep:** each native module competes with a mature plugin. Keep the MVPs narrow, import the
  incumbent data, and leave long-tail features to WASM plugins.
* **WIT API stability:** version the world `@0.x` and provide adapters for old worlds. Do not expose internal registries
  (C4).
* **Licensing:** modules that parse CF7's tag grammar or read Yoast's data formats re-implement formats, not code.
  The project is GPL-2.0-or-later like WordPress. WASM plugins linking against the SDK: decide the SDK licence
  early (GPL-compatible permissive SDK, e.g. MIT/Apache-2.0, avoids "is a WASM plugin a derivative work" debates).
* **E2 numbers are heuristic:** hook names are matched as string literals, so `wp` (2 chars) and dynamic names like
  `option_{$name}` show as false "missing". The real coverage is slightly higher than 81 %. A presence check is not a
  semantics check: the PHP-differential suites remain the authority.

---

## Appendix A — Reproducing the measurements

Scratch files (session-local): `/tmp/claude-1000/-var-www-wprust/6181f51e-3083-4756-bb87-d7c4f172701a/scratchpad/p05/`
* `router.php` / `router2.php`: `php -S` routers that pre-seed `$wp_filter['all']` and append per-request JSON to
  `hooks.jsonl` / `hooks_plugins.jsonl` (E1, E3). Run with
  `RF_WP_DB=<db> php -S 127.0.0.1:<port> -t /var/www/wprust/reference/wp-eval router.php` and request with
  `-H 'Host: <siteurl host>'` to avoid canonical redirects.
* `scan.py`: static plugin scanner (E2). `python3 -I scan.py <wp-content/plugins>`; needs `rf_literals.txt`
  (string literals of the Rust sources) and `wp_hooks_literal.txt` (literal hook names of WP core), both produced by the
  `grep` one-liners in this audit.
* `worker.php` + `client.rs`: PHP pipe RPC benchmark (E4), `rustc -O client.rs && ./client`.
* `wasmbench/`: wasmtime 40 microbenchmark (E4), `cargo build --release && ./target/release/wasmbench`.
* `phpbench/*.php` + `dl/php-cgi.wasm` (vmware-labs php 8.2.6 WASI) + wasmtime CLI 40: PHP-in-WASM (E5),
  `wasmtime run --dir=. php-cgi.wasm -q bench2.php`.
* Session interop (E6): `curl` login against RustFolio, then the same cookies and the `X-WP-Nonce` against PHP on the same DB.
