//! DB layer: no per-statement ping, retry on a dead connection, pool sizing, sql_mode.
//! Read-only against `wp_ref` (only `SELECT`s and `KILL` of the test's own connection).

use rf_core::Db;
use rf_core::db::SQL_MODE_FIX;
use rf_core::testing::{REFERENCE_DB, test_config};

fn db(max: usize) -> Option<Db> {
    match Db::connect_with(&test_config(REFERENCE_DB), max) {
        Ok(d) => Some(d),
        Err(e) => {
            eprintln!("SKIP: dev MySQL not available: {e}");
            None
        }
    }
}

#[test]
fn retries_once_on_a_killed_connection() {
    let Some(d) = db(1) else { return };
    let other = db(1).unwrap();
    let id = d.get_var("SELECT CONNECTION_ID()", ()).unwrap().unwrap();
    other.query(&format!("KILL {id}"), ()).unwrap();
    // The pool's only connection is dead now; the statement must still succeed.
    let v = d.get_var("SELECT 41 + 1", ()).unwrap();
    assert_eq!(v.as_deref(), Some("42"));
    assert_eq!(d.num_retries(), 1);
    let id2 = d.get_var("SELECT CONNECTION_ID()", ()).unwrap().unwrap();
    assert_ne!(id, id2);
    assert_eq!(d.num_retries(), 1);
    // Writes / with_conn work on the replacement connection too.
    let one: Option<u64> = d
        .with_conn(|c| {
            use mysql::prelude::Queryable;
            Ok(c.query_first("SELECT 1")?)
        })
        .unwrap();
    assert_eq!(one, Some(1));
}

#[test]
fn pool_is_clamped_to_half_of_max_connections() {
    let Some(d) = db(100_000) else { return };
    let mc: usize = d.get_var("SELECT @@max_connections", ()).unwrap().unwrap().parse().unwrap();
    assert_eq!(d.pool_max(), mc / 2);
    let Some(d) = db(3) else { return };
    assert_eq!(d.pool_max(), 3);
}

#[test]
fn session_sql_mode_drops_incompatible_modes() {
    let Some(d) = db(1) else { return };
    let mode = d.get_var("SELECT @@SESSION.sql_mode", ()).unwrap().unwrap_or_default();
    for bad in ["NO_ZERO_DATE", "ONLY_FULL_GROUP_BY", "STRICT_TRANS_TABLES", "STRICT_ALL_TABLES", "TRADITIONAL", "ANSI", "NO_BACKSLASH_ESCAPES"] {
        assert!(!mode.split(',').any(|m| m == bad), "{bad} in {mode}");
    }
    // A server configured with NO_BACKSLASH_ESCAPES: the connect-time fix removes it, so
    // backslash escaping (esc_sql) keeps working.
    d.query("SET SESSION sql_mode = 'NO_BACKSLASH_ESCAPES,STRICT_ALL_TABLES,ANSI_QUOTES,NO_ZERO_DATE'", ()).unwrap();
    assert_eq!(d.get_var("SELECT 'a\\'b'", ()).ok().flatten(), None, "backslash is literal in that mode");
    d.query(SQL_MODE_FIX, ()).unwrap();
    assert_eq!(d.get_var("SELECT @@SESSION.sql_mode", ()).unwrap().as_deref(), Some("ANSI_QUOTES"));
    assert_eq!(d.get_var("SELECT 'a\\'b'", ()).unwrap().as_deref(), Some("a'b"));
}
