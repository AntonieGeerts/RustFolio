//! Differential test: a RustFolio fresh install into an empty database compared with the
//! real PHP WordPress 7.1.5 install in `wp_ref` (installed at http://127.0.0.1:8081 with
//! title "RustFolio Reference", user admin, email admin@example.com, public=1).

mod common;

use common::*;
use rf_core::{Db, DbRow, Value, json};
use rf_schema::{InstallArgs, InstalledEmail, install};
use std::cell::RefCell;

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

fn rows(db: &Db, sql: &str) -> Vec<DbRow> {
    db.get_results(sql, ()).unwrap()
}

fn strip(mut r: DbRow, cols: &[&str]) -> DbRow {
    for c in cols {
        r.0.shift_remove(*c);
    }
    r
}

#[test]
fn fresh_install_matches_php_reference() {
    let Some(app) = empty_app("rf_test_schema_install") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let reference = reference_db().unwrap();
    let ctx = cli(&app);
    let db = ctx.db().clone();

    assert!(!rf_schema::is_blog_installed(&ctx).unwrap());

    let sent: RefCell<Vec<InstalledEmail>> = RefCell::new(Vec::new());
    let mail = |_ctx: &rf_core::Ctx, e: &InstalledEmail| {
        sent.borrow_mut().push(e.clone());
        true
    };
    let probed: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let probe = |_ctx: &rf_core::Ctx, url: &str| {
        probed.borrow_mut().push(url.to_string());
        None
    };
    let hash = |p: &str| wp_hash_password(p);
    let result = install(
        &ctx,
        InstallArgs {
            blog_title: "RustFolio Reference".into(),
            user_name: "admin".into(),
            user_email: "admin@example.com".into(),
            is_public: true,
            user_password: "admin".into(),
            language: "en_US".into(),
            site_url: "http://127.0.0.1:8081/".into(),
            hash_password: &hash,
            mail: Some(&mail),
            pingback_probe: Some(&probe),
        },
    )
    .unwrap();
    assert_eq!(result.user_id, 1);
    assert_eq!(result.url, "http://127.0.0.1:8081");
    assert_eq!(result.password, "admin");
    assert_eq!(result.password_message, "<em>Your chosen password.</em>");

    // A new request sees the site as installed.
    let ctx2 = cli(&app);
    assert!(rf_schema::is_blog_installed(&ctx2).unwrap());

    // Pretty permalinks were probed with both structures, then fell back to plain.
    let probed = probed.into_inner();
    assert_eq!(probed.len(), 2);
    assert!(
        probed[0].starts_with("http://127.0.0.1:8081/2") && probed[0].ends_with("/hello-world/"),
        "{probed:?}"
    );
    assert!(
        probed[1].starts_with("http://127.0.0.1:8081/index.php/2"),
        "{probed:?}"
    );

    // Notification email.
    let sent = sent.into_inner();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, "admin@example.com");
    assert_eq!(sent[0].subject, "New WordPress Site");
    assert_eq!(
        sent[0].message,
        "Your new WordPress site has been successfully set up at:\n\nhttp://127.0.0.1:8081\n\nYou can log in to the administrator account with the following information:\n\nUsername: admin\nPassword: The password you chose during installation.\nLog in here: http://127.0.0.1:8081/wp-login.php\n\nWe hope you enjoy your new site. Thanks!\n\n--The WordPress Team\nhttps://wordpress.org/\n"
    );

    // 1. Table structure.
    let ours: Vec<String> = db.get_col("SHOW TABLES", ()).unwrap();
    assert_eq!(ours, TABLES.to_vec());
    for t in TABLES {
        assert_eq!(
            show_create(&db, t),
            show_create(&reference, t),
            "SHOW CREATE TABLE {t}"
        );
    }

    // 2. Options: every option written by the PHP installer (it ends with sidebars_widgets;
    //    later rows come from page views and wp-cron after the install).
    let last_install_id: u64 = reference
        .get_var(
            "SELECT option_id FROM wp_options WHERE option_name = 'sidebars_widgets'",
            (),
        )
        .unwrap()
        .unwrap()
        .parse()
        .unwrap();
    let ref_opts = rows(
        &reference,
        &format!(
            "SELECT option_id, option_name, option_value, autoload FROM wp_options WHERE option_id <= {last_install_id} ORDER BY option_id"
        ),
    );
    let our_opts = rows(
        &db,
        "SELECT option_id, option_name, option_value, autoload FROM wp_options ORDER BY option_id",
    );
    assert_eq!(our_opts.len(), ref_opts.len(), "number of options");
    let now = ctx.time();
    for (o, r) in our_opts.iter().zip(ref_opts.iter()) {
        let name = r.s("option_name");
        assert_eq!(o.s("option_id"), r.s("option_id"), "option_id of {name}");
        assert_eq!(o.s("option_name"), name);
        assert_eq!(o.s("autoload"), r.s("autoload"), "autoload of {name}");
        match name {
            // Timestamps: compare relative to the install time instead.
            "admin_email_lifespan" => {
                assert_eq!(
                    o.s("option_value").parse::<i64>().unwrap(),
                    now + 6 * 30 * 86400
                );
            }
            "cron" => {
                // wp_ref's cron array has since been modified by wp-cron runs; check the
                // exact install-time structure instead.
                let k = "40cd750bba9870f18aada2478b24840a";
                let ev = |hook: &str| {
                    format!(
                        "a:1:{{s:{}:\"{hook}\";a:1:{{s:32:\"{k}\";a:3:{{s:8:\"schedule\";s:10:\"twicedaily\";s:4:\"args\";a:0:{{}}s:8:\"interval\";i:43200;}}}}}}",
                        hook.len()
                    )
                };
                let expected = format!(
                    "a:4:{{i:{};{}i:{};{}i:{};{}s:7:\"version\";i:2;}}",
                    now + 3600,
                    ev("wp_version_check"),
                    now + 5400,
                    ev("wp_update_plugins"),
                    now + 7200,
                    ev("wp_update_themes")
                );
                assert_eq!(o.s("option_value"), expected);
            }
            // wp_ref's own value moves when its PHP site background-updates core (7.2 →
            // 64486); the install itself writes the 7.1.5 schema version.
            "db_version" => assert_eq!(o.s("option_value"), rf_core::WP_DB_VERSION.to_string()),
            _ => assert_eq!(o.s("option_value"), r.s("option_value"), "value of {name}"),
        }
    }

    // 3. Posts 1-3 (dates and guid host aside — both installs used the same URL).
    let cols = "ID, post_author, post_content, post_title, post_excerpt, post_status, comment_status, ping_status, post_password, post_name, to_ping, pinged, post_content_filtered, post_parent, guid, menu_order, post_type, post_mime_type, comment_count";
    let ours = rows(&db, &format!("SELECT {cols} FROM wp_posts ORDER BY ID"));
    let refs = rows(
        &reference,
        &format!("SELECT {cols} FROM wp_posts WHERE ID <= 3 ORDER BY ID"),
    );
    assert_eq!(ours, refs);
    let dates = rows(
        &db,
        "SELECT post_date, post_date_gmt, post_modified, post_modified_gmt FROM wp_posts",
    );
    let gmt = chrono::DateTime::from_timestamp(now, 0)
        .unwrap()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    for d in dates {
        for c in [
            "post_date",
            "post_date_gmt",
            "post_modified",
            "post_modified_gmt",
        ] {
            assert_eq!(d.s(c), gmt);
        }
    }

    // 4. Meta, terms, comments.
    for (sql_ours, sql_ref) in [
        (
            "SELECT * FROM wp_postmeta ORDER BY meta_id",
            "SELECT * FROM wp_postmeta WHERE post_id <= 3 ORDER BY meta_id",
        ),
        ("SELECT * FROM wp_terms", "SELECT * FROM wp_terms"),
        (
            "SELECT * FROM wp_term_taxonomy",
            "SELECT * FROM wp_term_taxonomy",
        ),
        (
            "SELECT * FROM wp_term_relationships",
            "SELECT * FROM wp_term_relationships",
        ),
        ("SELECT * FROM wp_links", "SELECT * FROM wp_links"),
        (
            "SELECT * FROM wp_commentmeta",
            "SELECT * FROM wp_commentmeta",
        ),
        ("SELECT * FROM wp_termmeta", "SELECT * FROM wp_termmeta"),
        (
            "SELECT * FROM wp_usermeta WHERE user_id = 1 AND meta_key != 'session_tokens' ORDER BY umeta_id",
            "SELECT * FROM wp_usermeta WHERE user_id = 1 AND meta_key != 'session_tokens' ORDER BY umeta_id",
        ),
    ] {
        assert_eq!(rows(&db, sql_ours), rows(&reference, sql_ref), "{sql_ours}");
    }
    let dated = ["comment_date", "comment_date_gmt"];
    let ours: Vec<DbRow> = rows(&db, "SELECT * FROM wp_comments")
        .into_iter()
        .map(|r| strip(r, &dated))
        .collect();
    let refs: Vec<DbRow> = rows(&reference, "SELECT * FROM wp_comments")
        .into_iter()
        .map(|r| strip(r, &dated))
        .collect();
    assert_eq!(ours, refs);

    // 5. The administrator.
    let volatile = ["user_pass", "user_registered"];
    let ours: Vec<DbRow> = rows(&db, "SELECT * FROM wp_users")
        .into_iter()
        .map(|r| strip(r, &volatile))
        .collect();
    let refs: Vec<DbRow> = rows(&reference, "SELECT * FROM wp_users")
        .into_iter()
        .map(|r| strip(r, &volatile))
        .collect();
    assert_eq!(ours, refs);
    let pass = db
        .get_var("SELECT user_pass FROM wp_users WHERE ID = 1", ())
        .unwrap()
        .unwrap();
    assert!(pass.starts_with("$wp$2y$10$"));
    if let Some(out) = wp_php(&format!(
        "var_dump( wp_check_password( 'admin', '{pass}' ) );"
    )) {
        assert_eq!(out.trim(), "bool(true)", "PHP accepts the stored hash");
    }

    // dbDelta on the freshly installed schema has nothing to do.
    assert_eq!(
        rf_schema::db_delta(&ctx2, "all", false),
        Vec::<String>::new()
    );
    // Installing populated every option: populate_options() is idempotent.
    let before = rows(
        &db,
        "SELECT option_name, option_value FROM wp_options ORDER BY option_id",
    )
    .len();
    rf_schema::populate_options(
        &ctx2,
        &rf_schema::PopulateOptions {
            guess_url: "http://x.test".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        rows(&db, "SELECT option_name FROM wp_options").len(),
        before
    );
    assert_eq!(
        rf_core::options::get_option(&ctx2, "home"),
        json!("http://127.0.0.1:8081")
    );
}

