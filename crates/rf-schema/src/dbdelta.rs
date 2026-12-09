//! Port of `dbDelta()` (wp-admin/includes/upgrade.php): compares `CREATE TABLE` statements
//! with the live database and creates missing tables, adds missing columns, changes column
//! types/defaults and adds missing indexes.

use crate::schema::{SchemaScope, wp_get_db_schema};
use crate::util::{db_server_info, db_version, version_compare};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use regex::bytes::Regex as BytesRegex;
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, DbRow, Value};

/// Input for [`db_delta_map`]: what PHP's `$queries` argument may be.
#[derive(Debug, Clone)]
pub enum DbDeltaQueries {
    /// `''`, `'all'`, `'blog'`, `'global'` or `'ms_global'`: use `wp_get_db_schema()`.
    Scope(SchemaScope),
    /// A string of `;`-separated queries.
    Sql(String),
    /// An array of queries.
    List(Vec<String>),
}

impl From<&str> for DbDeltaQueries {
    /// Mirrors `in_array( $queries, array( '', 'all', 'blog', 'global', 'ms_global' ), true )`.
    fn from(s: &str) -> Self {
        match s {
            "" | "all" => DbDeltaQueries::Scope(SchemaScope::All),
            "blog" => DbDeltaQueries::Scope(SchemaScope::Blog),
            "global" => DbDeltaQueries::Scope(SchemaScope::Global),
            "ms_global" => DbDeltaQueries::Scope(SchemaScope::MsGlobal),
            sql => DbDeltaQueries::Sql(sql.to_string()),
        }
    }
}

/// Key of PHP's `$cqueries` array: table names for `CREATE TABLE`, integers otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum CKey {
    Table(String),
    Num(usize),
}

impl CKey {
    fn as_string(&self) -> String {
        match self {
            CKey::Table(t) => t.clone(),
            CKey::Num(n) => n.to_string(),
        }
    }
}

/// An ordered PHP-like array with string or auto-incremented integer keys.
#[derive(Debug, Default)]
struct PhpList {
    items: IndexMap<CKey, String>,
    next: usize,
}

impl PhpList {
    fn set(&mut self, k: &str, v: String) {
        self.items.insert(CKey::Table(k.to_string()), v);
    }
    fn push(&mut self, v: String) {
        self.items.insert(CKey::Num(self.next), v);
        self.next += 1;
    }
    /// `array_unshift()`: prepend and renumber the integer keys.
    fn unshift(&mut self, v: String) {
        let old = std::mem::take(&mut self.items);
        self.next = 0;
        self.push(v);
        for (k, val) in old {
            match k {
                CKey::Num(_) => self.push(val),
                t => {
                    self.items.insert(t, val);
                }
            }
        }
    }
    fn remove(&mut self, k: &str) {
        self.items.shift_remove(&CKey::Table(k.to_string()));
    }
    fn to_value(&self) -> Value {
        let mut m = rf_core::Map::new();
        for (k, v) in &self.items {
            m.insert(k.as_string(), Value::String(v.clone()));
        }
        Value::Object(m)
    }
    /// Rebuild from a filtered value (string keys that look like integers become integer keys).
    fn from_value(v: &Value) -> PhpList {
        let mut l = PhpList::default();
        match v {
            Value::Object(m) => {
                for (k, val) in m {
                    let s = rf_core::php::to_php_string(val);
                    match k.parse::<usize>() {
                        Ok(n) if n.to_string() == *k => {
                            l.items.insert(CKey::Num(n), s);
                            l.next = l.next.max(n + 1);
                        }
                        _ => l.set(k, s),
                    }
                }
            }
            Value::Array(a) => {
                for val in a {
                    l.push(rf_core::php::to_php_string(val));
                }
            }
            _ => {}
        }
        l
    }
}

