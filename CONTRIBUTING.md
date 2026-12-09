# Contributing to RustFolio

Thanks for your interest! RustFolio is a Rust re-implementation of WordPress 7.1.5. Bug reports
(especially "RustFolio renders/answers this differently from WordPress"), fixes, ported features
and test cases are all welcome.

## Ground rules

* **WordPress is the specification.** Port behaviour faithfully from the WordPress 7.1.5 PHP
  source: same function semantics, hook names and arguments, option names, markup and defaults.
  Keep WordPress' names (`wp_insert_post`, `esc_html` …) and name the ported PHP function in each
  doc comment. Read [ARCHITECTURE.md](ARCHITECTURE.md) first.
* **Compatibility is the contract.** Existing WordPress databases, URLs, block themes and REST /
  XML-RPC clients must keep working. Changes that alter output on purpose (hardening, new
  features, branding) must be switchable and off in parity mode (`RUSTFOLIO_BRANDING` false /
  `RUSTFOLIO_PARITY` true), so the differential tests stay byte-identical; see
  [docs/roadmap/00-ROADMAP.md](docs/roadmap/00-ROADMAP.md) §2.
* No `unsafe` (forbidden workspace-wide), no panics on bad input in request paths, no new
  dependency without a reason (`cargo deny check` must pass).
* Licence: contributions are accepted under GPL-2.0-or-later (the project's licence).

## Building and checking

```bash
cargo build -p rustfolio                       # debug server binary
cargo clippy --workspace --all-targets -- -D warnings
scripts/test-offline.sh                        # the tests CI runs (no database needed)
cargo deny check                               # advisories, licences, sources
```

Run a local server against a scratch database with the setup wizard:

```bash
RUSTFOLIO_LISTEN=127.0.0.1:8090 cargo run -p rustfolio
```

The code base is not fully `rustfmt`-formatted yet (CI reports it as a warning); format the code
you touch with `cargo fmt` and keep unrelated reformatting out of functional changes.

## The full test environment

Many tests compare RustFolio with real PHP WordPress. They need:

| What | Where |
|---|---|
| MySQL 8 | `127.0.0.1:3307`, user `wp` / password `wp` with rights to create `rf_test_*` databases |
| Reference install | database `wp_ref`: a pristine WordPress 7.1.5 install (admin / admin) made by PHP WordPress, served at `http://127.0.0.1:8081` |
| PHP oracle | `/var/www/wprust/reference/wp-php '<php code>'`: runs PHP inside a loaded WordPress (`RF_WP_DB=<db>` selects the database) |
| WordPress source | `/var/www/wprust/wordpress` (pristine 7.1.5, read-only) |

`rf_core::testing::test_builder("rf_test_<crate>_<name>")` clones `wp_ref` into a scratch
database per test. Tests skip themselves when MySQL or the oracle is missing, except the few
listed in [`scripts/test-offline.sh`](scripts/test-offline.sh). With the environment running,
`cargo test --workspace` runs everything (use a separate `CARGO_TARGET_DIR` per parallel job).
These paths are the maintainer's development layout; making the environment portable (a
container with the reference install and the oracle) is planned.

### Differential testing

[`crates/rf-difftest`](crates/rf-difftest/README.md) serves the same generated site from PHP
WordPress and from RustFolio and compares every response. A change must not make any
currently-identical response differ:

```bash
cd crates/rf-difftest/env
./rf-cmp.sh build && ./rf-cmp.sh serve && ./rf-cmp.sh serve-rs && ./rf-cmp.sh compare
```

## Pull requests

* One topic per PR; describe what WordPress does and what RustFolio did before.
* Add a test, ideally with the expected value taken from PHP WordPress.
* CI (clippy, tests, cargo-deny, Docker build) must be green.
* Security issues: do not open a public issue, see [SECURITY.md](SECURITY.md).
