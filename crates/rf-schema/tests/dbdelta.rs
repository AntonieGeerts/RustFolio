//! dbDelta() against real databases. Expected alteration lists were captured by running
//! PHP's `dbDelta( 'all', false )` on a PHP install with the same schema modifications.

mod common;

use common::*;
use rf_core::Value;
use rf_schema::{DbDeltaQueries, db_delta, db_delta_map, maybe_add_column, maybe_create_table};

const TABLES: [&str; 12] = [
    "wp_commentmeta",
    "wp_comments",
    "wp_links",
    "wp_options",
    "wp_postmeta",
    "wp_posts",
    "wp_term_relationships",
    "wp_term_taxonomy",
    "wp_termmeta",
    "wp_terms",
    "wp_usermeta",
    "wp_users",
];

#[test]
fn reference_schema_is_current() {
    let Some(app) = reference_copy("rf_test_schema_dbdelta_ref") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let ctx = cli(&app);
    assert!(db_delta(&ctx, "all", false).is_empty());
    assert!(db_delta(&ctx, "", true).is_empty());
    assert!(db_delta(&ctx, "blog", false).is_empty());
    assert!(db_delta(&ctx, "global", false).is_empty());
    assert_eq!(rf_schema::make_db_current(&ctx, "all"), "<ol>\n</ol>\n");
}

#[test]
fn repairs_modified_schema_like_php() {
    let Some(app) = reference_copy("rf_test_schema_dbdelta_mod") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let ctx = cli(&app);
    let db = ctx.db();
    for sql in [
        "ALTER TABLE wp_options DROP INDEX autoload",
        "ALTER TABLE wp_posts DROP COLUMN post_mime_type",
        "ALTER TABLE wp_comments MODIFY comment_content tinytext NOT NULL",
        "ALTER TABLE wp_terms ALTER COLUMN name SET DEFAULT 'x'",
        "ALTER TABLE wp_comments MODIFY comment_karma bigint NOT NULL default '0'",
        "ALTER TABLE wp_links MODIFY link_notes longtext NOT NULL",
        "ALTER TABLE wp_usermeta DROP INDEX meta_key",
        "ALTER TABLE wp_term_taxonomy DROP INDEX term_id_taxonomy",
        "ALTER TABLE wp_postmeta DROP INDEX meta_key, ADD INDEX meta_key(meta_key(100))",
        "DROP TABLE wp_termmeta",
        "ALTER TABLE wp_users MODIFY user_status int(5) NOT NULL default '0'",
        "ALTER TABLE wp_options MODIFY autoload varchar(10) NOT NULL default 'no'",
    ] {
        db.query(sql, ()).unwrap();
    }
    let planned = db_delta_map(&ctx, DbDeltaQueries::from("all"), false);
    let expected: Vec<(&str, &str)> = vec![
        ("wp_termmeta", "Created table wp_termmeta"),
        (
            "0",
            "Added index wp_usermeta KEY `meta_key` (`meta_key`(191))",
        ),
        (
            "wp_terms.name",
            "Changed default value of wp_terms.name from x to ",
        ),
        (
            "1",
            "Added index wp_term_taxonomy UNIQUE KEY `term_id_taxonomy` (`term_id`,`taxonomy`)",
        ),
        (
            "wp_comments.comment_content",
            "Changed type of wp_comments.comment_content from tinytext to text",
        ),
        (
            "wp_comments.comment_karma",
            "Changed type of wp_comments.comment_karma from bigint to int(11)",
        ),
        (
            "wp_options.autoload",
            "Changed default value of wp_options.autoload from no to yes",
        ),
        ("2", "Added index wp_options KEY `autoload` (`autoload`)"),
        (
            "wp_posts.post_mime_type",
            "Added column wp_posts.post_mime_type",
        ),
    ];
    let got: Vec<(&str, &str)> = planned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(got, expected);
    // Nothing was executed.
    assert!(
        db.get_var("SHOW TABLES LIKE 'wp_termmeta'", ())
            .unwrap()
            .is_none()
    );

    // Execute and compare the result with the pristine reference.
    let done = db_delta(&ctx, "all", true);
    assert_eq!(done.len(), 9);
    let reference = reference_db().unwrap();
    for t in TABLES {
        let ours = show_create(db, t);
        let theirs = show_create(&reference, t);
        match t {
            // dbDelta never shrinks text types nor changes index sub-parts (same as PHP).
            "wp_links" => assert_eq!(
                ours,
                theirs.replace("`link_notes` mediumtext", "`link_notes` longtext")
            ),
            "wp_postmeta" => assert_eq!(ours, theirs.replace("`meta_key`(191)", "`meta_key`(100)")),
            // Column order of a re-added column differs (appended at the end).
            "wp_posts" => {
                assert!(ours.contains("`post_mime_type` varchar(100) COLLATE utf8mb4_unicode_520_ci NOT NULL DEFAULT ''"));
            }
            _ => assert_eq!(ours, theirs, "{t}"),
        }
    }
    assert!(db_delta(&ctx, "all", false).is_empty());
}