static CREATE_TABLE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"CREATE TABLE ([^ ]*)").unwrap());
static CREATE_DB_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"CREATE DATABASE ([^ ]*)").unwrap());
static INSERT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"INSERT INTO ([^ ]*)").unwrap());
static UPDATE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"UPDATE ([^ ]*)").unwrap());
static PARENS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?ms)\((.*)\)").unwrap());
static FIELDNAME_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^([^ ]*)").unwrap());
static INDEX_RE: Lazy<BytesRegex> = Lazy::new(|| {
    BytesRegex::new(
        r"(?imx)^
        (?P<index_type>
            PRIMARY\s+KEY|(?:UNIQUE|FULLTEXT|SPATIAL)\s+(?:KEY|INDEX)|KEY|INDEX
        )
        \s+
        (?:
            `?
                (?P<index_name>
                    (?:[0-9a-zA-Z$_-]|(?-u:[\xC2-\xDF][\x80-\xBF]))+
                )
            `?
            \s+
        )*
        \(
            (?P<index_columns>
                .+?
            )
        \)
        $",
    )
    .unwrap()
});
static INDEX_COLUMN_RE: Lazy<BytesRegex> = Lazy::new(|| {
    BytesRegex::new(
        r"(?x)
        `?
            (?P<column_name>
                (?:[0-9a-zA-Z$_-]|(?-u:[\xC2-\xDF][\x80-\xBF]))+
            )
        `?
        (?:
            \s*
            \(
                \s*
                (?P<sub_part>
                    \d+
                )
                \s*
            \)
        )?",
    )
    .unwrap()
});
static WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
static TYPE_WIDTH_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(.+)\(\d*\)(.*)").unwrap());
static DEFAULT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i) DEFAULT '(.*?)'").unwrap());

const TEXT_FIELDS: [&str; 4] = ["tinytext", "text", "mediumtext", "longtext"];
const BLOB_FIELDS: [&str; 4] = ["tinyblob", "blob", "mediumblob", "longblob"];
const INT_FIELDS: [&str; 6] = [
    "tinyint",
    "smallint",
    "mediumint",
    "int",
    "integer",
    "bigint",
];

/// PHP `trim()` with the default character list plus extra characters.
fn php_trim<'a>(s: &'a str, extra: &str) -> &'a str {
    s.trim_matches(|c: char| {
        matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B') || extra.contains(c)
    })
}

/// PHP `strtok( $s, ' ' )` (first token, leading delimiters skipped).
fn strtok_space(s: &str) -> String {
    s.split(' ')
        .find(|p| !p.is_empty())
        .unwrap_or("")
        .to_string()
}

fn bytes_group(c: &regex::bytes::Captures<'_>, name: &str) -> Option<String> {
    c.name(name)
        .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned())
}

/// Normalize an index definition line the way dbDelta does. Returns
/// `(with_subparts, without_subparts)`.
fn normalize_index(fld: &str) -> (String, String) {
    let caps = INDEX_RE.captures(fld.as_bytes());
    let get = |name: &str| {
        caps.as_ref()
            .and_then(|c| bytes_group(c, name))
            .unwrap_or_default()
    };
    let index_type_raw = get("index_type");
    let index_type = WS_RE
        .replace_all(php_trim(&index_type_raw, ""), " ")
        .to_uppercase()
        .replace("INDEX", "KEY");
    let index_name = if index_type == "PRIMARY KEY" {
        String::new()
    } else {
        format!("`{}`", get("index_name").to_lowercase())
    };
    let cols_raw = get("index_columns");
    let mut cols = Vec::new();
    let mut cols_without = Vec::new();
    for col in cols_raw.split(',') {
        let col = php_trim(col, "");
        let cc = INDEX_COLUMN_RE.captures(col.as_bytes());
        let name = cc
            .as_ref()
            .and_then(|c| bytes_group(c, "column_name"))
            .unwrap_or_default();
        let mut c = format!("`{name}`");
        cols_without.push(c.clone());
        if let Some(sub) = cc.as_ref().and_then(|c| bytes_group(c, "sub_part")) {
            c.push_str(&format!("({sub})"));
        }
        cols.push(c);
    }
    (
        format!("{index_type} {index_name} ({})", cols.join(",")),
        format!("{index_type} {index_name} ({})", cols_without.join(",")),
    )
}

/// `wp_should_upgrade_global_tables()` (single site: main site of main network).
pub fn wp_should_upgrade_global_tables(ctx: &Ctx) -> bool {
    if ctx.cfg().constant("DO_NOT_UPGRADE_GLOBAL_TABLES").is_some() {
        return false;
    }
    rf_core::hooks::apply_filters_bool(ctx, "wp_should_upgrade_global_tables", true, &[])
}

