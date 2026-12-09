//! Port of the upgrade side of wp-admin/includes/upgrade.php: `wp_upgrade()`,
//! `upgrade_all()` and the per-version routines, `pre_schema_upgrade()`,
//! `make_db_current()`, the table helpers (`maybe_create_table()`, `maybe_add_column()`,
//! `drop_index()`, `add_clean_index()`, `maybe_convert_table_to_utf8mb4()`),
//! `wp_check_mysql_version()` and `is_blog_installed()` (wp-includes/functions.php).

use crate::cron::{
    MINUTE_IN_SECONDS, get_cron_array, set_cron_array, wp_clear_scheduled_hook,
    wp_get_scheduled_event, wp_schedule_single_event,
};
use crate::dbdelta::{DbDeltaQueries, db_delta_map, wp_should_upgrade_global_tables};
use crate::populate::{PopulateOptions, populate_options};
use crate::roles::Roles;
use crate::schema::wpdb_tables;
use crate::util::{
    db_server_info, db_version, get_option_raw, reset_alloptions_cache, update_option_wp,
    version_compare, wp_cache_flush,
};
use rf_core::hooks::do_action;
use rf_core::options::{add_option, delete_option, get_option, get_option_or, get_option_str};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfError, RfResult, Value, WpError, json};

/// `$required_mysql_version` (wp-includes/version.php).
pub const REQUIRED_MYSQL_VERSION: &str = "5.5.5";

/// The oldest database version whose upgrade routines are all ported. Databases older
/// than this (WordPress < 2.3) still get the schema upgrade, `populate_options()` and every
/// routine from `upgrade_230_old_tables()` on, but the data migrations of `upgrade_100()`,
/// `upgrade_101()`, `upgrade_110()`, `upgrade_130()`, `upgrade_160()`, `upgrade_210()` and
/// `upgrade_230()` are not run (see the crate docs).
pub const OLDEST_PORTED_DB_VERSION: u64 = 5539;

/// `wp_die( $message, $title )` → the halting error carrying the default error page.
fn die(ctx: &Ctx, message: &str, title: &str) -> RfError {
    RfError::halt(crate::util::wp_die_response(ctx, message, title, 500))
}

/// `wp_check_mysql_version()` — `wp_die()`s (an `RfError::Halt` with a 500 page) when the
/// server is older than [`REQUIRED_MYSQL_VERSION`].
pub fn wp_check_mysql_version(ctx: &Ctx) -> RfResult<()> {
    let v = db_version(&db_server_info(ctx));
    if version_compare(&v, REQUIRED_MYSQL_VERSION) < 0 {
        let msg = crate::l10n::sprintf(
            &crate::l10n::__(
                ctx,
                "<strong>Error:</strong> WordPress %1$s requires MySQL %2$s or higher",
            ),
            &[rf_core::WP_VERSION, REQUIRED_MYSQL_VERSION],
        );
        return Err(die(ctx, &msg, ""));
    }
    Ok(())
}

/// `make_db_current_silent( $tables )` — `dbDelta( $tables )`.
pub fn make_db_current_silent(ctx: &Ctx, tables: &str) {
    db_delta_map(ctx, DbDeltaQueries::from(tables), true);
}

/// `make_db_current( $tables )` — runs dbDelta and returns the HTML list WordPress echoes.
pub fn make_db_current(ctx: &Ctx, tables: &str) -> String {
    let alterations = db_delta_map(ctx, DbDeltaQueries::from(tables), true);
    let mut out = String::from("<ol>\n");
    for a in alterations.values() {
        out.push_str(&format!("<li>{a}</li>\n"));
    }
    out.push_str("</ol>\n");
    out
}

/// `create_tables()` — create (or update) every table of the schema; returns the
/// alterations performed (`dbDelta( 'all' )`).
pub fn create_tables(ctx: &Ctx) -> Vec<String> {
    db_delta_map(ctx, DbDeltaQueries::from("all"), true)
        .into_values()
        .collect()
}

/// `maybe_create_table( $table_name, $create_ddl )` — true if the table exists afterwards.
pub fn maybe_create_table(ctx: &Ctx, table_name: &str, create_ddl: &str) -> RfResult<bool> {
    let db = ctx.db();
    // `SHOW TABLES LIKE` cannot be a prepared statement: quote the pattern like `$wpdb->prepare()`.
    let like = crate::util::esc_sql(&rf_core::db::esc_like(table_name));
    let exists = |db: &rf_core::Db| -> RfResult<bool> {
        Ok(db
            .get_var(&format!("SHOW TABLES LIKE '{like}'"), ())?
            .as_deref()
            == Some(table_name))
    };
    if exists(db)? {
        return Ok(true);
    }
    if let Err(e) = db.query(create_ddl, ()) {
        tracing::error!("maybe_create_table({table_name}): {e}");
    }
    exists(db)
}

