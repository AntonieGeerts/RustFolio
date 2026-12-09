# rf-difftest — differential testing RustFolio vs PHP WordPress

`rf-difftest` sends identical requests to PHP WordPress 7.1.5 and to RustFolio, both serving
copies of the same deterministic demo database, normalizes the volatile parts of the responses
and reports every difference (status, headers, body) per URL.

It is a dev tool: a library + the `rf-difftest` binary, not linked into the server.

```
crates/rf-difftest/
  env/rf-cmp.sh      environment + workflows (bash)
  env/generate.php   deterministic content generator (runs inside PHP WordPress)
  env/urls.php       PHP-computed permalinks of every object (URL-file format)
  env/router.php     php -S router emulating Apache + WordPress' .htaccess
  env/state/         generated: snapshot, pid files, logs, RustFolio web root, URL lists
  src/               the harness (spec, discover, http, normalize, tokenize, compare, report, run)
  reports/<ts>/      summary.md, summary.json, diffs/*.diff, bodies/* (with --save-bodies)
```

## Quick start

```bash
cd /var/www/wprust/rustfolio/crates/rf-difftest/env
./rf-cmp.sh build        # rf_cmp_php + rf_cmp_rs + uploads, ~10 s (only needed once / after generator changes)
./rf-cmp.sh serve        # PHP WordPress on http://127.0.0.1:8083 (php -S, pid file in env/state)
./rf-cmp.sh rs-env       # prints how to start RustFolio on :8091 against rf_cmp_rs, or:
./rf-cmp.sh serve-rs [/path/to/rustfolio]   # start it (default target/debug/rustfolio)
./rf-cmp.sh compare      # reset DBs, regenerate URL list, run the harness :8083 vs :8091
./rf-cmp.sh todo         # totals + the most common first differences of the latest report
./rf-cmp.sh url /about/  # while fixing one page: compare just that request and print the diff
./rf-cmp.sh url @admin /wp-admin/edit.php    # … logged in (shared session, see below)
./rf-cmp.sh rerun        # replay only the differing requests of the latest report
```

The report path is printed at the end (`crates/rf-difftest/reports/<timestamp>/summary.md`).

## The environment (`env/rf-cmp.sh`)

| Thing | Value |
|---|---|
| PHP docroot | `/var/www/wprust/reference/wp-cmp` (copy of `/var/www/wprust/wordpress`; its `wp-config.php` reads `DB_NAME` from `RF_WP_DB`, default `rf_cmp_php`) |
| PHP site | DB `rf_cmp_php`, `http://127.0.0.1:8083`, `php -S` + `env/router.php`, `PHP_CLI_SERVER_WORKERS=4` |
| RustFolio site | DB `rf_cmp_rs`, `http://127.0.0.1:8091`, web root `env/state/rs-web` (symlinks to `rustfolio/web` + its own `wp-content/uploads` copy + generated `wp-config.php`) |
| Validation site | DB `rf_cmp_val` (copy of `rf_cmp_rs` with URLs → `:8084`), served by PHP on `:8084` |
| Login | `admin` / `admin`; every other generated user has password `password` |

Both `wp-config.php` files use the same salts as the dev installs and define `DISABLE_WP_CRON`,
`WP_HTTP_BLOCK_EXTERNAL`, `AUTOMATIC_UPDATER_DISABLED` and `RUSTFOLIO_BRANDING` false (no cron on page loads, no outbound HTTP:
update checks, oEmbed, RSS block and dashboard news fail deterministically). RustFolio must honour
the same constants for identical output.

Commands:

| Command | What it does |
|---|---|
| `setup` | create the PHP docroot and the RustFolio web root (idempotent) |
| `build` | `rf_cmp_php` ← `wp_ref`, run `generate.php`, save `env/state/base.sql` + `uploads.tar`, `sync` |
| `reset` | restore `rf_cmp_php` from the snapshot and `sync` (undoes switches and request side effects) |
| `sync` | `rf_cmp_php` → `rf_cmp_rs` (`:8083` → `:8091`), uploads → rs web root (+ `rf_cmp_val` if served) |
| `theme tt5\|tt4\|tt3` | `switch_theme()` on the PHP side, then sync |
| `permalinks plain\|postname\|date` | set structure + `flush_rewrite_rules()`, then sync (base: `/%postname%/`) |
| `front posts\|page` | latest posts vs static front page ("Front Page") + posts page ("Blog") |
| `serve`, `serve-val [port]`, `serve-rs [bin]`, `stop`, `status` | server management (pid files in `env/state`); `serve-rs` defaults to `$RF_CMP_RS_BIN`, else the newest `target*/{debug,release}/rustfolio` |
| `urls [file]` | PHP-computed list of every permalink (posts, pages, attachments, paged posts, comment pages, embeds, feeds, terms + paging, authors, date archives, searches, previews) |
| `php '<code>' [db]` | like `reference/wp-php`, but inside the comparison install (`rf_cmp_php` by default) |
| `compare [args]` | `reset` + `urls` + harness `:8083` vs `:8091` with `--login admin:admin`, shared session (`--rs-db …/rf_cmp_rs`), `--crawl-admin 100` |
| `validate [port] [args]` | PHP-vs-PHP self-test (see below) |
| `matrix [rs\|val] [args]` | `compare` for every variant (`RF_CMP_VARIANTS="tt5:postname:posts tt4:plain:page …"`), index in `reports/matrix-<ts>/index.md` |
| `url [@admin\|@both] [METHOD] <path> [body]` | compare one request right now (no reset) and print its diff; `RF_CMP_RS=http://127.0.0.1:8084` targets the validation server. Reports go to `env/state/url-reports/` |
| `rerun [report] [args]` | replay the differing requests of a report (default: latest) against the running servers, no reset |
| `todo [report]` | totals and "most common first differences" of a report (default: latest) |
| `prune [keep]` | delete all but the newest `keep` (5) reports and matrix runs |