/// `dbDelta( $queries, $execute )` returning PHP's `$for_update` array with its keys
/// (`"wp_posts"`, `"wp_posts.post_title"`, `"0"` ...) in PHP order.
pub fn db_delta_map(ctx: &Ctx, queries: DbDeltaQueries, execute: bool) -> IndexMap<String, String> {
    let db = ctx.db();
    let list: Vec<String> = match queries {
        DbDeltaQueries::Scope(scope) => split_queries(&wp_get_db_schema(db, scope, false)),
        DbDeltaQueries::Sql(s) => split_queries(&s),
        DbDeltaQueries::List(l) => l,
    };
    let filtered = apply_filters(
        ctx,
        "dbdelta_queries",
        Value::Array(list.into_iter().map(Value::String).collect()),
        &[],
    );
    let queries: Vec<String> = match &filtered {
        Value::Array(a) => a.iter().map(rf_core::php::to_php_string).collect(),
        Value::Object(m) => m.values().map(rf_core::php::to_php_string).collect(),
        _ => Vec::new(),
    };

    let mut cqueries = PhpList::default();
    let mut iqueries: Vec<String> = Vec::new();
    let mut for_update = PhpList::default();

    for qry in &queries {
        if let Some(m) = CREATE_TABLE_RE.captures(qry) {
            let table_name = m[1].trim_matches('`').to_string();
            cqueries.set(&table_name, qry.clone());
            for_update.set(&table_name, format!("Created table {}", &m[1]));
            continue;
        }
        if CREATE_DB_RE.is_match(qry) {
            cqueries.unshift(qry.clone());
            continue;
        }
        if INSERT_RE.is_match(qry) || UPDATE_RE.is_match(qry) {
            iqueries.push(qry.clone());
            continue;
        }
    }

    let cq = apply_filters(ctx, "dbdelta_create_queries", cqueries.to_value(), &[]);
    let mut cqueries = PhpList::from_value(&cq);
    let iq = apply_filters(
        ctx,
        "dbdelta_insert_queries",
        Value::Array(iqueries.into_iter().map(Value::String).collect()),
        &[],
    );
    let iqueries: Vec<String> = match &iq {
        Value::Array(a) => a.iter().map(rf_core::php::to_php_string).collect(),
        Value::Object(m) => m.values().map(rf_core::php::to_php_string).collect(),
        _ => Vec::new(),
    };

    let global_tables = crate::schema::wpdb_tables(db, "global", false);
    let server_info = db_server_info(ctx);
    let version = db_version(&server_info);
    let ignore_int_width =
        version_compare(&version, "8.0.17") >= 0 && !server_info.contains("MariaDB");

    let snapshot: Vec<(CKey, String)> = cqueries
        .items
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (key, qry) in snapshot {
        // Integer keys (CREATE DATABASE) describe as table "0" and are skipped by PHP.
        let table = match &key {
            CKey::Table(t) => t.clone(),
            CKey::Num(_) => continue,
        };
        if global_tables.contains(&table) && !wp_should_upgrade_global_tables(ctx) {
            cqueries.remove(&table);
            for_update.remove(&table);
            continue;
        }

        let tablefields = match db.get_results(&format!("DESCRIBE {table};"), ()) {
            Ok(rows) if !rows.is_empty() => rows,
            _ => continue,
        };

        let mut cfields: IndexMap<String, String> = IndexMap::new();
        let mut indices: Vec<Option<String>> = Vec::new();
        let mut indices_without_subparts: Vec<Option<String>> = Vec::new();

        let qryline = PARENS_RE
            .captures(&qry)
            .map(|c| c[1].to_string())
            .unwrap_or_default();
        let qryline = php_trim(&qryline, "");
        for fld in qryline.split('\n') {
            let fld = php_trim(fld, ",");
            let fieldname_raw = FIELDNAME_RE
                .captures(fld)
                .map(|c| c[1].to_string())
                .unwrap_or_default();
            let fieldname = fieldname_raw.trim_matches('`');
            let fieldname_lowercased = fieldname.to_lowercase();
            match fieldname_lowercased.as_str() {
                "" | "primary" | "index" | "fulltext" | "unique" | "key" | "spatial" => {
                    let (with, without) = normalize_index(fld);
                    indices.push(Some(with));
                    indices_without_subparts.push(Some(without));
                }
                _ => {
                    cfields.insert(fieldname_lowercased, fld.to_string());
                }
            }
        }

        for tablefield in &tablefields {
            let field = tablefield.s("Field").to_string();
            let tf_lower = field.to_lowercase();
            let tf_type = tablefield.s("Type").to_string();
            let tf_type_lower = tf_type.to_lowercase();
            let tf_type_wo = TYPE_WIDTH_RE
                .replace_all(&tf_type_lower, "$1$2")
                .into_owned();
            let tf_type_base = strtok_space(&tf_type_wo);

            let Some(cdef) = cfields.get(&tf_lower).cloned() else {
                continue;
            };
            let type_re = Regex::new(&format!(
                "(?i)`?{}`? ([^ ]*( unsigned)?)",
                regex::escape(&field)
            ))
            .unwrap_or_else(|_| Regex::new("$^").unwrap());
            let fieldtype = type_re
                .captures(&cdef)
                .map(|c| c[1].to_string())
                .unwrap_or_default();
            let fieldtype_lower = fieldtype.to_lowercase();
            let ft_wo = TYPE_WIDTH_RE
                .replace_all(&fieldtype_lower, "$1$2")
                .into_owned();
            let ft_base = strtok_space(&ft_wo);

            if tf_type != fieldtype_lower {
                let mut do_change = true;
                let pos = |list: &[&str], v: &str| list.iter().position(|x| *x == v);
                if let (Some(a), Some(b)) = (
                    pos(&TEXT_FIELDS, &fieldtype_lower),
                    pos(&TEXT_FIELDS, &tf_type_lower),
                ) && a < b
                {
                    do_change = false;
                }
                if let (Some(a), Some(b)) = (
                    pos(&BLOB_FIELDS, &fieldtype_lower),
                    pos(&BLOB_FIELDS, &tf_type_lower),
                ) && a < b
                {
                    do_change = false;
                }
                if INT_FIELDS.contains(&ft_base.as_str())
                    && INT_FIELDS.contains(&tf_type_base.as_str())
                    && ft_wo == tf_type_wo
                    && ignore_int_width
                {
                    do_change = false;
                }
                if do_change {
                    cqueries.push(format!(
                        "ALTER TABLE {table} CHANGE COLUMN `{field}` {cdef}"
                    ));
                    for_update.set(
                        &format!("{table}.{field}"),
                        format!("Changed type of {table}.{field} from {tf_type} to {fieldtype}"),
                    );
                }
            }

            if let Some(m) = DEFAULT_RE.captures(&cdef) {
                let default_value = m[1].to_string();
                if tablefield.get("Default") != Some(default_value.as_str()) {
                    cqueries.push(format!(
                        "ALTER TABLE {table} ALTER COLUMN `{field}` SET DEFAULT '{default_value}'"
                    ));
                    for_update.set(
                        &format!("{table}.{field}"),
                        format!(
                            "Changed default value of {table}.{field} from {} to {default_value}",
                            tablefield.s("Default")
                        ),
                    );
                }
            }

            cfields.shift_remove(&tf_lower);
        }

        for (fieldname, fielddef) in &cfields {
            cqueries.push(format!("ALTER TABLE {table} ADD COLUMN {fielddef}"));
            for_update.set(
                &format!("{table}.{fieldname}"),
                format!("Added column {table}.{fieldname}"),
            );
        }

        if let Ok(tableindices) = db.get_results(&format!("SHOW INDEX FROM {table};"), ()) {
            remove_existing_indices(&tableindices, &mut indices, &mut indices_without_subparts);
        }

        for index in indices.iter().flatten() {
            cqueries.push(format!("ALTER TABLE {table} ADD {index}"));
            for_update.push(format!("Added index {table} {index}"));
        }

        cqueries.remove(&table);
        for_update.remove(&table);
    }

    let mut allqueries: Vec<String> = cqueries.items.values().cloned().collect();
    allqueries.extend(iqueries);
    if execute {
        for q in &allqueries {
            if let Err(e) = db.query(q, ()) {
                tracing::error!("dbDelta query failed: {e}; query: {q}");
            }
        }
    }

    for_update
        .items
        .into_iter()
        .map(|(k, v)| (k.as_string(), v))
        .collect()
}

