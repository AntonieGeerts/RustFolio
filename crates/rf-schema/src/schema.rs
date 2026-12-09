//! Port of `wp_get_db_schema()` (wp-admin/includes/schema.php) and the `$wpdb->tables()`
//! table lists.

use crate::schema_sql::{
    BLOG_TABLES, MS_GLOBAL_TABLES, USERMETA_TABLE, USERS_MULTI_TABLE, USERS_SINGLE_TABLE,
};
use rf_core::Db;

/// Maximum index length in characters for utf8mb4 columns (`$max_index_length` in
/// `wp_get_db_schema()`): indexes are limited to 767 bytes, and utf8mb4 uses 4 bytes per
/// character, so floor(767/4) = 191.
pub const MAX_INDEX_LENGTH: u32 = 191;

/// Which set of tables `wp_get_db_schema()` returns SQL for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaScope {
    /// `'all'` — global tables followed by blog tables (plus multisite global tables when multisite).
    All,
    /// `'global'` — users + usermeta (plus multisite global tables when multisite).
    Global,
    /// `'ms_global'` — blogs, blogmeta, registration_log, site, sitemeta, signups.
    MsGlobal,
    /// `'blog'` — the per-site tables.
    Blog,
}

impl SchemaScope {
    /// Parse a PHP scope string; unknown values fall back to `All` like the PHP `default:` case.
    pub fn parse(s: &str) -> SchemaScope {
        match s {
            "blog" => SchemaScope::Blog,
            "global" => SchemaScope::Global,
            "ms_global" => SchemaScope::MsGlobal,
            _ => SchemaScope::All,
        }
    }
    /// The PHP spelling of this scope.
    pub fn as_str(self) -> &'static str {
        match self {
            SchemaScope::All => "all",
            SchemaScope::Global => "global",
            SchemaScope::MsGlobal => "ms_global",
            SchemaScope::Blog => "blog",
        }
    }
}

/// Table names (unprefixed) of the per-site tables, in `wpdb::$tables` order.
pub const BLOG_TABLE_NAMES: [&str; 10] = [
    "posts",
    "comments",
    "links",
    "options",
    "postmeta",
    "terms",
    "term_taxonomy",
    "term_relationships",
    "termmeta",
    "commentmeta",
];

/// Global table names (`wpdb::$global_tables`).
pub const GLOBAL_TABLE_NAMES: [&str; 2] = ["users", "usermeta"];

/// Multisite global table names (`wpdb::$ms_global_tables`).
pub const MS_GLOBAL_TABLE_NAMES: [&str; 6] = [
    "blogs",
    "blogmeta",
    "signups",
    "site",
    "sitemeta",
    "registration_log",
];

/// `$wpdb->tables( $scope )` for a single site: prefixed table names.
///
/// * `"all"` → blog tables + global tables (+ ms global when `is_multisite`)
/// * `"blog"` → blog tables
/// * `"global"` → global tables (+ ms global when `is_multisite`)
/// * `"ms_global"` → ms global tables
pub fn wpdb_tables(db: &Db, scope: &str, is_multisite: bool) -> Vec<String> {
    let mut names: Vec<&str> = Vec::new();
    match scope {
        "blog" => names.extend(BLOG_TABLE_NAMES),
        "global" => {
            names.extend(GLOBAL_TABLE_NAMES);
            if is_multisite {
                names.extend(MS_GLOBAL_TABLE_NAMES);
            }
        }
        "ms_global" => names.extend(MS_GLOBAL_TABLE_NAMES),
        _ => {
            names.extend(BLOG_TABLE_NAMES);
            names.extend(GLOBAL_TABLE_NAMES);
            if is_multisite {
                names.extend(MS_GLOBAL_TABLE_NAMES);
            }
        }
    }
    // wpdb::tables(): `CUSTOM_USER_TABLE` / `CUSTOM_USER_META_TABLE` replace the
    // prefixed user tables.
    names
        .into_iter()
        .map(|n| match n {
            "users" => db.users(),
            "usermeta" => db.usermeta(),
            n => db.t(n),
        })
        .collect()
}

/// Expand `{table}`, `{max_index_length}` and `{charset_collate}` placeholders of a raw
/// schema template.
fn expand(template: &str, prefix: &str, charset_collate: &str) -> String {
    expand_with(template, prefix, charset_collate, None)
}

