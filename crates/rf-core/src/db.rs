//! `$wpdb` equivalent.
//!
//! All result values are returned as `Option<String>` (NULL → `None`), matching what
//! PHP's mysqli gives WordPress. Placeholders are MySQL `?` (not `%s`/`%d`).
//!
//! ```ignore
//! let rows = ctx.db.get_results(&format!("SELECT ID, post_title FROM {} WHERE post_status = ?", ctx.db.posts()), ("publish",))?;
//! let title = rows[0].s("post_title");
//! ```

use crate::config::Config;
use crate::error::{RfError, RfResult};
use indexmap::IndexMap;
use mysql::prelude::*;
use mysql::{Opts, OptsBuilder, Params, Pool, PoolConstraints, PoolOpts};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Default maximum pool size for [`Db::connect`] (the server passes its worker count to
/// [`Db::connect_with`]). Always clamped to half of the server's `max_connections`.
pub const DEFAULT_POOL_MAX: usize = 64;
/// How long a statement waits for a pooled connection before failing (instead of blocking
/// forever when every connection is busy).
pub const POOL_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);

pub use mysql::Params as DbParams;
pub use mysql::Value as DbValue;

/// One result row: column name → value (NULL is `None`), column order preserved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DbRow(pub IndexMap<String, Option<String>>);

impl DbRow {
    /// Column value as &str ("" for NULL / missing).
    pub fn s(&self, col: &str) -> &str {
        self.0.get(col).and_then(|v| v.as_deref()).unwrap_or("")
    }
    /// Column value (None for NULL / missing).
    pub fn get(&self, col: &str) -> Option<&str> {
        self.0.get(col).and_then(|v| v.as_deref())
    }
    /// Column parsed as u64 (0 if missing / not numeric).
    pub fn u64(&self, col: &str) -> u64 {
        self.s(col).trim().parse().unwrap_or(0)
    }
    /// Column parsed as i64 (0 if missing / not numeric).
    pub fn i64(&self, col: &str) -> i64 {
        self.s(col).trim().parse().unwrap_or(0)
    }
    /// Column parsed as f64.
    pub fn f64(&self, col: &str) -> f64 {
        self.s(col).trim().parse().unwrap_or(0.0)
    }
    pub fn has(&self, col: &str) -> bool {
        self.0.contains_key(col)
    }
    /// Value of the first column.
    pub fn first(&self) -> Option<&str> {
        self.0.values().next().and_then(|v| v.as_deref())
    }
    /// Convert to a JSON object of strings / nulls (like `(object) $row`).
    pub fn to_value(&self) -> crate::Value {
        let mut m = serde_json::Map::new();
        for (k, v) in &self.0 {
            m.insert(k.clone(), v.clone().map(crate::Value::String).unwrap_or(crate::Value::Null));
        }
        crate::Value::Object(m)
    }
}

#[derive(Debug, Default)]
struct DbStats {
    queries: AtomicU64,
    /// Statements retried on a fresh connection after a connectivity error.
    retries: AtomicU64,
}

/// Database handle; cheap to clone (wraps a connection pool).
#[derive(Clone)]
pub struct Db {
    pool: Pool,
    /// Table prefix (`$table_prefix`), e.g. `wp_`.
    pub prefix: String,
    pub charset: String,
    pub collate: String,
    /// `CUSTOM_USER_TABLE` (full table name, used verbatim instead of `{prefix}users`).
    pub custom_user_table: Option<String>,
    /// `CUSTOM_USER_META_TABLE` (full table name, used verbatim instead of `{prefix}usermeta`).
    pub custom_user_meta_table: Option<String>,
    stats: Arc<DbStats>,
    /// Effective maximum pool size.
    pool_max: usize,
}