/// Drop from `indices` every index that already exists in the table (compared without
/// sub-parts), like dbDelta's `SHOW INDEX` loop.
fn remove_existing_indices(
    tableindices: &[DbRow],
    indices: &mut [Option<String>],
    indices_without_subparts: &mut [Option<String>],
) {
    struct Idx {
        columns: Vec<String>,
        unique: bool,
        index_type: String,
    }
    let mut index_ary: IndexMap<String, Idx> = IndexMap::new();
    for ti in tableindices {
        let keyname = ti.s("Key_name").to_lowercase();
        let e = index_ary.entry(keyname).or_insert_with(|| Idx {
            columns: Vec::new(),
            unique: false,
            index_type: String::new(),
        });
        e.columns.push(ti.s("Column_name").to_string());
        e.unique = ti.s("Non_unique") == "0";
        e.index_type = ti.s("Index_type").to_string();
    }
    for (index_name, data) in &index_ary {
        let mut s = String::new();
        if index_name == "primary" {
            s.push_str("PRIMARY ");
        } else if data.unique {
            s.push_str("UNIQUE ");
        }
        if data.index_type.eq_ignore_ascii_case("FULLTEXT") {
            s.push_str("FULLTEXT ");
        }
        if data.index_type.eq_ignore_ascii_case("SPATIAL") {
            s.push_str("SPATIAL ");
        }
        s.push_str("KEY ");
        if index_name != "primary" {
            s.push_str(&format!("`{index_name}`"));
        }
        let cols: Vec<String> = data.columns.iter().map(|c| format!("`{c}`")).collect();
        s.push_str(&format!(" ({})", cols.join(",")));
        if let Some(pos) = indices_without_subparts
            .iter()
            .position(|x| x.as_deref() == Some(s.as_str()))
        {
            indices_without_subparts[pos] = None;
            indices[pos] = None;
        }
    }
}