#[test]
fn custom_queries_filters_and_helpers() {
    let Some(app) = reference_copy("rf_test_schema_dbdelta_custom") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let ctx = cli(&app);
    let db = ctx.db();
    let create = "CREATE TABLE wp_rf_custom (
  id bigint(20) unsigned NOT NULL auto_increment,
  `name` varchar(100) NOT NULL default '',
  PRIMARY KEY  (id),
  KEY `name` (`name`(50))
) DEFAULT CHARACTER SET utf8mb4;
INSERT INTO wp_rf_custom (name) VALUES ('a')";
    let r = db_delta(&ctx, create, true);
    assert_eq!(r, vec!["Created table wp_rf_custom"]);
    assert_eq!(
        db.get_var("SELECT name FROM wp_rf_custom", ())
            .unwrap()
            .as_deref(),
        Some("a")
    );

    // Add a column and an index to the existing table.
    let changed = "CREATE TABLE `wp_rf_custom` (
  id bigint(20) unsigned NOT NULL auto_increment,
  `name` varchar(150) NOT NULL default 'n',
  extra int(11) NOT NULL default '7',
  PRIMARY KEY  (id),
  KEY `name` (`name`(50)),
  INDEX extra_idx (extra)
)";
    let r = db_delta_map(&ctx, DbDeltaQueries::List(vec![changed.to_string()]), true);
    let got: Vec<(String, String)> = r.into_iter().collect();
    assert_eq!(
        got,
        vec![
            (
                "wp_rf_custom.name".to_string(),
                "Changed default value of wp_rf_custom.name from  to n".to_string()
            ),
            (
                "wp_rf_custom.extra".to_string(),
                "Added column wp_rf_custom.extra".to_string()
            ),
            (
                "0".to_string(),
                "Added index wp_rf_custom KEY `extra_idx` (`extra`)".to_string()
            ),
        ]
    );
    // The type change is applied together with the default change (same key in PHP).
    let ty = db
        .get_row("SHOW COLUMNS FROM wp_rf_custom LIKE 'name'", ())
        .unwrap()
        .unwrap();
    assert_eq!(ty.s("Type"), "varchar(150)");
    assert_eq!(ty.s("Default"), "n");

    // dbdelta_create_queries can veto table creation.
    rf_core::hooks::add_filter(
        &ctx,
        "dbdelta_create_queries",
        "test::veto",
        10,
        |_ctx, v, _| {
            let mut m = v.as_object().cloned().unwrap_or_default();
            m.shift_remove("wp_rf_vetoed");
            Value::Object(m)
        },
    );
    let r = db_delta(
        &ctx,
        "CREATE TABLE wp_rf_vetoed (id int(11) NOT NULL)",
        true,
    );
    assert_eq!(r, vec!["Created table wp_rf_vetoed"]);
    assert!(
        db.get_var("SHOW TABLES LIKE 'wp_rf_vetoed'", ())
            .unwrap()
            .is_none()
    );

    // maybe_create_table / maybe_add_column.
    assert!(
        maybe_create_table(
            &ctx,
            "wp_rf_maybe",
            "CREATE TABLE wp_rf_maybe (id int(11) NOT NULL)"
        )
        .unwrap()
    );
    assert!(maybe_create_table(&ctx, "wp_rf_maybe", "garbage").unwrap());
    assert!(!maybe_create_table(&ctx, "wp_rf_never", "CREATE TABLE wp_rf_other (id int)").unwrap());
    assert!(
        maybe_add_column(
            &ctx,
            "wp_rf_maybe",
            "col2",
            "ALTER TABLE wp_rf_maybe ADD col2 int(11)"
        )
        .unwrap()
    );
    assert!(maybe_add_column(&ctx, "wp_rf_maybe", "col2", "garbage").unwrap());
    assert!(
        !maybe_add_column(
            &ctx,
            "wp_rf_maybe",
            "col3",
            "ALTER TABLE wp_rf_maybe ADD col4 int(11)"
        )
        .unwrap()
    );
}