/// `wpdb::set_sql_mode()`: removes WordPress' incompatible modes (`NO_ZERO_DATE`,
/// `ONLY_FULL_GROUP_BY`, `STRICT_TRANS_TABLES`, `STRICT_ALL_TABLES`, `TRADITIONAL`, `ANSI`)
/// and, beyond WordPress, `NO_BACKSLASH_ESCAPES`: `esc_sql()` escapes with backslashes,
/// which that mode would turn into literal characters (03 S-09).
pub const SQL_MODE_FIX: &str = "SET SESSION sql_mode = TRIM(BOTH ',' FROM \
REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(CONCAT(',', @@SESSION.sql_mode, ','), \
',NO_ZERO_DATE,', ','), ',ONLY_FULL_GROUP_BY,', ','), ',STRICT_TRANS_TABLES,', ','), \
',STRICT_ALL_TABLES,', ','), ',TRADITIONAL,', ','), ',ANSI,', ','), ',NO_BACKSLASH_ESCAPES,', ','))";

fn mysql_value_to_string(v: &mysql::Value) -> Option<String> {
    use mysql::Value::*;
    match v {
        NULL => None,
        Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
        Int(i) => Some(i.to_string()),
        UInt(u) => Some(u.to_string()),
        Float(f) => Some(crate::php::float_to_string(*f as f64)),
        Double(f) => Some(crate::php::float_to_string(*f)),
        Date(y, mo, d, h, mi, s, _us) => Some(format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")),
        Time(neg, d, h, mi, s, _us) => {
            let hours = *d * 24 + *h as u32;
            Some(format!("{}{hours:02}:{mi:02}:{s:02}", if *neg { "-" } else { "" }))
        }
    }
}

fn row_to_dbrow(row: mysql::Row) -> DbRow {
    let cols = row.columns();
    let mut m = IndexMap::with_capacity(cols.len());
    for (i, c) in cols.iter().enumerate() {
        let v = row.as_ref(i).and_then(mysql_value_to_string);
        m.insert(c.name_str().into_owned(), v);
    }
    DbRow(m)
}

impl Db {
    /// Connect using wp-config settings (pool of at most [`DEFAULT_POOL_MAX`] connections).
    /// Applies `SET NAMES` and WordPress' sql_mode fix.
    pub fn connect(cfg: &Config) -> RfResult<Db> {
        Db::connect_with(cfg, DEFAULT_POOL_MAX)
    }

    /// [`Db::connect`] with a maximum pool size (the server uses its worker count, so every
    /// worker can hold one connection). The size is clamped to half of the server's
    /// `max_connections`, leaving room for other clients (wp-cli, backups, a PHP site).
    ///
    /// Connections are not pinged before each statement (`COM_PING` doubled the round trips);
    /// a statement that fails with a connectivity error (a connection the server closed
    /// while idle, a server restart) is retried once on a verified connection.
    pub fn connect_with(cfg: &Config, pool_max: usize) -> RfResult<Db> {
        let names = if cfg.db_collate.is_empty() {
            format!("SET NAMES {}", cfg.db_charset)
        } else {
            format!("SET NAMES {} COLLATE {}", cfg.db_charset, cfg.db_collate)
        };
        let build = |max: usize| -> RfResult<Pool> {
            let constraints = PoolConstraints::new(1, max.max(1)).ok_or_else(|| RfError::other("invalid pool size"))?;
            let mut b = OptsBuilder::new()
                .user(Some(cfg.db_user.clone()))
                .pass(Some(cfg.db_password.clone()))
                .db_name(Some(cfg.db_name.clone()))
                .init(vec![names.clone(), SQL_MODE_FIX.to_string()])
                .pool_opts(
                    PoolOpts::default()
                        .with_constraints(constraints)
                        .with_reset_connection(false)
                        .with_check_health(false),
                );
            if let Some(sock) = &cfg.db_socket {
                b = b.socket(Some(sock.clone())).ip_or_hostname(Some("localhost"));
            } else {
                b = b.ip_or_hostname(Some(cfg.db_host.clone())).tcp_port(cfg.db_port);
            }
            Ok(Pool::new(Opts::from(b))?)
        };
        let mut pool_max = pool_max.max(1);
        let mut pool = build(pool_max)?;
        let max_connections: Option<u64> =
            pool.try_get_conn(POOL_ACQUIRE_TIMEOUT)?.query_first("SELECT @@max_connections").ok().flatten();
        if let Some(mc) = max_connections {
            let cap = ((mc / 2) as usize).max(1);
            if pool_max > cap {
                tracing::info!("DB pool size {pool_max} clamped to {cap} (max_connections = {mc})");
                pool_max = cap;
                pool = build(pool_max)?;
            }
        }
        Ok(Db {
            pool,
            prefix: cfg.table_prefix.clone(),
            charset: cfg.db_charset.clone(),
            collate: cfg.db_collate.clone(),
            custom_user_table: cfg.constant("CUSTOM_USER_TABLE").map(str::to_string),
            custom_user_meta_table: cfg.constant("CUSTOM_USER_META_TABLE").map(str::to_string),
            stats: Arc::new(DbStats::default()),
            pool_max,
        })
    }

    /// The effective maximum number of pooled connections.
    pub fn pool_max(&self) -> usize {
        self.pool_max
    }

    /// Prefixed table name: `db.t("posts")` → `wp_posts`.
    pub fn t(&self, name: &str) -> String {
        format!("{}{}", self.prefix, name)
    }
    pub fn posts(&self) -> String { self.t("posts") }
    pub fn postmeta(&self) -> String { self.t("postmeta") }
    pub fn options(&self) -> String { self.t("options") }
    /// `$wpdb->users`: `CUSTOM_USER_TABLE` when defined (see `wpdb::tables()`), else
    /// `{prefix}users`.
    pub fn users(&self) -> String {
        self.custom_user_table.clone().unwrap_or_else(|| self.t("users"))
    }
    /// `$wpdb->usermeta`: `CUSTOM_USER_META_TABLE` when defined, else `{prefix}usermeta`.
    pub fn usermeta(&self) -> String {
        self.custom_user_meta_table.clone().unwrap_or_else(|| self.t("usermeta"))
    }
    pub fn terms(&self) -> String { self.t("terms") }
    pub fn term_taxonomy(&self) -> String { self.t("term_taxonomy") }
    pub fn term_relationships(&self) -> String { self.t("term_relationships") }
    pub fn termmeta(&self) -> String { self.t("termmeta") }
    pub fn comments(&self) -> String { self.t("comments") }
    pub fn commentmeta(&self) -> String { self.t("commentmeta") }
    pub fn links(&self) -> String { self.t("links") }

    fn conn(&self) -> RfResult<mysql::PooledConn> {
        self.pool.try_get_conn(POOL_ACQUIRE_TIMEOUT).map_err(RfError::from)
    }

    /// Return a broken connection without putting it back into the pool: forcing a reset on
    /// return makes the pool's cleanup fail on a dead socket, which drops it and frees its slot.
    fn discard(mut c: mysql::PooledConn) {
        c.reset_connection(true);
        drop(c);
    }

    /// A pooled connection that answered a `COM_PING` (dead ones are discarded: after a
    /// server restart every idle connection in the pool is dead).
    fn verified_conn(&self) -> RfResult<mysql::PooledConn> {
        for _ in 0..=self.pool_max {
            let mut c = self.conn()?;
            if c.as_mut().ping().is_ok() {
                return Ok(c);
            }
            Db::discard(c);
        }
        self.conn()
    }

    /// Run `f` on a pooled connection; on a connectivity error retry once on a verified
    /// connection (replaces the per-statement `COM_PING` health check).
    fn run<T>(&self, mut f: impl FnMut(&mut mysql::PooledConn) -> mysql::Result<T>) -> RfResult<T> {
        let mut c = self.conn()?;
        match f(&mut c) {
            Err(e) if e.is_connectivity_error() => {
                Db::discard(c);
                self.stats.retries.fetch_add(1, Ordering::Relaxed);
                tracing::debug!("database connection lost ({e}); retrying on a new connection");
                let mut c = self.verified_conn()?;
                f(&mut c).map_err(RfError::from)
            }
            r => r.map_err(RfError::from),
        }
    }

    /// Statements retried after a connectivity error.
    pub fn num_retries(&self) -> u64 {
        self.stats.retries.load(Ordering::Relaxed)
    }

    fn count(&self) {
        self.stats.queries.fetch_add(1, Ordering::Relaxed);
    }
    /// Total queries run through this pool (`$wpdb->num_queries`).
    pub fn num_queries(&self) -> u64 {
        self.stats.queries.load(Ordering::Relaxed)
    }

    /// `$wpdb->get_results()`.
    pub fn get_results<P: Into<Params>>(&self, sql: &str, params: P) -> RfResult<Vec<DbRow>> {
        self.count();
        let params: Params = params.into();
        let rows: Vec<mysql::Row> = self.run(|c| {
            if matches!(params, Params::Empty) { c.query(sql) } else { c.exec(sql, params.clone()) }
        })?;
        Ok(rows.into_iter().map(row_to_dbrow).collect())
    }

    /// `$wpdb->get_row()` — first row or None.
    pub fn get_row<P: Into<Params>>(&self, sql: &str, params: P) -> RfResult<Option<DbRow>> {
        Ok(self.get_results(sql, params)?.into_iter().next())
    }

    /// `$wpdb->get_var()` — first column of first row.
    pub fn get_var<P: Into<Params>>(&self, sql: &str, params: P) -> RfResult<Option<String>> {
        Ok(self.get_row(sql, params)?.and_then(|r| r.first().map(str::to_string)))
    }

    /// `$wpdb->get_col()` — first column of every row (NULLs skipped).
    pub fn get_col<P: Into<Params>>(&self, sql: &str, params: P) -> RfResult<Vec<String>> {
        Ok(self.get_results(sql, params)?.into_iter().filter_map(|r| r.first().map(str::to_string)).collect())
    }

    /// `$wpdb->query()` for statements; returns affected rows.
    pub fn query<P: Into<Params>>(&self, sql: &str, params: P) -> RfResult<u64> {
        Ok(self.execute(sql, params)?.0)
    }

    /// Run a statement and return (affected_rows, last_insert_id).
    pub fn execute<P: Into<Params>>(&self, sql: &str, params: P) -> RfResult<(u64, u64)> {
        self.count();
        let params: Params = params.into();
        self.run(|c| {
            if matches!(params, Params::Empty) {
                c.query_drop(sql)?;
            } else {
                c.exec_drop(sql, params.clone())?;
            }
            Ok((c.affected_rows(), c.last_insert_id()))
        })
    }

    /// `$wpdb->insert()`; returns insert id. `table` is the full (prefixed) name.
    pub fn insert(&self, table: &str, data: &[(&str, DbValue)]) -> RfResult<u64> {
        self.insert_or_replace("INSERT", table, data)
    }
    /// `$wpdb->replace()`; returns insert id.
    pub fn replace(&self, table: &str, data: &[(&str, DbValue)]) -> RfResult<u64> {
        self.insert_or_replace("REPLACE", table, data)
    }
    fn insert_or_replace(&self, verb: &str, table: &str, data: &[(&str, DbValue)]) -> RfResult<u64> {
        let cols: Vec<String> = data.iter().map(|(c, _)| format!("`{c}`")).collect();
        let ph: Vec<&str> = data.iter().map(|_| "?").collect();
        let sql = format!("{verb} INTO `{table}` ({}) VALUES ({})", cols.join(","), ph.join(","));
        let vals: Vec<DbValue> = data.iter().map(|(_, v)| v.clone()).collect();
        let params = if vals.is_empty() { Params::Empty } else { Params::Positional(vals) };
        Ok(self.execute(&sql, params)?.1)
    }

    /// `$wpdb->update()`; returns affected rows.
    pub fn update(&self, table: &str, data: &[(&str, DbValue)], wh: &[(&str, DbValue)]) -> RfResult<u64> {
        if data.is_empty() {
            return Ok(0);
        }
        let sets: Vec<String> = data.iter().map(|(c, _)| format!("`{c}` = ?")).collect();
        let (where_sql, mut wvals) = where_clause(wh);
        let mut vals: Vec<DbValue> = data.iter().map(|(_, v)| v.clone()).collect();
        vals.append(&mut wvals);
        let sql = format!("UPDATE `{table}` SET {} WHERE {where_sql}", sets.join(", "));
        self.query(&sql, Params::Positional(vals))
    }

    /// `$wpdb->delete()`; returns affected rows.
    pub fn delete(&self, table: &str, wh: &[(&str, DbValue)]) -> RfResult<u64> {
        let (where_sql, vals) = where_clause(wh);
        let sql = format!("DELETE FROM `{table}` WHERE {where_sql}");
        let params = if vals.is_empty() { Params::Empty } else { Params::Positional(vals) };
        self.query(&sql, params)
    }

    /// Run a closure on one dedicated connection (for transactions / LAST_INSERT_ID / FOUND_ROWS()).
    /// The connection is verified with a `COM_PING` first, since the closure cannot be retried.
    pub fn with_conn<T>(&self, f: impl FnOnce(&mut mysql::PooledConn) -> RfResult<T>) -> RfResult<T> {
        let mut c = self.verified_conn()?;
        f(&mut c)
    }

    /// Run a SELECT with `SQL_CALC_FOUND_ROWS` and return (rows, FOUND_ROWS()) on one connection.
    pub fn get_results_with_found_rows<P: Into<Params>>(&self, sql: &str, params: P) -> RfResult<(Vec<DbRow>, u64)> {
        self.count();
        self.count();
        let params: Params = params.into();
        let (rows, found) = self.run(|c| {
            let rows: Vec<mysql::Row> =
                if matches!(params, Params::Empty) { c.query(sql)? } else { c.exec(sql, params.clone())? };
            let found: Option<u64> = c.query_first("SELECT FOUND_ROWS()")?;
            Ok((rows, found))
        })?;
        Ok((rows.into_iter().map(row_to_dbrow).collect(), found.unwrap_or(0)))
    }

    /// `$wpdb->get_charset_collate()`.
    pub fn charset_collate(&self) -> String {
        let mut s = String::new();
        if !self.charset.is_empty() {
            s.push_str(&format!("DEFAULT CHARACTER SET {}", self.charset));
        }
        let collate = if self.collate.is_empty() && self.charset == "utf8mb4" {
            "utf8mb4_unicode_520_ci".to_string()
        } else {
            self.collate.clone()
        };
        if !collate.is_empty() {
            s.push_str(&format!(" COLLATE {collate}"));
        }
        s
    }

    /// Server version string.
    pub fn db_version(&self) -> RfResult<String> {
        Ok(self.get_var("SELECT VERSION()", ())?.unwrap_or_default())
    }
}

fn where_clause(wh: &[(&str, DbValue)]) -> (String, Vec<DbValue>) {
    let mut parts = Vec::new();
    let mut vals = Vec::new();
    for (c, v) in wh {
        if matches!(v, DbValue::NULL) {
            parts.push(format!("`{c}` IS NULL"));
        } else {
            parts.push(format!("`{c}` = ?"));
            vals.push(v.clone());
        }
    }
    if parts.is_empty() {
        parts.push("1=1".into());
    }
    (parts.join(" AND "), vals)
}

/// `$wpdb->esc_like()`.
pub fn esc_like(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | '_' | '%') {
            o.push('\\');
        }
        o.push(ch);
    }
    o
}

/// Build `?,?,?` for IN lists.
pub fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

/// Convert a slice of displayable values into positional params.
pub fn params<T: Into<DbValue> + Clone>(v: &[T]) -> Params {
    if v.is_empty() {
        Params::Empty
    } else {
        Params::Positional(v.iter().cloned().map(Into::into).collect())
    }
}