#[test]
fn install_with_generated_password_and_private_site() {
    let Some(app) = empty_app("rf_test_schema_install_gen") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let ctx = cli(&app);
    let hashed: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let hash = |p: &str| {
        hashed.borrow_mut().push(p.to_string());
        format!("hash:{p}")
    };
    let r = install(
        &ctx,
        InstallArgs {
            blog_title: "Tom & Jerry's <b>Blog</b>".into(),
            user_name: "editor.one".into(),
            user_email: "ed@example.org".into(),
            is_public: false,
            user_password: "   ".into(),
            language: String::new(),
            site_url: "https://example.org/sub".into(),
            hash_password: &hash,
            mail: None,
            pingback_probe: None,
        },
    )
    .unwrap();
    assert_eq!(r.password.len(), 12);
    assert!(r.password.chars().all(|c| c.is_ascii_alphanumeric()));
    assert_eq!(hashed.into_inner(), vec![r.password.clone()]);
    let db = ctx.db();
    let get = |n: &str| {
        db.get_var(
            "SELECT option_value FROM wp_options WHERE option_name = ?",
            (n,),
        )
        .unwrap()
    };
    // sanitize_option( 'blogname' ) escapes HTML.
    assert_eq!(
        get("blogname").as_deref(),
        Some("Tom &amp; Jerry&#039;s &lt;b&gt;Blog&lt;/b&gt;")
    );
    assert_eq!(get("blog_public").as_deref(), Some("0"));
    assert_eq!(get("default_pingback_flag").as_deref(), Some("0"));
    assert_eq!(get("siteurl").as_deref(), Some("https://example.org/sub"));
    assert_eq!(get("home").as_deref(), Some("https://example.org/sub"));
    assert_eq!(get("WPLANG"), None);
    let nicename = db
        .get_var("SELECT user_nicename FROM wp_users WHERE ID = 1", ())
        .unwrap();
    assert_eq!(nicename.as_deref(), Some("editor-one"));
    let nag = db
        .get_var("SELECT meta_value FROM wp_usermeta WHERE user_id = 1 AND meta_key = 'default_password_nag'", ())
        .unwrap();
    assert_eq!(nag.as_deref(), Some("1"));
    let keys = db
        .get_col(
            "SELECT meta_key FROM wp_usermeta WHERE user_id = 1 ORDER BY umeta_id",
            (),
        )
        .unwrap();
    assert_eq!(
        keys,
        vec![
            "nickname",
            "first_name",
            "last_name",
            "description",
            "rich_editing",
            "syntax_highlighting",
            "infinite_scrolling",
            "comment_shortcuts",
            "admin_color",
            "use_ssl",
            "show_admin_bar_front",
            "locale",
            "wp_capabilities",
            "wp_user_level",
            "dismissed_wp_pointers",
            "default_password_nag",
            "show_welcome_panel"
        ]
    );
    // The guid / links use the sub-directory site URL.
    let guid = db
        .get_var("SELECT guid FROM wp_posts WHERE ID = 2", ())
        .unwrap();
    assert_eq!(guid.as_deref(), Some("https://example.org/sub/?page_id=2"));
    let content = db
        .get_var("SELECT post_content FROM wp_posts WHERE ID = 2", ())
        .unwrap()
        .unwrap();
    // Like WordPress, admin_url() follows the scheme of the current request (is_ssl()),
    // not the stored siteurl; the install request here is plain HTTP.
    assert!(content.contains("<a href=\"http://example.org/sub/wp-admin/\">your dashboard</a>"));
    let privacy = db
        .get_var("SELECT post_content FROM wp_posts WHERE ID = 3", ())
        .unwrap()
        .unwrap();
    assert!(privacy.contains("Our website address is: https://example.org/sub."));

    // Re-running wp_install() on the same database keeps the user ("already exists").
    let hash2 = |p: &str| format!("hash:{p}");
    let ctx2 = cli(&app);
    // Clear content tables so the default content can be inserted again.
    for t in [
        "wp_posts",
        "wp_postmeta",
        "wp_terms",
        "wp_term_taxonomy",
        "wp_term_relationships",
        "wp_comments",
    ] {
        ctx2.db().query(&format!("TRUNCATE {t}"), ()).unwrap();
    }
    let r2 = install(
        &ctx2,
        InstallArgs {
            blog_title: "Again".into(),
            user_name: "editor.one".into(),
            user_email: "ed@example.org".into(),
            is_public: true,
            user_password: String::new(),
            language: String::new(),
            site_url: "https://example.org/sub".into(),
            hash_password: &hash2,
            mail: None,
            pingback_probe: None,
        },
    )
    .unwrap();
    assert_eq!(r2.user_id, 1);
    assert_eq!(
        r2.password_message,
        "User already exists. Password inherited."
    );
    assert_eq!(r2.password, "");
    assert_eq!(
        ctx2.db()
            .get_var("SELECT COUNT(*) FROM wp_users", ())
            .unwrap()
            .as_deref(),
        Some("1")
    );
}