Environment: `RF_CMP_RS_PORT` (RustFolio port, default 8091; 4 digits; 8090 is refused because it is
the user's live server), `RF_CMP_CRAWL_ADMIN` (admin crawl budget, default 100), `RF_CMP_VARIANTS`,
`RF_DIFFTEST_BIN` (use this binary instead of `cargo build`-ing the harness before each run).

Port rewrites are plain string replacements in the SQL dump, so ports must keep 4 digits
(serialized PHP string lengths stay valid). Requests mutate the databases (auto-drafts, post locks,
the writes phase, the shared session's `session_tokens` meta,
transients, oEmbed caches): run `reset` before each comparison (the workflows do).
If RustFolio was started with `serve-rs`, the workflows restart it after DB switches.

### Generated content (`generate.php`)

Fixed dates (2023–2025, one scheduled post in 2030), fixed password hashes, deterministic GD images.

* Settings: title/tagline, `Europe/Amsterdam`, 5 posts per page, threaded (depth 5) and paginated
  (5 per page) comments, registration open, site logo + site icon.
* Users: one per role (editor, author, contributor, subscriber, a second administrator, a unicode name).
* Categories (3 levels, descriptions, empty and unicode ones), 15 tags (unicode, multi-word, `C++`).
* 50+ posts: filler across many dates/authors/categories, `<!--more-->` (block and classic with
  custom text), `<!--nextpage-->`, every post format, 2 sticky, private, password-protected,
  scheduled, draft, pending, trashed, untitled, unicode/entities title, comments closed,
  featured images, excerpts, custom fields, many terms.
* Block showcase posts: text blocks (paragraph styles/drop cap, headings, lists, quotes, pullquote,
  verse, preformatted, code, table, separators, spacer, details, HTML, shortcode, footnotes, math,
  accordion, tabs, icon, freeform, missing/unregistered blocks), media blocks (image with lightbox,
  resized/linked/external images, gallery, covers, media & text, audio, video, file with PDF preview,
  YouTube/Twitter embeds (offline placeholders), playlist), design blocks (buttons, columns, group
  constrained/flex/stack/grid/section, social links, synced pattern `core/block`, `core/pattern`),
  dynamic blocks (latest posts/comments, archives, calendar, categories, tag cloud, page list,
  search, RSS, login/out, site title/tagline/logo, avatar, navigation, breadcrumbs, query loops with
  pagination, terms query), theme blocks inside content (post author/biography, post navigation
  links, query title, modified date, the `core/comments` family with comment template,
  pagination and form, legacy comments, deprecated text columns) on a post with its own comments.
  Every block in `wp-includes/blocks/` is used except the widget-area-only `legacy-widget` /
  `widget-group`, `navigation-overlay-close` and `page-list-item` (rendered by `page-list`).
* Local oEmbed (random `data-secret`), classic content with `[gallery]`, `[caption]`, `[audio]`,
  `[video]`, `[playlist]`, `[embed]`, auto-embeds, unknown shortcodes, smilies, texturize cases.
* Pages: hierarchy (About › Team › Team Member, History), Contact, Front Page, Blog, private, draft,
  protected, a page using `page-no-title`, a page using a DB custom template.
* Comments: threaded beyond max depth, guests and users, post-author replies, pending, spam, trash,
  pingback, trackback, 3 comment pages on "A busy discussion".
* Attachments: JPEG (incl. one > 2560 px → `-scaled`), portrait, PNG with alpha, GIF, WebP, WAV,
  MP4 placeholder, PDF; all sub-sizes generated by PHP (`wp-content/uploads/2024/0{2,3}`).
* `wp_navigation` "Main Menu" (links, submenu, taxonomy/post links), a classic nav menu,
  synced + unsynced `wp_block` patterns with a pattern category.
* For each of TT5/TT4/TT3: customized `footer` template part and `single` template in the DB, a
  user template `wp-custom-template-rf-landing`, and `wp_global_styles` user customizations
  (custom palette color, background, link/heading/paragraph/quote styles, custom CSS).

## The harness (`rf-difftest`)

```
rf-difftest --php http://127.0.0.1:8083 --rs http://127.0.0.1:8091 \
            [--login admin:admin] [--urls FILE]... [--crawl N] [--filter REGEX] [--only-failures]
```

Run `rf-difftest --help` for all options. Build: `CARGO_TARGET_DIR=target-rf-difftest cargo build -p rf-difftest`
(binary `target-rf-difftest/debug/rf-difftest`).

### Request sources

1. **Built-in list** (~400): front-end edge cases (paging, search, 404s, canonical redirects, query
   vars, trailing slashes, `index.php/…`), every feed type, sitemaps + stylesheets, robots.txt,
   favicon, misc entry scripts, wp-login.php actions and failed POSTs, ~120 REST routes (index,
   posts/pages/media/terms/users/comments/types/taxonomies/statuses/search/block-types/settings/
   themes/templates/global-styles/navigation/menus …, `_embed`, `_fields`, `_jsonp`, `_envelope`,
   `OPTIONS`, `?rest_route=`), ~110 wp-admin screens, admin-ajax actions, ~55 XML-RPC calls.
2. **Database** (`--db`, default `mysql://root@127.0.0.1:3307/rf_cmp_php`): plain query forms for every
   post/page/attachment/pattern (`?p=`, `?page_id=`, previews, comment feeds, embeds, `&page=2`),
   terms (`?cat=`, `?tag=`, `?post_format=`, paging, feeds), authors, date archives, `replytocom`,
   REST object routes, admin edit screens for posts, terms, users and comments.
3. **URL files** (`--urls`, repeatable), e.g. `env/state/urls.txt` from `rf-cmp.sh urls`.
4. **Crawl** (`--crawl N`, default 150): same-site `a`/`link`/`area` hrefs (relative ones resolved),
   GET form actions, sitemap `<loc>`, feed `<link>` and redirect `Location`s found in anonymous PHP
   responses (never follows `_wpnonce`, logout, delete or trash links).
5. **Admin crawl** (`--crawl-admin N`, default 0, the workflows use 100): wp-admin links found in
   logged-in admin pages (the menus use relative `edit.php?…` links), fetched logged in, serially,
   after the serial phase. Never follows nonce links, state-changing `action=`s, downloads,
   `post-new.php`, `customize.php`, `admin-ajax.php`/`admin-post.php`, updaters.
6. **Writes** (built-in, `--no-writes` to skip): a guest comment through `wp-comments-post.php`,
   REST creates as admin (post, draft page, category, tag, comment), REST update of `users/me`,
   REST delete of comment 1, XML-RPC `wp.newPost`/`wp.newComment`, each followed by reads that
   show the effect (the created post, search, feed, REST lists). They create objects with the next
   auto-increment IDs, so they run last, in order, after both servers saw the same requests.

URL-file format, one request per line (`#` comments):

```
[@anon|@admin|@both] [@serial] [GET|POST|HEAD|OPTIONS|PUT|PATCH|DELETE] <path-or-url> [body]
```

`@anon` (default) = logged out, `@admin` = logged in only, `@both` = both. `@serial` runs the
request in the ordered serial phase. The body is the rest of the line (`\n` escapes); its content
type is guessed (`<?xml`/`<methodCall` → `text/xml`, `{`/`[` → JSON, else form-encoded).
`@write` marks a content-changing request: it runs in the final phase after every other
request, in list order (see Execution).
`{SITE}`, `{SITE_ENC}`, `{SITE_JSON}`, `{HOST}`, `{HOST_ENC}` placeholders expand to each server's
own origin (requests discovered on the PHP side are converted automatically).

### Execution

* `--login USER:PASS` logs in through `wp-login.php` on both servers (test cookie, POST, cookie jar),
  then fetches `admin-ajax.php?action=rest-nonce` so logged-in REST requests carry `X-WP-Nonce`.
  The login exchange itself is part of the report. If the PHP login works, logged-in requests are
  sent even when RustFolio's login failed (they then show up as differences).
* **Shared session** (`--rs-db URL`, the workflows pass it): after both logins, the PHP session is
  copied to RustFolio — its `session_tokens` user meta is written into the RustFolio database and
  RustFolio gets the PHP cookies (names re-hashed with its `COOKIEHASH`) and the PHP REST nonce.
  Both generated `wp-config.php` files use the same keys and salts, so auth cookies, every
  `wp_create_nonce()` value and `X-WP-Nonce` are then byte-identical on both servers and are
  **compared exactly** instead of masked: a wrong nonce action, tick or hash in RustFolio is a
  visible difference. It also makes logged-in comparison possible before RustFolio's
  `wp-login.php` works. `--no-share-session` keeps two independent sessions (logged-in nonces masked).
* Phases: (1) anonymous read-only requests in parallel (`--jobs`, default 4; PHP runs 4 workers)
  plus crawl waves; (2) logged-in, non-GET and `@serial` requests one by one in list order so that
  side effects (auto-drafts, post locks, cookies) happen in the same order on both servers, then
  the admin crawl; (3) `@write` requests in order.
* Each request goes to PHP then RustFolio; no redirects are followed; no `Accept-Encoding`;
  `User-Agent: rf-difftest/0.1`. If a server does not answer, the run aborts (`--force` to continue).

### Normalization (`src/normalize.rs`)

Applied to both sides before comparing:

* origins: `http://127.0.0.1:8083` / `:8091` in plain, JSON-escaped, URL-encoded, double-encoded,
  https and bare `host:port` forms → `{SITE}`, `{SITE_ENC}`, `{HOST}`…; `md5(siteurl)` (`COOKIEHASH`
  in cookie names) → `{COOKIEHASH}`; extra origins with `--php-alias/--rs-alias`;
* nonces — only where they cannot be equal: logged-in responses without a shared session
  (`--mask-nonces` masks everywhere, `--keep-nonces` nowhere). Anonymous nonces (user 0, empty
  session token) and shared-session nonces are deterministic and compared exactly. Masked: values
  of any `*nonce*` key (`_wpnonce=`, `"nonce":`, `data-nonce`, inputs named `*nonce*`,
  `"nonces":{…}` objects, `createNonceMiddleware(…)`), hidden inputs with 10-hex values
  (`_inline_edit`, `_wp_unfiltered_html_comment`), quoted 10-hex JS arguments with letters and
  digits, the `imageEdit.open( ID, "…" )` argument (may be all digits), `X-WP-Nonce` header,
  bodies consisting of a nonce (`--keep-nonces` disables all of this);
* time: unix timestamps within [request − 1 day, request + 8 days] (transient/cron expirations),
  `uniqid()` values (time-prefixed), ISO/MySQL datetimes, XML-RPC `dateTime.iso8601`, HTTP/RFC 2822
  and cookie-style dates (`Tuesday, 08-Dec-26 07:54:08 UTC`, Site Health), admin "F j, Y g:i a" / "Y/m/d at g:i a" strings within the request window (`--now-slack`,
  naive local times ±14 h), "N seconds" durations, Quick Edit/new-post `touch_time` fields;
* random values: oEmbed `data-secret`/`#?secret=`, embed share-dialog `wp_rand()` ids, `data-pw`
  generated passwords, `<kbd>` post-by-email suggestions, `uuid` fields (customizer changesets),
  `antispambot()` entity encoding (only entity runs that decode to an e-mail address),
  `moderation-hash=` of a comment created "now";
* environment: DB names `rf_cmp_{php,rs,val}`, Site Health opcache lines and table rows,
  `<!-- N queries … -->`;
* `Expires` header: future dates become `{NOW+<minutes>m}` (`time() + 600` for moderation links,
  10 days for JS, 1 year for `load-styles.php`), so a wrong offset is still reported;
* cookies: `Set-Cookie` values masked (except `wordpress_test_cookie` and `wp-settings*`), expiry
  reduced to `{PAST}`/`{FUTURE}`, order ignored;
* optional: `--ignore-ver` (all `ver=` values), `--normalize 'REGEX=>REPLACEMENT'` (repeatable).

Headers compared: all except `Date`, `Connection`, `Content-Length`, `Transfer-Encoding`, `Keep-Alive`,
`X-Powered-By`, `Server`, `Content-Encoding`, `Accept-Ranges`; `Vary: Accept-Encoding` is dropped
(added by compressing web servers, not WordPress); `Content-Type` compared case/space-insensitively.
For static files (`Category::Static`) `ETag`, `Last-Modified`, `Cache-Control` and `Expires` are also
ignored (file-system metadata of the two copies). `--ignore-header NAME` (repeatable) ignores more.

### Comparison and report

* Status code; headers (normalized values, repeated headers as lists).
* Body: byte equality after normalization decides the verdict. For the "first diff" and similarity:
  HTML/XML → token diff (tags with normalized attribute quoting, collapsed text, comments, CDATA;
  `script`/`style` raw) showing the first differing tokens with 3 tokens of context and line numbers;
  JSON → structural diff with paths (`$.data[0].title.rendered: … vs …`, missing/extra keys, key
  order); text → line diff; ZIP archives (theme export) → listing of entries (name, CRC-32, size;
  entry timestamps are "now"); other binary → size + md5.
* Ordering-only differences: when the normalized bodies contain the same parts in another order
  (JSON with every array compared as a multiset; markup/text as a multiset of lines) the row is
  flagged `reorder_only` and shown as "order only". This is what MySQL tie ordering looks like
  (rows with equal `orderby` values come back in an unspecified order that differs between two
  copies of a database). It still counts as a difference unless `--allow-reorder` is given
  (`validate` and `matrix val` pass it; RustFolio runs do not, so real ordering bugs stay visible).
* `reports/<timestamp>/summary.md`: totals per category (front, feed, sitemap, rest, login, admin,
  ajax, xmlrpc, static, other), header-difference counts, the most common first differences
  (line numbers stripped, so one missing element shared by 200 pages shows up as one entry with
  count 200: fix these first), and a table (#, auth, request, status
  php/rs, differing headers, body similarity %, first diff, link to the diff). `--only-failures`
  lists only differing rows.
* `summary.json`: same data, machine-readable (incl. JSON diff paths and request bodies).
* `diffs/NNNN-<slug>.diff`: unified diff (php → rs) of the normalized bodies (markup split at tag
  boundaries, JSON pretty-printed), headed by status/header/first-diff lines.
* `--save-bodies`: normalized bodies of differing responses in `bodies/`.
* `--rerun REPORT_DIR` replays only the differing requests of an earlier report (fast iteration).
* Exit status 0 = all identical, 1 = differences, 2 = usage/setup error.

## Validation (PHP vs PHP)

`./rf-cmp.sh validate` serves `rf_cmp_val` (a copy of `rf_cmp_rs`, i.e. exactly what RustFolio gets,
with the port rewritten) with PHP on :8084 and runs the full harness against it
(`--only-failures --allow-reorder`). Every reported difference is a normalization gap.

Current results (2026-12-08, `reports/matrix-20261208-165101/index.md`): crawl 150, admin crawl
100, logged in as admin with a **shared session**, so anonymous *and* logged-in nonces, auth
cookies and `X-WP-Nonce` are compared exactly, plus the write phase:

| theme | permalinks | front | requests | identical | ordering-only | remaining |
|---|---|---|---:|---:|---:|---|
| TT5 | postname | posts | 2235 | 2234 | 3 | theme-export ZIP (entry timestamps; fixed afterwards: ZIPs are compared by entry listing) |
| TT5 | plain | posts | 2005 | 2005 | 0 | |
| TT5 | postname | page | 2234 | 2234 | 3 | |
| TT4 | postname | posts | 2235 | 2235 | 3 | |
| TT4 | date | page | 2237 | 2237 | 0 | |
| TT3 | plain | posts | 2005 | 2004 | 1 | crawled `/wp-json/…?orderby=menu_order` (plain permalinks → home page): tied rows split across page 1/2 differently |
| TT3 | postname | page | 2234 | 2234 | 0 | |

15,385 requests, 15,383 identical (13 of them only up to tie order); the two remaining are the
ZIP export (since fixed, see `validate` run `reports/20261208-172051`: 2235/2235, no ordering-only rows) and one tie split
across pages, which no normalization can undo. Earlier history (masked nonces, report pruned): 14,304/14,304 after fixing cookie-style dates, the `imageEdit` nonce, Site Health
opcache rows and `Expires` offsets.

Tie ordering is not a harness bug: `ORDER BY` on tied values (REST `?orderby=title` with several
untitled posts, categories/tags `orderby=count` with equal counts, `orderby=menu_order` where every
post has 0) may return the tied rows in a different order on two databases. The same can happen
between PHP and RustFolio and is not a RustFolio bug unless it is systematic, which is why
RustFolio runs do not pass `--allow-reorder` by default (add it to `compare` if it gets noisy).

## Running against RustFolio

Nothing has to be registered in the server: the workspace already includes `crates/*`, and the
harness only talks HTTP. Start RustFolio against the comparison database and web root:

```bash
RUSTFOLIO_WEB_ROOT=/var/www/wprust/rustfolio/crates/rf-difftest/env/state/rs-web \
RUSTFOLIO_CONFIG=/var/www/wprust/rustfolio/crates/rf-difftest/env/state/rs-web/wp-config.php \
RUSTFOLIO_LISTEN=127.0.0.1:8091 /path/to/rustfolio
# or: ./rf-cmp.sh serve-rs /path/to/rustfolio   (then theme/permalinks/front/matrix restart it)
./rf-cmp.sh compare                 # or: ./rf-cmp.sh matrix rs
```

A RustFolio started some other way must be restarted after `theme`, `permalinks`, `front`, `reset`
or `build`, because those rewrite `rf_cmp_rs` behind its back (caches).
Runs on 2026-12-08 against the server binary of that day (wave 1 integrated, no theme, REST, login
or admin yet):

* first run (report pruned; before the shared session): 1523 requests, 0 identical, average
  similarity 2.6 %; the RustFolio login failed (`wp-login.php` is a 404), so logged-in requests
  were skipped.
* `reports/20261208-171600` (`./rf-cmp.sh compare`, shared session): 2235 requests — now including
  the 475 wp-admin screens, 28 admin-ajax, the logged-in REST/XML-RPC calls and the writes, all
  sent with RustFolio holding the PHP session although its own login still 404s — 0 identical,
  average similarity 2.1 %. Top first differences: `status 200 vs 404` (457), `301 vs 200` (296,
  canonical redirects), `<html lang="en-US">` vs `<html>` (279 + 118), feeds rendered as HTML.
  `./rf-cmp.sh todo` prints this table for the latest report: it is the to-do list.

## Library API

```rust
use rf_difftest::{run, spec, discover, http, normalize, compare, report, session};
let o = run::parse_args(&args)?;          // or build run::Options yourself
let outcome = run::run(&o)?;               // rows: Vec<report::Row>, report_dir
let n = normalize::Normalizer::new(&[php_base], &[rs_base], Default::default());
let cmp = compare::compare(&n, &fetched_php, &fetched_rs);   // http::Fetched
// session sharing (exact nonces): after Site::login on both sides
session::share_session(&php_site, &rs_site, php_db_url, rs_db_url, "wp_")?;
```

## Tests

`CARGO_TARGET_DIR=target-rf-difftest cargo test -p rf-difftest` — unit tests for every module and an
end-to-end test against two in-process mock servers (login, REST nonce, crawl and admin crawl,
relative links, exact anonymous nonces / masked logged-in nonces, normalization, reports, `--rerun`,
unreachable server). No PHP needed; the session-sharing test uses the dev MySQL on :3307 (scratch
databases `rf_test_difftest_sess_*`) and is skipped when it is down.