fn column_names(ctx: &Ctx, table_name: &str) -> Vec<String> {
    ctx.db()
        .get_results(&format!("DESC {table_name}"), ())
        .map(|rows| {
            rows.iter()
                .map(|r| r.first().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// `maybe_add_column( $table_name, $column_name, $create_ddl )` — true if the column exists
/// afterwards.
pub fn maybe_add_column(
    ctx: &Ctx,
    table_name: &str,
    column_name: &str,
    create_ddl: &str,
) -> RfResult<bool> {
    if column_names(ctx, table_name)
        .iter()
        .any(|c| c == column_name)
    {
        return Ok(true);
    }
    if let Err(e) = ctx.db().query(create_ddl, ()) {
        tracing::error!("maybe_add_column({table_name}.{column_name}): {e}");
    }
    Ok(column_names(ctx, table_name)
        .iter()
        .any(|c| c == column_name))
}

/// `drop_index( $table, $index )` — drops the index and `{$index}_0` … `{$index}_24`
/// (errors ignored).
pub fn drop_index(ctx: &Ctx, table: &str, index: &str) -> bool {
    let _ = ctx
        .db()
        .query(&format!("ALTER TABLE `{table}` DROP INDEX `{index}`"), ());
    for i in 0..25 {
        let _ = ctx.db().query(
            &format!("ALTER TABLE `{table}` DROP INDEX `{index}_{i}`"),
            (),
        );
    }
    true
}

/// `add_clean_index( $table, $index )`.
pub fn add_clean_index(ctx: &Ctx, table: &str, index: &str) -> bool {
    drop_index(ctx, table, index);
    let _ = ctx.db().query(
        &format!("ALTER TABLE `{table}` ADD INDEX ( `{index}` )"),
        (),
    );
    true
}

/// `maybe_convert_table_to_utf8mb4( $table )`.
pub fn maybe_convert_table_to_utf8mb4(ctx: &Ctx, table: &str) -> bool {
    let db = ctx.db();
    let Ok(cols) = db.get_results(&format!("SHOW FULL COLUMNS FROM `{table}`"), ()) else {
        return false;
    };
    if cols.is_empty() {
        return false;
    }
    for c in &cols {
        if let Some(coll) = c.get("Collation").filter(|s| !s.is_empty()) {
            let charset = coll.split('_').next().unwrap_or("").to_lowercase();
            if charset != "utf8" && charset != "utf8mb4" {
                return false;
            }
        }
    }
    let Ok(Some(details)) = db.get_row(&format!("SHOW TABLE STATUS LIKE '{table}'"), ()) else {
        return false;
    };
    let tc = details
        .s("Collation")
        .split('_')
        .next()
        .unwrap_or("")
        .to_lowercase();
    if tc == "utf8mb4" {
        return true;
    }
    db.query(
        &format!("ALTER TABLE {table} CONVERT TO CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"),
        (),
    )
    .is_ok()
}

/// `is_blog_installed()` — whether `siteurl` is set. When it is not but some WordPress
/// table exists, WordPress calls `dead_db()`; that is returned as an `RfError::Halt`
/// (500, "One or more database tables are unavailable…").
pub fn is_blog_installed(ctx: &Ctx) -> RfResult<bool> {
    if ctx
        .cache
        .borrow_mut()
        .get("is_blog_installed", "default")
        .is_some_and(|v| truthy(&v))
    {
        return Ok(true);
    }
    let installed = match rf_core::options::wp_load_alloptions(ctx) {
        Ok(all) if all.contains_key("siteurl") => {
            all.get("siteurl").map(to_php_string).unwrap_or_default()
        }
        _ => ctx
            .db()
            .get_var(
                &format!(
                    "SELECT option_value FROM {} WHERE option_name = 'siteurl'",
                    ctx.db().options()
                ),
                (),
            )
            .ok()
            .flatten()
            .unwrap_or_default(),
    };
    let installed = !(installed.is_empty() || installed == "0");
    ctx.cache
        .borrow_mut()
        .set("is_blog_installed", json!(installed), "default");
    if installed {
        return Ok(true);
    }
    if ctx.cfg().constant("WP_REPAIRING").is_some() {
        return Ok(true);
    }
    for table in wpdb_tables(ctx.db(), "all", false) {
        if ctx.cfg().constant("CUSTOM_USER_TABLE") == Some(table.as_str())
            || ctx.cfg().constant("CUSTOM_USER_META_TABLE") == Some(table.as_str())
        {
            continue;
        }
        match ctx.db().get_results(&format!("DESCRIBE {table};"), ()) {
            Ok(rows) if !rows.is_empty() => return Err(dead_db(ctx)),
            _ => continue,
        }
    }
    ctx.cache
        .borrow_mut()
        .set("is_blog_installed", json!(false), "default");
    Ok(false)
}

/// `dead_db()` after `is_blog_installed()` found WordPress tables without `siteurl`: while
/// installing or in wp-admin (`wp_installing() || defined( 'WP_ADMIN' )`) the verbose
/// `$wpdb->error`, elsewhere the terse "Error establishing a database connection" page
/// (title "Database Error"). In PHP this always runs from `wp_not_installed()` while
/// wp-settings.php loads, so the page has the early form of
/// [`crate::util::wp_die_response_early`] (bare `dir='ltr'`, no robots tag). The custom
/// `wp-content/db-error.php` template (PHP) is not supported.
pub fn dead_db(ctx: &Ctx) -> RfError {
    let admin = ctx.installing()
        || ctx.cfg().constant("WP_INSTALLING").is_some()
        || ctx.is_admin()
        || (ctx.env().pagenow.is_empty() && ctx.req.path.starts_with("/wp-admin"));
    let response = if admin {
        let error = crate::l10n::sprintf(
            &crate::l10n::__(
                ctx,
                "One or more database tables are unavailable. The database may need to be <a href=\"%s\">repaired</a>.",
            ),
            &["maint/repair.php?referrer=is_blog_installed"],
        );
        crate::util::wp_die_response_early(ctx, &error, "", 500)
    } else {
        let msg = format!(
            "<h1>{}</h1>",
            crate::l10n::__(ctx, "Error establishing a database connection")
        );
        crate::util::wp_die_response_early(ctx, &msg, &crate::l10n::__(ctx, "Database Error"), 500)
    };
    RfError::halt(response)
}

/// `wp_upgrade()` — upgrades the database when `db_version` differs from
/// [`rf_core::WP_DB_VERSION`]; fires `wp_upgrade( $wp_db_version, $wp_current_db_version )`.
/// Returns whether an upgrade ran.
pub fn wp_upgrade(ctx: &Ctx) -> RfResult<bool> {
    // install.php / upgrade.php run with WP_INSTALLING, and FORCE_SSL_ADMIN was fixed at
    // bootstrap (before any siteurl written here).
    rf_core::links::force_ssl_admin(ctx);
    ctx.env_mut().installing = true;
    let current = value_intval(&get_option_raw(ctx, "db_version")).max(0) as u64;
    let target = rf_core::WP_DB_VERSION;
    if current == target {
        return Ok(false);
    }
    if !is_blog_installed(ctx)? {
        return Ok(false);
    }
    wp_check_mysql_version(ctx)?;
    wp_cache_flush(ctx);
    pre_schema_upgrade(ctx, current);
    make_db_current_silent(ctx, "all");
    upgrade_all(ctx)?;
    wp_cache_flush(ctx);
    crate::util::delete_transient_installing(ctx, "wp_core_block_css_files");
    do_action(ctx, "wp_upgrade", &[json!(target), json!(current)]);
    Ok(true)
}

/// Alias of [`wp_upgrade`].
pub fn upgrade(ctx: &Ctx) -> RfResult<bool> {
    wp_upgrade(ctx)
}

/// `upgrade_all()` — runs every routine newer than the stored `db_version`, then stores
/// the new `db_version` and `db_upgraded = true`.
pub fn upgrade_all(ctx: &Ctx) -> RfResult<()> {
    let target = rf_core::WP_DB_VERSION;
    let mut cur = value_intval(&get_option_raw(ctx, "db_version")).max(0) as u64;
    if cur == target {
        return Ok(());
    }
    if cur == 0 {
        let template = get_option_raw(ctx, "template");
        if truthy(&template) {
            cur = 2541;
        }
    }
    if cur < 6039 {
        upgrade_230_options_table(ctx);
    }

    populate_options(
        ctx,
        &PopulateOptions {
            guess_url: to_php_string(&get_option_raw(ctx, "siteurl")),
            options: Map::new(),
            current_db_version: Some(cur),
        },
    )?;

    if cur < OLDEST_PORTED_DB_VERSION {
        // upgrade_100() … upgrade_230() (WordPress 1.x – 2.2 data migrations) are not ported.
        tracing::warn!(
            "database version {cur} predates WordPress 2.3; legacy upgrade routines (upgrade_100 … upgrade_230) are not ported"
        );
    }
    if cur < 4351 {
        upgrade_old_slugs(ctx)?;
    }
    if cur < 6124 {
        upgrade_230_old_tables(ctx);
    }
    if cur < 7499 {
        upgrade_250(ctx, cur)?;
    }
    if cur < 7935 {
        upgrade_252(ctx)?;
    }
    if cur < 8201 {
        upgrade_260(ctx, cur)?;
    }
    if cur < 8989 {
        upgrade_270(ctx, cur)?;
    }
    if cur < 10360 {
        upgrade_280(ctx, cur)?;
    }
    if cur < 11958 {
        upgrade_290(ctx, cur)?;
    }
    if cur < 15260 {
        upgrade_300(ctx, cur)?;
    }
    if cur < 19389 {
        upgrade_330(ctx, cur)?;
    }
    if cur < 20080 {
        upgrade_340(ctx, cur)?;
    }
    if cur < 22422 {
        upgrade_350(ctx, cur)?;
    }
    if cur < 25824 {
        upgrade_370(ctx, cur)?;
    }
    if cur < 26148 {
        upgrade_372(ctx, cur)?;
    }
    if cur < 26691 {
        upgrade_380(ctx, cur)?;
    }
    if cur < 29630 {
        upgrade_400(ctx, cur)?;
    }
    if cur < 33055 {
        upgrade_430(ctx, cur)?;
    }
    if cur < 33056 {
        upgrade_431(ctx)?;
    }
    if cur < 35700 {
        upgrade_440(ctx, cur)?;
    }
    if cur < 36686 {
        upgrade_450(ctx, cur)?;
    }
    if cur < 37965 {
        upgrade_460(ctx, cur)?;
    }
    if cur < 44719 {
        upgrade_510(ctx)?;
    }
    if cur < 45744 {
        upgrade_530(ctx)?;
    }
    if cur < 48575 {
        upgrade_550(ctx, cur)?;
    }
    if cur < 49752 {
        upgrade_560(ctx, cur)?;
    }
    if cur < 51917 {
        upgrade_590(ctx, cur)?;
    }
    if cur < 53011 {
        upgrade_600(ctx, cur)?;
    }
    if cur < 55853 {
        upgrade_630(ctx, cur)?;
    }
    if cur < 56657 {
        upgrade_640(ctx, cur)?;
    }
    if cur < 57155 {
        upgrade_650(ctx, cur)?;
    }
    if cur < 58975 {
        upgrade_670(ctx, cur)?;
    }
    if cur < 60421 {
        upgrade_682(ctx, cur)?;
    }
    if cur < 61644 {
        upgrade_700(ctx, cur)?;
    }

    maybe_disable_link_manager(ctx, cur)?;
    maybe_disable_automattic_widgets(ctx)?;

    update_option_wp(ctx, "db_version", json!(target), None)?;
    update_option_wp(ctx, "db_upgraded", json!(true), None)?;
    Ok(())
}

/// `upgrade_230_options_table()` — drops the obsolete option_* columns of very old installs.
pub fn upgrade_230_options_table(ctx: &Ctx) {
    let t = ctx.db().options();
    for col in [
        "option_can_override",
        "option_type",
        "option_width",
        "option_height",
        "option_description",
        "option_admin_level",
    ] {
        let _ = ctx.db().query(&format!("ALTER TABLE {t} DROP {col}"), ());
    }
}

/// `upgrade_old_slugs()` — `old_slug` post meta becomes `_wp_old_slug`.
pub fn upgrade_old_slugs(ctx: &Ctx) -> RfResult<()> {
    ctx.db().query(
        &format!(
            "UPDATE {} SET meta_key = '_wp_old_slug' WHERE meta_key = 'old_slug'",
            ctx.db().postmeta()
        ),
        (),
    )?;
    Ok(())
}

/// `upgrade_230_old_tables()` — drops the pre-taxonomy category tables.
pub fn upgrade_230_old_tables(ctx: &Ctx) {
    let p = &ctx.db().prefix;
    for t in ["categories", "link2cat", "post2cat"] {
        let _ = ctx.db().query(&format!("DROP TABLE IF EXISTS {p}{t}"), ());
    }
}

fn with_roles(ctx: &Ctx, f: fn(&mut Roles)) -> RfResult<()> {
    let mut r = Roles::load(ctx);
    f(&mut r);
    r.save(ctx)?;
    Ok(())
}

/// `upgrade_250()`.
pub fn upgrade_250(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 6689 {
        with_roles(ctx, crate::roles::populate_roles_250)?;
    }
    Ok(())
}

/// `upgrade_252()` — clears every `user_activation_key`.
pub fn upgrade_252(ctx: &Ctx) -> RfResult<()> {
    ctx.db().query(
        &format!("UPDATE {} SET user_activation_key = ''", ctx.db().users()),
        (),
    )?;
    Ok(())
}

/// `upgrade_260()`.
pub fn upgrade_260(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 8000 {
        with_roles(ctx, crate::roles::populate_roles_260)?;
    }
    Ok(())
}

/// `upgrade_270()` — roles; unpublished posts with a zero date get `post_modified`.
pub fn upgrade_270(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 8980 {
        with_roles(ctx, crate::roles::populate_roles_270)?;
    }
    if cur < 8921 {
        ctx.db().query(
            &format!(
                "UPDATE {} SET post_date = post_modified WHERE post_date = '0000-00-00 00:00:00'",
                ctx.db().posts()
            ),
            (),
        )?;
    }
    Ok(())
}

/// `upgrade_280()` (single site: roles only).
pub fn upgrade_280(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 10360 {
        with_roles(ctx, crate::roles::populate_roles_280)?;
    }
    Ok(())
}

/// `upgrade_290()` — a threading depth of 1 means "threading off".
pub fn upgrade_290(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 11958 && value_intval(&get_option(ctx, "thread_comments_depth")) == 1 {
        update_option_wp(ctx, "thread_comments_depth", json!(2), None)?;
        update_option_wp(ctx, "thread_comments", json!(0), None)?;
    }
    Ok(())
}

/// `upgrade_300()` — roles; removes the pre-3.0 screen-option user meta.
pub fn upgrade_300(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 15093 {
        with_roles(ctx, crate::roles::populate_roles_300)?;
    }
    if wp_should_upgrade_global_tables(ctx) {
        let db = ctx.db();
        let prefix = rf_core::db::esc_like(&db.prefix);
        let l = |s: &str| rf_core::db::esc_like(s);
        let sql = format!(
            "DELETE FROM {} WHERE meta_key LIKE ? OR meta_key LIKE ? OR meta_key LIKE ? OR meta_key LIKE ? OR meta_key LIKE ? OR meta_key LIKE ? OR meta_key = 'manageedittagscolumnshidden' OR meta_key = 'managecategoriescolumnshidden' OR meta_key = 'manageedit-tagscolumnshidden' OR meta_key = 'manageeditcolumnshidden' OR meta_key = 'categories_per_page' OR meta_key = 'edit_tags_per_page'",
            db.usermeta()
        );
        db.query(
            &sql,
            (
                format!("{prefix}%{}%", l("meta-box-hidden")),
                format!("{prefix}%{}%", l("closedpostboxes")),
                format!("{prefix}%{}%{}%", l("manage-"), l("-columns-hidden")),
                format!("{prefix}%{}%", l("meta-box-order")),
                format!("{prefix}%{}%", l("metaboxorder")),
                format!("{prefix}%{}%", l("screen_layout")),
            ),
        )?;
    }
    Ok(())
}

/// `upgrade_330()`. The WordPress < 2.8 widget conversion (`sidebars_widgets` array
/// versions 1 and 2, which needs the registered widgets) is not ported; version-3 arrays
/// need no change, exactly like in WordPress.
pub fn upgrade_330(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 19061 && wp_should_upgrade_global_tables(ctx) {
        ctx.db().query(
            &format!(
                "DELETE FROM {} WHERE meta_key IN ('show_admin_bar_admin', 'plugins_last_view')",
                ctx.db().usermeta()
            ),
            (),
        )?;
    }
    if cur >= 11548 {
        return Ok(());
    }
    let sw = get_option_or(ctx, "sidebars_widgets", json!([]));
    let empty = !truthy(&sw) || matches!(&sw, Value::Object(m) if m.is_empty());
    if !(empty || sw.get("wp_inactive_widgets").is_some()) {
        let version = sw.get("array_version").map(value_intval).unwrap_or(1);
        if version != 3 {
            tracing::warn!(
                "upgrade_330(): sidebars_widgets array_version {version} conversion is not ported"
            );
        }
    }
    Ok(())
}

/// `upgrade_340()`.
pub fn upgrade_340(ctx: &Ctx, cur: u64) -> RfResult<()> {
    let db = ctx.db();
    if cur < 19798 {
        let _ = db.query(
            &format!("ALTER TABLE {} DROP COLUMN blog_id", db.options()),
            (),
        );
    }
    if cur < 19799 {
        let _ = db.query(
            &format!("ALTER TABLE {} DROP INDEX comment_approved", db.comments()),
            (),
        );
    }
    if cur < 20022 && wp_should_upgrade_global_tables(ctx) {
        db.query(
            &format!(
                "DELETE FROM {} WHERE meta_key = 'themes_last_view'",
                db.usermeta()
            ),
            (),
        )?;
    }
    if cur < 20080
        && db
            .get_var(
                &format!(
                    "SELECT autoload FROM {} WHERE option_name = 'uninstall_plugins'",
                    db.options()
                ),
                (),
            )?
            .as_deref()
            == Some("yes")
    {
        let v = get_option(ctx, "uninstall_plugins");
        delete_option(ctx, "uninstall_plugins")?;
        add_option(ctx, "uninstall_plugins", v, Some(false))?;
    }
    Ok(())
}

/// `upgrade_350()` — keeps the link manager for sites with links; removes the
/// `post-format-standard` term. (The `edit_{type}_per_page` user meta clean-up only
/// concerns post types/taxonomies with a `-` in their name — none of the built-in ones.)
pub fn upgrade_350(ctx: &Ctx, cur: u64) -> RfResult<()> {
    let db = ctx.db();
    if cur < 22006
        && truthy(&json!(
            db.get_var(&format!("SELECT link_id FROM {} LIMIT 1", db.links()), ())?
                .unwrap_or_default()
        ))
    {
        update_option_wp(ctx, "link_manager_enabled", json!(1), None)?;
    }
    if cur < 22422 {
        let tt = db.get_row(
            &format!(
                "SELECT t.term_id, tt.term_taxonomy_id FROM {} AS t INNER JOIN {} AS tt ON t.term_id = tt.term_id WHERE tt.taxonomy = 'post_format' AND t.slug = 'post-format-standard' LIMIT 1",
                db.terms(),
                db.term_taxonomy()
            ),
            (),
        )?;
        if let Some(row) = tt {
            wp_delete_term_simple(
                ctx,
                row.s("term_id").parse().unwrap_or(0),
                row.s("term_taxonomy_id").parse().unwrap_or(0),
                "post_format",
            )?;
        }
    }
    Ok(())
}

/// The database side of `wp_delete_term( $term_id, $taxonomy )` for a non-hierarchical
/// taxonomy: removes the object relationships, the term taxonomy row, its term meta and the
/// term itself when no other taxonomy shares it; fires `pre_delete_term`, `delete_term_taxonomy`,
/// `deleted_term_taxonomy`, `delete_term`, `delete_{$taxonomy}`.
pub fn wp_delete_term_simple(
    ctx: &Ctx,
    term_id: u64,
    tt_id: u64,
    taxonomy: &str,
) -> RfResult<bool> {
    if term_id == 0 || tt_id == 0 {
        return Ok(false);
    }
    let db = ctx.db();
    do_action(ctx, "pre_delete_term", &[json!(term_id), json!(taxonomy)]);
    let objects = db.get_col(
        &format!(
            "SELECT object_id FROM {} WHERE term_taxonomy_id = ?",
            db.term_relationships()
        ),
        (tt_id,),
    )?;
    db.query(
        &format!(
            "DELETE FROM {} WHERE term_taxonomy_id = ?",
            db.term_relationships()
        ),
        (tt_id,),
    )?;
    do_action(ctx, "delete_term_taxonomy", &[json!(tt_id)]);
    db.query(
        &format!(
            "DELETE FROM {} WHERE term_taxonomy_id = ?",
            db.term_taxonomy()
        ),
        (tt_id,),
    )?;
    do_action(ctx, "deleted_term_taxonomy", &[json!(tt_id)]);
    let shared = db.get_var(
        &format!(
            "SELECT COUNT(*) FROM {} WHERE term_id = ?",
            db.term_taxonomy()
        ),
        (term_id,),
    )?;
    if shared.as_deref().unwrap_or("0") == "0" {
        db.query(
            &format!("DELETE FROM {} WHERE term_id = ?", db.termmeta()),
            (term_id,),
        )?;
        db.query(
            &format!("DELETE FROM {} WHERE term_id = ?", db.terms()),
            (term_id,),
        )?;
    }
    let objects: Vec<Value> = objects.iter().map(|o| json!(o)).collect();
    do_action(
        ctx,
        "delete_term",
        &[
            json!(term_id),
            json!(tt_id),
            json!(taxonomy),
            Value::Null,
            json!(objects),
        ],
    );
    do_action(
        ctx,
        &format!("delete_{taxonomy}"),
        &[json!(term_id), json!(tt_id), Value::Null, json!(objects)],
    );
    wp_cache_flush(ctx);
    Ok(true)
}

/// `upgrade_370()`.
pub fn upgrade_370(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 25824 {
        wp_clear_scheduled_hook(ctx, "wp_auto_updates_maybe_update", &json!([]))?;
    }
    Ok(())
}

/// `upgrade_372()`.
pub fn upgrade_372(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 26148 {
        wp_clear_scheduled_hook(ctx, "wp_maybe_auto_update", &json!([]))?;
    }
    Ok(())
}

/// `upgrade_380()` — `deactivate_plugins( array( 'mp6/mp6.php' ), true )` (silent:
/// removes the plugin from `active_plugins`, no hooks).
pub fn upgrade_380(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 26691 {
        deactivate_plugins_silent(ctx, &["mp6/mp6.php"])?;
    }
    Ok(())
}

/// `deactivate_plugins( $plugins, true )` on a single site: removes the plugins from
/// `active_plugins` with `unset()` (the remaining keys are kept), without firing hooks.
pub fn deactivate_plugins_silent(ctx: &Ctx, plugins: &[&str]) -> RfResult<bool> {
    let current = get_option_or(ctx, "active_plugins", json!([]));
    let entries: Vec<(String, Value)> = match current {
        Value::Array(a) => a
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::Object(m) => m.into_iter().collect(),
        _ => Vec::new(),
    };
    let before = entries.len();
    let kept: Vec<(String, Value)> = entries
        .into_iter()
        .filter(|(_, p)| !plugins.iter().any(|x| x.trim() == to_php_string(p)))
        .collect();
    if kept.len() == before {
        return Ok(false);
    }
    let sequential = kept
        .iter()
        .enumerate()
        .all(|(i, (k, _))| *k == i.to_string());
    let value = if sequential {
        Value::Array(kept.into_iter().map(|(_, v)| v).collect())
    } else {
        Value::Object(kept.into_iter().collect())
    };
    update_option_wp(ctx, "active_plugins", value, None)
}

/// `upgrade_400()` — ensures `WPLANG` exists.
pub fn upgrade_400(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 29630 && get_option(ctx, "WPLANG") == Value::Bool(false) {
        let lang = ctx.cfg().constant("WPLANG").unwrap_or("").to_string();
        if !lang.is_empty() && crate::sanitize::get_available_languages(ctx).contains(&lang) {
            update_option_wp(ctx, "WPLANG", json!(lang), None)?;
        } else {
            rf_core::options::update_option(ctx, "WPLANG", json!(""), None)?;
        }
    }
    Ok(())
}

/// `upgrade_430()` — oversized-comment clean-up, term splitting flag/cron and utf8mb4
/// table conversion.
pub fn upgrade_430(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 32364 {
        upgrade_430_fix_comments(ctx)?;
    }
    if cur < 32814 {
        update_option_wp(ctx, "finished_splitting_shared_terms", json!(0), None)?;
        wp_schedule_single_event(
            ctx,
            ctx.time() + MINUTE_IN_SECONDS,
            "wp_split_shared_term_batch",
            json!([]),
        )?;
    }
    if cur < 33055 && ctx.db().charset == "utf8mb4" {
        let mut tables = wpdb_tables(ctx.db(), "all", false);
        if !wp_should_upgrade_global_tables(ctx) {
            let global = wpdb_tables(ctx.db(), "global", false);
            tables.retain(|t| !global.contains(t));
        }
        for t in tables {
            maybe_convert_table_to_utf8mb4(ctx, &t);
        }
    }
    Ok(())
}

/// `$wpdb->get_col_length( $table, $column )` — `(type, length)` with type `byte` or `char`;
/// `None` for column types without a length limit WordPress knows (or a missing column).
pub fn get_col_length(
    ctx: &Ctx,
    table: &str,
    column: &str,
) -> RfResult<Option<(&'static str, u64)>> {
    let rows = ctx
        .db()
        .get_results(&format!("SHOW FULL COLUMNS FROM `{table}`"), ())?;
    let Some(info) = rows
        .iter()
        .find(|r| r.s("Field").eq_ignore_ascii_case(column))
    else {
        return Ok(None);
    };
    let ty = info.s("Type");
    let (name, len) = match ty.split_once('(') {
        Some((n, rest)) => (n.to_ascii_lowercase(), rest.trim_matches(')').to_string()),
        None => (ty.to_ascii_lowercase(), String::new()),
    };
    let n = |s: &str| rf_core::php::intval(s).max(0) as u64;
    Ok(match name.as_str() {
        "char" | "varchar" => Some(("char", n(&len))),
        "binary" | "varbinary" => Some(("byte", n(&len))),
        "tinyblob" | "tinytext" => Some(("byte", 255)),
        "blob" | "text" => Some(("byte", 65_535)),
        "mediumblob" | "mediumtext" => Some(("byte", 16_777_215)),
        "longblob" | "longtext" => Some(("byte", 4_294_967_295)),
        _ => None,
    })
}

/// `upgrade_430_fix_comments()` — deletes comments created since 2015-04-26 whose HTML
/// content reached the column's byte limit (they could have been truncated to an exploit).
pub fn upgrade_430_fix_comments(ctx: &Ctx) -> RfResult<()> {
    let db = ctx.db();
    let (ty, length) =
        get_col_length(ctx, &db.comments(), "comment_content")?.unwrap_or(("byte", 65_535));
    if ty != "byte" || length == 0 {
        return Ok(());
    }
    let allowed_length = length as i64 - 10;
    let ids = db.get_col(
        &format!(
            "SELECT `comment_ID` FROM `{}`
			WHERE `comment_date_gmt` > '2015-04-26'
			AND LENGTH( `comment_content` ) >= {allowed_length}
			AND ( `comment_content` LIKE '%<%' OR `comment_content` LIKE '%>%' )",
            db.comments()
        ),
        (),
    )?;
    for id in ids {
        wp_delete_comment_force(ctx, id.parse().unwrap_or(0))?;
    }
    Ok(())
}

/// `wp_delete_comment( $comment_id, true )` — permanently deletes a comment: fires
/// `delete_comment`, moves its children up a level, deletes its meta (firing the
/// `delete_comment_meta`/`deleted_comment_meta` actions) and the row, fires
/// `deleted_comment`, recounts the post's approved comments (`wp_update_comment_count()`),
/// then fires `wp_set_comment_status` and the comment status transition actions.
pub fn wp_delete_comment_force(ctx: &Ctx, comment_id: u64) -> RfResult<bool> {
    let db = ctx.db();
    let comments = db.comments();
    let Some(comment) = db.get_row(
        &format!("SELECT * FROM {comments} WHERE comment_ID = ?"),
        (comment_id,),
    )?
    else {
        return Ok(false);
    };
    let cv = comment.to_value();
    do_action(
        ctx,
        "delete_comment",
        &[json!(comment.s("comment_ID")), cv.clone()],
    );
    let children = db.get_col(
        &format!("SELECT comment_ID FROM {comments} WHERE comment_parent = ?"),
        (comment_id,),
    )?;
    if !children.is_empty() {
        db.query(
            &format!("UPDATE {comments} SET comment_parent = ? WHERE comment_parent = ?"),
            (comment.s("comment_parent"), comment_id),
        )?;
    }
    let cm = db.commentmeta();
    let metas = db.get_results(
        &format!("SELECT meta_id, meta_key, meta_value FROM {cm} WHERE comment_id = ?"),
        (comment_id,),
    )?;
    for m in metas {
        let args = [
            json!([m.s("meta_id")]),
            json!(comment_id),
            json!(m.s("meta_key")),
            json!(m.s("meta_value")),
        ];
        do_action(ctx, "delete_comment_meta", &args);
        db.query(
            &format!("DELETE FROM {cm} WHERE meta_id = ?"),
            (m.s("meta_id"),),
        )?;
        do_action(ctx, "deleted_comment_meta", &args);
    }
    if db.query(
        &format!("DELETE FROM {comments} WHERE comment_ID = ?"),
        (comment_id,),
    )? == 0
    {
        return Ok(false);
    }
    do_action(
        ctx,
        "deleted_comment",
        &[json!(comment.s("comment_ID")), cv.clone()],
    );
    let post_id: u64 = comment.s("comment_post_ID").parse().unwrap_or(0);
    if post_id > 0 && comment.s("comment_approved") == "1" {
        wp_update_comment_count_now(ctx, post_id)?;
    }
    wp_cache_flush(ctx);
    do_action(
        ctx,
        "wp_set_comment_status",
        &[json!(comment.s("comment_ID")), json!("delete")],
    );
    // wp_transition_comment_status( 'delete', $comment->comment_approved, $comment )
    let old = match comment.s("comment_approved") {
        "0" | "hold" => "unapproved",
        "1" | "approve" => "approved",
        other => other,
    };
    if old != "delete" {
        do_action(
            ctx,
            "transition_comment_status",
            &[json!("delete"), json!(old), cv.clone()],
        );
        do_action(
            ctx,
            &format!("comment_{old}_to_delete"),
            std::slice::from_ref(&cv),
        );
    }
    do_action(
        ctx,
        &format!("comment_delete_{}", comment.s("comment_type")),
        &[json!(comment.s("comment_ID")), cv],
    );
    Ok(true)
}

/// `wp_update_comment_count_now( $post_id )` — stores the number of approved comments
/// (`pre_wp_update_comment_count_now` filter) and fires `wp_update_comment_count`.
pub fn wp_update_comment_count_now(ctx: &Ctx, post_id: u64) -> RfResult<bool> {
    let db = ctx.db();
    let Some(post) = db.get_row(
        &format!(
            "SELECT ID, comment_count, post_type FROM {} WHERE ID = ?",
            db.posts()
        ),
        (post_id,),
    )?
    else {
        return Ok(false);
    };
    let old: i64 = rf_core::php::intval(post.s("comment_count"));
    let new = rf_core::hooks::apply_filters(
        ctx,
        "pre_wp_update_comment_count_now",
        Value::Null,
        &[json!(old), json!(post_id)],
    );
    let new = if new.is_null() {
        let c = db.get_var(
            &format!(
                "SELECT COUNT(*) FROM {} WHERE comment_post_ID = ? AND comment_approved = '1'",
                db.comments()
            ),
            (post_id,),
        )?;
        rf_core::php::intval(c.as_deref().unwrap_or("0"))
    } else {
        value_intval(&new)
    };
    db.query(
        &format!("UPDATE {} SET comment_count = ? WHERE ID = ?", db.posts()),
        (new, post_id),
    )?;
    do_action(
        ctx,
        "wp_update_comment_count",
        &[json!(post_id), json!(new), json!(old)],
    );
    do_action(
        ctx,
        &format!("edit_post_{}", post.s("post_type")),
        &[json!(post_id), Value::Null],
    );
    do_action(ctx, "edit_post", &[json!(post_id), Value::Null]);
    Ok(true)
}

/// `upgrade_431()` — removes an erroneous `wp_batch_split_terms` cron entry.
pub fn upgrade_431(ctx: &Ctx) -> RfResult<()> {
    let mut crons = get_cron_array(ctx);
    if crons.contains_key("wp_batch_split_terms") {
        crons.shift_remove("wp_batch_split_terms");
        set_cron_array(ctx, crons)?;
    }
    Ok(())
}

/// `upgrade_440()` — `option_name` to VARCHAR(191); removes the `add_users` capability.
pub fn upgrade_440(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 34030 {
        let _ = ctx.db().query(
            &format!(
                "ALTER TABLE {} MODIFY option_name VARCHAR(191)",
                ctx.db().options()
            ),
            (),
        );
    }
    let mut roles = Roles::load(ctx);
    let names: Vec<String> = roles.roles.keys().cloned().collect();
    let mut changed = false;
    for r in names {
        if roles.has_cap(&r, "add_users") {
            roles.remove_cap(&r, "add_users");
            changed = true;
        }
    }
    if changed {
        roles.save(ctx)?;
    }
    Ok(())
}

/// The user option key (`$wpdb->get_blog_prefix() . $name`).
fn user_option_key(ctx: &Ctx, name: &str) -> String {
    format!("{}{name}", ctx.db().prefix)
}

/// `delete_user_setting( $names )` for the current user (`{prefix}user-settings`).
pub fn delete_user_setting(ctx: &Ctx, names: &[&str]) -> RfResult<bool> {
    let user_id = ctx.current_user_id();
    if user_id == 0 {
        return Ok(false);
    }
    let key = user_option_key(ctx, "user-settings");
    let raw = crate::users::get_user_meta_all(ctx, user_id, &key)?
        .into_iter()
        .next()
        .map(|v| to_php_string(&v))
        .unwrap_or_default();
    let mut settings: Vec<(String, String)> = Vec::new();
    for pair in raw.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        settings.push((rf_core::util::urldecode(k), rf_core::util::urldecode(v)));
    }
    let before = settings.len();
    settings.retain(|(k, _)| !names.contains(&k.as_str()));
    if settings.len() == before {
        return Ok(false);
    }
    let clean = |s: &str| {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect::<String>()
    };
    let mut out = String::new();
    for (k, v) in settings {
        let k = clean(&k);
        if !k.is_empty() && k != "0" {
            out.push_str(&format!("{k}={}&", clean(&v)));
        }
    }
    let out = out.trim_end_matches('&').to_string();
    crate::users::update_user_meta(ctx, user_id, &key, &json!(out))?;
    crate::users::update_user_meta(
        ctx,
        user_id,
        &user_option_key(ctx, "user-settings-time"),
        &json!(ctx.time()),
    )?;
    Ok(true)
}

/// `upgrade_450()`.
pub fn upgrade_450(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 36180 {
        wp_clear_scheduled_hook(ctx, "wp_maybe_auto_update", &json!([]))?;
    }
    delete_user_setting(ctx, &["wplink"])?;
    Ok(())
}

/// `upgrade_460()`.
pub fn upgrade_460(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 37854 {
        ctx.db().query(
            &format!("DELETE FROM {} WHERE meta_key = ?", ctx.db().postmeta()),
            ("_post_restored_from",),
        )?;
    }
    if cur < 37965
        && let Value::Object(mut plugins) = get_option_or(ctx, "uninstall_plugins", json!([]))
        && !plugins.is_empty()
    {
        plugins.retain(
            |_, cb| !matches!(cb, Value::Array(a) if a.first().is_some_and(|f| f.is_object())),
        );
        update_option_wp(ctx, "uninstall_plugins", Value::Object(plugins), None)?;
    }
    Ok(())
}

/// `upgrade_510()`.
pub fn upgrade_510(ctx: &Ctx) -> RfResult<()> {
    delete_option(ctx, "upgrade_500_was_gutenberg_active")?;
    Ok(())
}

/// Whether a user has a (primitive) capability through their roles or user caps.
pub fn user_can(ctx: &Ctx, user_id: u64, cap: &str) -> bool {
    if user_id == 0 {
        return false;
    }
    let roles = Roles::load(ctx);
    let key = format!("{}capabilities", ctx.db().prefix);
    let caps = crate::users::get_user_meta_all(ctx, user_id, &key)
        .ok()
        .and_then(|v| v.into_iter().next());
    let Some(Value::Object(caps)) = caps else {
        return false;
    };
    let mut all = Map::new();
    for (role, granted) in &caps {
        if truthy(granted) && roles.has_role(role) {
            all.extend(roles.caps(role));
        }
    }
    all.extend(caps);
    all.get(cap).is_some_and(truthy)
}

/// `upgrade_530()` — resets `admin_email_lifespan` unless the current user can manage options.
pub fn upgrade_530(ctx: &Ctx) -> RfResult<()> {
    if !user_can(ctx, ctx.current_user_id(), "manage_options") {
        update_option_wp(ctx, "admin_email_lifespan", json!(0), None)?;
    }
    Ok(())
}

/// `upgrade_550()` — renames the comment allow/deny list options; schedules the comment
/// type batch.
pub fn upgrade_550(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 48121 {
        let v = get_option_or(ctx, "comment_whitelist", json!(""));
        update_option_wp(ctx, "comment_previously_approved", v, None)?;
        delete_option(ctx, "comment_whitelist")?;
    }
    if cur < 48575 {
        let mut list = get_option(ctx, "blacklist_keys");
        if list == Value::Bool(false) {
            list = get_option(ctx, "blocklist_keys");
        }
        update_option_wp(ctx, "disallowed_keys", list, None)?;
        delete_option(ctx, "blacklist_keys")?;
        delete_option(ctx, "blocklist_keys")?;
    }
    if cur < 48748 {
        update_option_wp(ctx, "finished_updating_comment_type", json!(0), None)?;
        wp_schedule_single_event(
            ctx,
            ctx.time() + MINUTE_IN_SECONDS,
            "wp_update_comment_type_batch",
            json!([]),
        )?;
    }
    Ok(())
}

/// `upgrade_560()`. The `.htaccess` regeneration (`save_mod_rewrite_rules()`) is not
/// applicable to RustFolio and is skipped.
pub fn upgrade_560(ctx: &Ctx, cur: u64) -> RfResult<()> {
    let db = ctx.db();
    if cur < 49572 {
        let exists = db.get_var(
            &format!("SHOW COLUMNS FROM {} LIKE 'post_category'", db.posts()),
            (),
        )?;
        if exists.is_some() {
            db.query(
                &format!("ALTER TABLE {} DROP COLUMN `post_category`", db.posts()),
                (),
            )?;
        }
        update_option_wp(ctx, "auto_update_core_major", json!("unset"), None)?;
    }
    if cur < 49735 {
        crate::util::delete_transient_installing(ctx, "dirsize_cache");
    }
    if cur < 49752 {
        let r = db.get_results(
            &format!("SELECT 1 FROM {} WHERE meta_key = ? LIMIT 1", db.usermeta()),
            ("_application_passwords",),
        )?;
        if !r.is_empty() {
            update_option_wp(ctx, "using_application_passwords", json!(1), Some(false))?;
        }
    }
    Ok(())
}

/// `upgrade_590()` — removes falsy entries from the cron array.
pub fn upgrade_590(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 51917 {
        let crons = get_cron_array(ctx);
        if !crons.is_empty() {
            let filtered: Map<String, Value> =
                crons.into_iter().filter(|(_, v)| truthy(v)).collect();
            set_cron_array(ctx, filtered)?;
        }
    }
    Ok(())
}

/// `upgrade_600()` — stores `user_count`.
pub fn upgrade_600(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 53011 {
        crate::users::wp_update_user_counts(ctx)?;
    }
    Ok(())
}

/// `upgrade_630()` — re-adds `can_compress_scripts` as an autoloaded option.
pub fn upgrade_630(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 55853 {
        let v = get_option(ctx, "can_compress_scripts");
        if v != Value::Bool(false) {
            delete_option(ctx, "can_compress_scripts")?;
            add_option(ctx, "can_compress_scripts", v, Some(true))?;
        }
    }
    Ok(())
}

/// `upgrade_640()` — enables attachment pages for existing sites; drops the
/// `wp_https_detection` cron.
pub fn upgrade_640(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 56657 {
        update_option_wp(ctx, "wp_attachment_pages_enabled", json!(1), None)?;
        if wp_get_scheduled_event(ctx, "wp_https_detection", &json!([])).is_some() {
            wp_clear_scheduled_hook(ctx, "wp_https_detection", &json!([]))?;
        }
    }
    Ok(())
}

/// `upgrade_650()` — `autoload = off` for the theme mods of inactive themes.
pub fn upgrade_650(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 57155 {
        let stylesheet = rf_core::hooks::apply_filters_str(
            ctx,
            "stylesheet",
            get_option_str(ctx, "stylesheet"),
            &[],
        );
        let names = ctx.db().get_col(
            &format!(
                "SELECT option_name FROM {} WHERE autoload = 'yes' AND option_name != ? AND option_name LIKE ?",
                ctx.db().options()
            ),
            (format!("theme_mods_{stylesheet}"), format!("{}%", rf_core::db::esc_like("theme_mods_"))),
        )?;
        let map: Vec<(String, bool)> = names.into_iter().map(|n| (n, false)).collect();
        wp_set_option_autoload_values(ctx, &map)?;
    }
    Ok(())
}

/// `upgrade_670()` — `autoload = off` for a list of rarely used options.
pub fn upgrade_670(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 58975 {
        let options = [
            "recently_activated",
            "_wp_suggested_policy_text_has_changed",
            "dashboard_widget_options",
            "ftp_credentials",
            "adminhash",
            "nav_menu_options",
            "wp_force_deactivated_plugins",
            "delete_blog_hash",
            "allowedthemes",
            "recovery_keys",
            "https_detection_errors",
            "fresh_site",
        ];
        let map: Vec<(String, bool)> = options.iter().map(|o| (o.to_string(), false)).collect();
        wp_set_option_autoload_values(ctx, &map)?;
    }
    Ok(())
}

/// `upgrade_682()` — Ping-O-Matic and Twingly ping URLs to HTTPS.
pub fn upgrade_682(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 60421 {
        let value = get_option_str(ctx, "ping_sites");
        let urls: Vec<String> = value
            .split('\n')
            .map(|u| {
                let u = crate::sanitize::sanitize_url(ctx, u.trim());
                let t = rf_core::util::trailingslashit(&u);
                if t.ends_with("://rpc.pingomatic.com/") || t.ends_with("://rpc.twingly.com/") {
                    rf_core::links::set_url_scheme(ctx, &u, Some("https"))
                } else {
                    u
                }
            })
            .filter(|u| !u.is_empty() && u != "0")
            .collect();
        update_option_wp(ctx, "ping_sites", json!(urls.join("\n")), None)?;
    }
    Ok(())
}

/// `upgrade_700()` — users with the removed `fresh` admin color get `modern`.
pub fn upgrade_700(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur < 61644 {
        ctx.db().query(
            &format!(
                "UPDATE {} SET meta_value = ? WHERE meta_key = ? AND meta_value = ?",
                ctx.db().usermeta()
            ),
            ("modern", "admin_color", "fresh"),
        )?;
    }
    Ok(())
}

/// `maybe_disable_link_manager()`.
pub fn maybe_disable_link_manager(ctx: &Ctx, cur: u64) -> RfResult<()> {
    if cur >= 22006
        && rf_core::options::get_option_bool(ctx, "link_manager_enabled")
        && ctx
            .db()
            .get_var(
                &format!("SELECT link_id FROM {} LIMIT 1", ctx.db().links()),
                (),
            )?
            .is_none()
    {
        update_option_wp(ctx, "link_manager_enabled", json!(0), None)?;
    }
    Ok(())
}

/// `maybe_disable_automattic_widgets()`.
pub fn maybe_disable_automattic_widgets(ctx: &Ctx) -> RfResult<()> {
    let plugins = get_option_raw(ctx, "active_plugins");
    let mut list: Vec<Value> = match plugins {
        Value::Array(a) => a,
        Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        Value::Null | Value::Bool(false) => Vec::new(),
        other => vec![other],
    };
    if let Some(pos) = list
        .iter()
        .position(|p| to_php_string(p).rsplit('/').next() == Some("widgets.php"))
    {
        list.remove(pos);
        update_option_wp(ctx, "active_plugins", Value::Array(list), None)?;
    }
    Ok(())
}

/// `pre_schema_upgrade()` — schema fixes that must run before `dbDelta()`.
pub fn pre_schema_upgrade(ctx: &Ctx, cur: u64) {
    let db = ctx.db();
    let q = |sql: String| {
        if let Err(e) = db.query(&sql, ()) {
            tracing::debug!("pre_schema_upgrade: {e} ({sql})");
        }
    };
    if cur < 11557 {
        let o = db.options();
        q(format!(
            "DELETE o1 FROM {o} AS o1 JOIN {o} AS o2 USING (`option_name`) WHERE o2.option_id > o1.option_id"
        ));
        q(format!(
            "ALTER TABLE {o} DROP PRIMARY KEY, ADD PRIMARY KEY(option_id)"
        ));
        q(format!("ALTER TABLE {o} DROP INDEX option_name"));
    }
    if cur < 31351 {
        if wp_should_upgrade_global_tables(ctx) {
            q(format!(
                "ALTER TABLE {} DROP INDEX meta_key, ADD INDEX meta_key(meta_key(191))",
                db.usermeta()
            ));
        }
        q(format!(
            "ALTER TABLE {} DROP INDEX slug, ADD INDEX slug(slug(191))",
            db.terms()
        ));
        q(format!(
            "ALTER TABLE {} DROP INDEX name, ADD INDEX name(name(191))",
            db.terms()
        ));
        q(format!(
            "ALTER TABLE {} DROP INDEX meta_key, ADD INDEX meta_key(meta_key(191))",
            db.commentmeta()
        ));
        q(format!(
            "ALTER TABLE {} DROP INDEX meta_key, ADD INDEX meta_key(meta_key(191))",
            db.postmeta()
        ));
        q(format!(
            "ALTER TABLE {} DROP INDEX post_name, ADD INDEX post_name(post_name(191))",
            db.posts()
        ));
    }
    if cur < 34978 {
        let tm = db.termmeta();
        let has_table = db
            .get_var(&format!("SHOW TABLES LIKE '{tm}'"), ())
            .ok()
            .flatten()
            .is_some();
        let has_index = db
            .get_results(
                &format!("SHOW INDEX FROM {tm} WHERE Column_name = 'meta_key'"),
                (),
            )
            .map(|r| !r.is_empty())
            .unwrap_or(false);
        if has_table && has_index {
            q(format!(
                "ALTER TABLE {tm} DROP INDEX meta_key, ADD INDEX meta_key(meta_key(191))"
            ));
            maybe_convert_table_to_utf8mb4(ctx, &tm);
        }
    }
}

/// `wp_set_option_autoload_values( $options )` — sets `autoload` to `on`/`off` for the
/// given options (only rows whose value differs are updated). Returns option → changed.
pub fn wp_set_option_autoload_values(
    ctx: &Ctx,
    options: &[(String, bool)],
) -> RfResult<Map<String, Value>> {
    let mut results = Map::new();
    if options.is_empty() {
        return Ok(results);
    }
    let mut on: Vec<String> = Vec::new();
    let mut off: Vec<String> = Vec::new();
    for (name, autoload) in options {
        if *autoload {
            on.push(name.clone())
        } else {
            off.push(name.clone())
        }
        results.insert(name.clone(), json!(false));
    }
    let db = ctx.db();
    let table = db.options();
    let mut where_parts = Vec::new();
    let mut args: Vec<String> = Vec::new();
    for (al, list) in [("on", &on), ("off", &off)] {
        if list.is_empty() {
            continue;
        }
        where_parts.push(format!(
            "autoload != ? AND option_name IN ({})",
            rf_core::db::placeholders(list.len())
        ));
        args.push(al.to_string());
        args.extend(list.iter().cloned());
    }
    let to_update = db.get_col(
        &format!(
            "SELECT option_name FROM {table} WHERE {}",
            where_parts.join(" OR ")
        ),
        rf_core::db::params(&args),
    )?;
    if to_update.is_empty() {
        return Ok(results);
    }
    for (al, list) in [("on", &on), ("off", &off)] {
        let sel: Vec<String> = list
            .iter()
            .filter(|o| to_update.contains(o))
            .cloned()
            .collect();
        if sel.is_empty() {
            continue;
        }
        let mut p = vec![al.to_string()];
        p.extend(sel.iter().cloned());
        let n = db.query(
            &format!(
                "UPDATE {table} SET autoload = ? WHERE option_name IN ({})",
                rf_core::db::placeholders(sel.len())
            ),
            rf_core::db::params(&p),
        )?;
        if n > 0 {
            for o in sel {
                results.insert(o, json!(true));
            }
        }
    }
    reset_alloptions_cache(ctx);
    {
        let mut c = ctx.cache.borrow_mut();
        for (name, _) in options {
            c.delete(name, "options");
        }
    }
    Ok(results)
}

/// `wp_set_options_autoload( $options, $autoload )`.
pub fn wp_set_options_autoload(
    ctx: &Ctx,
    options: &[&str],
    autoload: bool,
) -> RfResult<Map<String, Value>> {
    let list: Vec<(String, bool)> = options.iter().map(|o| (o.to_string(), autoload)).collect();
    wp_set_option_autoload_values(ctx, &list)
}

/// `translate_level_to_role( $level )`.
pub fn translate_level_to_role(level: i64) -> &'static str {
    match level {
        8..=10 => "administrator",
        5..=7 => "editor",
        2..=4 => "author",
        1 => "contributor",
        _ => "subscriber",
    }
}

/// `deslash( $content )` — collapses runs of backslashes before quotes and elsewhere.
pub fn deslash(content: &str) -> String {
    let re1 = regex::Regex::new(r"\\+'").unwrap();
    let re2 = regex::Regex::new(r#"\\+""#).unwrap();
    let re3 = regex::Regex::new(r"\\+").unwrap();
    let c = re1.replace_all(content, "'");
    let c = re2.replace_all(&c, "\"");
    re3.replace_all(&c, "\\").into_owned()
}

/// Convenience: the `WP_Error` produced by `wpdb::check_database_version()`, if any.
pub fn check_database_version(ctx: &Ctx) -> Option<WpError> {
    let v = db_version(&db_server_info(ctx));
    (version_compare(&v, REQUIRED_MYSQL_VERSION) < 0).then(|| {
        WpError::new(
            "database_version",
            format!(
                "<strong>Error:</strong> WordPress {} requires MySQL {} or higher",
                rf_core::WP_VERSION,
                REQUIRED_MYSQL_VERSION
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_to_roles() {
        assert_eq!(translate_level_to_role(10), "administrator");
        assert_eq!(translate_level_to_role(7), "editor");
        assert_eq!(translate_level_to_role(2), "author");
        assert_eq!(translate_level_to_role(1), "contributor");
        assert_eq!(translate_level_to_role(0), "subscriber");
    }

    #[test]
    fn deslash_like_php() {
        assert_eq!(deslash(r#"a\\\'b\\"c\\\\d"#), r#"a'b"c\d"#);
    }
}
