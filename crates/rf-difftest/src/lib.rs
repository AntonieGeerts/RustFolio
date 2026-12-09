//! rf-difftest — differential testing of RustFolio against PHP WordPress.
//!
//! A dev tool (not linked into the server). It sends identical requests to a PHP WordPress
//! and to RustFolio serving copies of the same database, normalizes the volatile parts of the
//! responses (host/port, nonces, "now" timestamps, cookies, random ids …) and compares status
//! codes, headers and bodies (HTML/XML token diff, JSON structural diff, text line diff).
//! Reports go to `crates/rf-difftest/reports/<timestamp>/` (`summary.md`, `summary.json`,
//! `diffs/*.diff`).
//!
//! The environment (deterministic demo site, PHP server, RustFolio web root/config) is built
//! by `env/rf-cmp.sh`; see `README.md`.
//!
//! Modules:
//! * [`spec`] — request specifications and the URL-file format.
//! * [`discover`] — built-in request list, database-derived requests, link extraction (crawl).
//! * [`http`] — HTTP client per server (cookie jar, wp-login.php login, REST nonce).
//! * [`normalize`] — normalization rules.
//! * [`tokenize`] — forgiving HTML/XML tokenizer.
//! * [`compare`] — status/header/body comparison, unified diffs.
//! * [`report`] — Markdown/JSON report writer.
//! * [`session`] — sharing the PHP login session with RustFolio (exact nonce comparison).
//! * [`run`] — CLI parsing and orchestration (`rf_difftest::run::main_with_args`).

pub mod compare;
pub mod discover;
pub mod http;
pub mod normalize;
pub mod report;
pub mod run;
pub mod session;
pub mod spec;
pub mod tokenize;