/// `explode( ';', $queries )` + `array_filter()`.
fn split_queries(s: &str) -> Vec<String> {
    s.split(';')
        .filter(|q| !q.is_empty() && *q != "0")
        .map(str::to_string)
        .collect()
}

/// `dbDelta( $queries, $execute )` — returns the list of performed (or, with
/// `execute = false`, planned) alterations, e.g. `"Created table wp_posts"`,
/// `"Added column wp_posts.foo"`, `"Added index wp_posts KEY `bar` (`bar`)"`.
///
/// `queries` may be a scope name (`""`, `"all"`, `"blog"`, `"global"`, `"ms_global"`) or
/// `;`-separated SQL. Applies the `dbdelta_queries`, `dbdelta_create_queries` and
/// `dbdelta_insert_queries` filters. Query errors are logged, not returned (like `$wpdb`).
pub fn db_delta(ctx: &Ctx, queries: &str, execute: bool) -> Vec<String> {
    db_delta_map(ctx, DbDeltaQueries::from(queries), execute)
        .into_values()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_normalization() {
        assert_eq!(
            normalize_index("PRIMARY KEY  (meta_id)").0,
            "PRIMARY KEY  (`meta_id`)"
        );
        assert_eq!(
            normalize_index("KEY meta_key (meta_key(191))"),
            (
                "KEY `meta_key` (`meta_key`(191))".to_string(),
                "KEY `meta_key` (`meta_key`)".to_string()
            )
        );
        assert_eq!(
            normalize_index("UNIQUE   index `Term_ID_taxonomy` ( term_id , taxonomy )").0,
            "UNIQUE KEY `term_id_taxonomy` (`term_id`,`taxonomy`)"
        );
        assert_eq!(
            normalize_index("KEY domain (domain(50),path(5))").0,
            "KEY `domain` (`domain`(50),`path`(5))"
        );
        // Unparseable lines produce the same garbage PHP does.
        assert_eq!(normalize_index("").0, " `` (``)");
    }

    #[test]
    fn php_list_unshift_renumbers() {
        let mut l = PhpList::default();
        l.set("wp_a", "A".into());
        l.push("x".into());
        l.unshift("db".into());
        let keys: Vec<String> = l.items.keys().map(CKey::as_string).collect();
        assert_eq!(keys, vec!["0", "wp_a", "1"]);
    }

    #[test]
    fn split_like_php() {
        assert_eq!(split_queries("a;b;;0;c"), vec!["a", "b", "c"]);
    }
}