#[test]
fn pretty_permalinks_enabled_when_probe_answers() {
    let Some(app) = empty_app("rf_test_schema_install_pretty") else {
        eprintln!("skipping: dev MySQL unavailable");
        return;
    };
    let ctx = cli(&app);
    let hash = |p: &str| format!("h{p}");
    let probe = |ctx: &rf_core::Ctx, url: &str| {
        // Only the mod_rewrite style URL "works".
        (!url.contains("/index.php/")).then(|| rf_core::links::site_url(ctx, "xmlrpc.php"))
    };
    install(
        &ctx,
        InstallArgs {
            blog_title: "Pretty".into(),
            user_name: "admin".into(),
            user_email: "admin@example.com".into(),
            is_public: true,
            user_password: "x".into(),
            language: String::new(),
            site_url: "http://pretty.test".into(),
            hash_password: &hash,
            mail: None,
            pingback_probe: Some(&probe),
        },
    )
    .unwrap();
    let v = ctx
        .db()
        .get_var(
            "SELECT option_value FROM wp_options WHERE option_name = 'permalink_structure'",
            (),
        )
        .unwrap();
    assert_eq!(v.as_deref(), Some("/%year%/%monthnum%/%day%/%postname%/"));
    let rr = ctx
        .db()
        .get_var(
            "SELECT option_value FROM wp_options WHERE option_name = 'rewrite_rules'",
            (),
        )
        .unwrap();
    assert_eq!(rr.as_deref(), Some(""));
    assert_eq!(
        rf_core::options::get_option(&ctx, "fresh_site"),
        Value::String("1".into())
    );
}