/// [`expand`] with explicit names for `{users}` / `{usermeta}` (`$wpdb->users` /
/// `$wpdb->usermeta`, which honour `CUSTOM_USER_TABLE` / `CUSTOM_USER_META_TABLE`).
fn expand_with(
    template: &str,
    prefix: &str,
    charset_collate: &str,
    user_tables: Option<(&str, &str)>,
) -> String {
    let mut out = String::with_capacity(template.len() + 256);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) => {
                let name = &after[..end];
                match name {
                    "max_index_length" => out.push_str(&MAX_INDEX_LENGTH.to_string()),
                    "charset_collate" => out.push_str(charset_collate),
                    "users" if user_tables.is_some() => {
                        out.push_str(user_tables.map(|u| u.0).unwrap_or_default())
                    }
                    "usermeta" if user_tables.is_some() => {
                        out.push_str(user_tables.map(|u| u.1).unwrap_or_default())
                    }
                    t => {
                        out.push_str(prefix);
                        out.push_str(t);
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// `wp_get_db_schema( $scope )` — the SQL needed to create the requested tables, byte for
/// byte as WordPress 7.1.5 generates it (table names use `db.prefix`; the user tables are
/// `$wpdb->users` / `$wpdb->usermeta`, i.e. `CUSTOM_USER_TABLE` / `CUSTOM_USER_META_TABLE`
/// when defined; the charset clause is
/// `$wpdb->get_charset_collate()` = [`Db::charset_collate`]).
///
/// `is_multisite` mirrors `is_multisite() || WP_INSTALLING_NETWORK`: it selects the multisite
/// users table (with `spam`/`deleted` columns) and appends the multisite global tables to
/// the `all`/`global` scopes. RustFolio is single-site, so callers normally pass `false`.
pub fn wp_get_db_schema(db: &Db, scope: SchemaScope, is_multisite: bool) -> String {
    let (users, usermeta) = (db.users(), db.usermeta());
    schema_sql(
        &db.prefix,
        &db.charset_collate(),
        scope,
        is_multisite,
        Some((&users, &usermeta)),
    )
}

/// [`wp_get_db_schema`] for an explicit table prefix and charset/collate clause (no DB needed).
pub fn wp_get_db_schema_for(
    prefix: &str,
    charset_collate: &str,
    scope: SchemaScope,
    is_multisite: bool,
) -> String {
    schema_sql(prefix, charset_collate, scope, is_multisite, None)
}

/// [`wp_get_db_schema_for`] with optional explicit user table names.
fn schema_sql(
    prefix: &str,
    charset_collate: &str,
    scope: SchemaScope,
    is_multisite: bool,
    user_tables: Option<(&str, &str)>,
) -> String {
    let cc = charset_collate;
    let blog_tables = expand(BLOG_TABLES, prefix, cc);
    let users = if is_multisite {
        USERS_MULTI_TABLE
    } else {
        USERS_SINGLE_TABLE
    };
    let global_tables = format!(
        "{}{}",
        expand_with(users, prefix, cc, user_tables),
        expand_with(USERMETA_TABLE, prefix, cc, user_tables)
    );
    let ms_global_tables = expand(MS_GLOBAL_TABLES, prefix, cc);
    match scope {
        SchemaScope::Blog => blog_tables,
        SchemaScope::Global => {
            let mut q = global_tables;
            if is_multisite {
                q.push_str(&ms_global_tables);
            }
            q
        }
        SchemaScope::MsGlobal => ms_global_tables,
        SchemaScope::All => {
            let mut q = global_tables;
            q.push_str(&blog_tables);
            if is_multisite {
                q.push_str(&ms_global_tables);
            }
            q
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_parse_roundtrip() {
        for s in ["all", "global", "ms_global", "blog"] {
            assert_eq!(SchemaScope::parse(s).as_str(), s);
        }
        assert_eq!(SchemaScope::parse("whatever"), SchemaScope::All);
    }

    const CC: &str = "DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci";

    #[test]
    fn schema_matches_php_fixtures() {
        // The ms_global fixture was captured on a single site, where `$wpdb->blogs` etc. are empty.
        let unnamed = regex::Regex::new(r"CREATE TABLE wp_\w+ \(").unwrap();
        for (scope, file) in [
            (
                SchemaScope::All,
                include_str!("../tests/fixtures/schema_all.sql"),
            ),
            (
                SchemaScope::Global,
                include_str!("../tests/fixtures/schema_global.sql"),
            ),
            (
                SchemaScope::Blog,
                include_str!("../tests/fixtures/schema_blog.sql"),
            ),
            (
                SchemaScope::MsGlobal,
                include_str!("../tests/fixtures/schema_ms_global.sql"),
            ),
        ] {
            let mut mine = wp_get_db_schema_for("wp_", CC, scope, false);
            if scope == SchemaScope::MsGlobal {
                mine = unnamed.replace_all(&mine, "CREATE TABLE  (").into_owned();
            }
            assert_eq!(mine, file, "scope {}", scope.as_str());
        }
    }

    #[test]
    fn schema_uses_prefix_and_index_length() {
        let s = wp_get_db_schema_for("xy_", "", SchemaScope::Blog, false);
        assert!(s.starts_with("CREATE TABLE xy_termmeta (\n"));
        assert!(s.contains("KEY post_name (post_name(191)),"));
        assert!(s.contains(") ;\nCREATE TABLE xy_terms"));
        let ms = wp_get_db_schema_for("wp_", CC, SchemaScope::All, true);
        assert!(ms.contains("\tspam tinyint(2) NOT NULL default '0',"));
        assert!(ms.contains("CREATE TABLE wp_signups ("));
    }
}
