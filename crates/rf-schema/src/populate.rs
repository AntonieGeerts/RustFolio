//! Port of `populate_options()` (wp-admin/includes/schema.php): the default option set a
//! WordPress 7.1.5 install writes, in the same order, with the same values, serialization
//! and autoload flags.

use crate::cron::MONTH_IN_SECONDS;
use crate::l10n::{__, _x};
use crate::sanitize::sanitize_option;
use crate::util::{get_option_raw, reset_alloptions_cache};
use rf_core::hooks::do_action;
use rf_core::options::{delete_option, update_option};
use rf_core::php::{maybe_serialize, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// Arguments for [`populate_options`].
#[derive(Debug, Clone, Default)]
pub struct PopulateOptions {
    /// `wp_guess_url()` — the site URL used for `siteurl` and `home` (trailing slash removed).
    pub guess_url: String,
    /// Custom `$key => $value` pairs overriding/extending the defaults (`$options`).
    pub options: Map<String, Value>,
    /// `$wp_current_db_version` during an upgrade (used for `initial_db_version`); `None`
    /// or 0 on a fresh install.
    pub current_db_version: Option<u64>,
}

/// Options that are created with `autoload = off`.
pub const FAT_OPTIONS: [&str; 5] = [
    "moderation_keys",
    "recently_edited",
    "disallowed_keys",
    "uninstall_plugins",
    "auto_plugin_theme_update_emails",
];

/// Obsolete options deleted by `populate_options()` (`$unusedoptions`, duplicates kept).
pub const UNUSED_OPTIONS: &[&str] = &[
    "blodotgsping_url",
    "bodyterminator",
    "emailtestonly",
    "phoneemail_separator",
    "smilies_directory",
    "subjectprefix",
    "use_bbcode",
    "use_blodotgsping",
    "use_phoneemail",
    "use_quicktags",
    "use_weblogsping",
    "weblogs_cache_file",
    "use_preview",
    "use_htmltrans",
    "smilies_directory",
    "fileupload_allowedusers",
    "use_phoneemail",
    "default_post_status",
    "default_post_category",
    "archive_mode",
    "time_difference",
    "links_minadminlevel",
    "links_use_adminlevels",
    "links_rating_type",
    "links_rating_char",
    "links_rating_ignore_zero",
    "links_rating_single_image",
    "links_rating_image0",
    "links_rating_image1",
    "links_rating_image2",
    "links_rating_image3",
    "links_rating_image4",
    "links_rating_image5",
    "links_rating_image6",
    "links_rating_image7",
    "links_rating_image8",
    "links_rating_image9",
    "links_recently_updated_time",
    "links_recently_updated_prepend",
    "links_recently_updated_append",
    "weblogs_cacheminutes",
    "comment_allowed_tags",
    "search_engine_friendly_urls",
    "default_geourl_lat",
    "default_geourl_lon",
    "use_default_geourl",
    "weblogs_xml_url",
    "new_users_can_blog",
    "_wpnonce",
    "_wp_http_referer",
    "Update",
    "action",
    "rich_editing",
    "autosave_interval",
    "deactivated_plugins",
    "can_compress_scripts",
    "page_uris",
    "update_core",
    "update_plugins",
    "update_themes",
    "doing_cron",
    "random_seed",
    "rss_excerpt_length",
    "secret",
    "use_linksupdate",
    "default_comment_status_page",
    "wporg_popular_tags",
    "what_to_show",
    "rss_language",
    "language",
    "enable_xmlrpc",
    "enable_app",
    "embed_autourls",
    "default_post_edit_rows",
    "gzipcompression",
    "advanced_edit",
];

/// `WP_Theme::$default_themes`, oldest first.
pub const CORE_DEFAULT_THEMES: [&str; 17] = [
    "classic",
    "default",
    "twentyten",
    "twentyeleven",
    "twentytwelve",
    "twentythirteen",
    "twentyfourteen",
    "twentyfifteen",
    "twentysixteen",
    "twentyseventeen",
    "twentynineteen",
    "twentytwenty",
    "twentytwentyone",
    "twentytwentytwo",
    "twentytwentythree",
    "twentytwentyfour",
    "twentytwentyfive",
];

fn theme_exists(ctx: &Ctx, slug: &str) -> bool {
    !slug.is_empty()
        && ctx
            .cfg()
            .themes_dir()
            .join(slug)
            .join("style.css")
            .is_file()
}

/// Read the `Template:` header of a theme's style.css (parent theme of a child theme).
fn theme_template(ctx: &Ctx, slug: &str) -> Option<String> {
    let css = std::fs::read_to_string(ctx.cfg().themes_dir().join(slug).join("style.css")).ok()?;
    let head: String = css.chars().take(8192).collect();
    for line in head.lines() {
        let l = line.trim_start_matches(|c: char| c == '*' || c == '/' || c.is_whitespace());
        if let Some(rest) = l.strip_prefix("Template:") {
            let t = rest.trim().trim_end_matches("*/").trim().to_string();
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    None
}

/// The `(stylesheet, template)` pair `populate_options()` picks: `WP_DEFAULT_THEME` if it
/// exists, else the newest installed core default theme (`WP_Theme::get_core_default_theme()`),
/// else `WP_DEFAULT_THEME` as-is.
pub fn default_theme(ctx: &Ctx) -> (String, String) {
    let wp_default = ctx
        .cfg()
        .constant("WP_DEFAULT_THEME")
        .unwrap_or("twentytwentyfive")
        .to_string();
    let theme = if theme_exists(ctx, &wp_default) {
        Some(wp_default.clone())
    } else {
        CORE_DEFAULT_THEMES
            .iter()
            .rev()
            .find(|t| theme_exists(ctx, t))
            .map(|t| t.to_string())
    };
    match theme {
        Some(t) => {
            let template = theme_template(ctx, &t).unwrap_or_else(|| t.clone());
            (t, template)
        }
        None => (wp_default.clone(), wp_default),
    }
}

/// The `$defaults` array of `populate_options()` (before custom options are merged), in
/// WordPress' order. `now` is `time()`; `current_db_version` is `$wp_current_db_version`.
pub fn default_options(
    ctx: &Ctx,
    guess_url: &str,
    now: i64,
    current_db_version: Option<u64>,
) -> Map<String, Value> {
    let (stylesheet, template) = default_theme(ctx);
    let mut timezone_string = json!("");
    let mut gmt_offset = json!(0);
    let offset_or_tz = _x(ctx, "0", "default GMT offset or timezone string");
    if rf_core::php::is_numeric(&offset_or_tz) {
        gmt_offset = json!(offset_or_tz);
    } else if !offset_or_tz.is_empty()
        && offset_or_tz != "0"
        && offset_or_tz.parse::<chrono_tz::Tz>().is_ok()
    {
        timezone_string = json!(offset_or_tz);
    }
    let db_version = rf_core::WP_DB_VERSION;
    let mut d = Map::new();
    let mut put = |k: &str, v: Value| {
        d.insert(k.to_string(), v);
    };
    put("siteurl", json!(guess_url));
    put("home", json!(guess_url));
    put("blogname", json!(__(ctx, "My Site")));
    put("blogdescription", json!(""));
    put("users_can_register", json!(0));
    put("admin_email", json!("you@example.com"));
    put("start_of_week", json!(_x(ctx, "1", "start of week")));
    put("use_balanceTags", json!(0));
    put("use_smilies", json!(1));
    put("require_name_email", json!(1));
    put("comments_notify", json!(1));
    put("posts_per_rss", json!(10));
    put("rss_use_excerpt", json!(0));
    put("mailserver_url", json!("mail.example.com"));
    put("mailserver_login", json!("login@example.com"));
    put("mailserver_pass", json!(""));
    put("mailserver_port", json!(110));
    put("default_category", json!(1));
    put("default_comment_status", json!("open"));
    put("default_ping_status", json!("open"));
    put("default_pingback_flag", json!(1));
    put("posts_per_page", json!(10));
    put("date_format", json!(__(ctx, "F j, Y")));
    put("time_format", json!(__(ctx, "g:i a")));
    put("links_updated_date_format", json!(__(ctx, "F j, Y g:i a")));
    put("comment_moderation", json!(0));
    put("moderation_notify", json!(1));
    put("permalink_structure", json!(""));
    put("rewrite_rules", json!(""));
    put("hack_file", json!(0));
    put("blog_charset", json!("UTF-8"));
    put("moderation_keys", json!(""));
    put("active_plugins", json!([]));
    put("category_base", json!(""));
    put("ping_sites", json!("https://rpc.pingomatic.com/"));
    put("comment_max_links", json!(2));
    put("gmt_offset", gmt_offset);
    // 1.5.0
    put("default_email_category", json!(1));
    put("recently_edited", json!(""));
    put("template", json!(template));
    put("stylesheet", json!(stylesheet));
    put("comment_registration", json!(0));
    put("html_type", json!("text/html"));
    // 1.5.1
    put("use_trackback", json!(0));
    // 2.0.0
    put("default_role", json!("subscriber"));
    put("db_version", json!(db_version));
    // 2.0.1
    put("uploads_use_yearmonth_folders", json!(1));
    put("upload_path", json!(""));
    // 2.1.0
    put("blog_public", json!("1"));
    put("default_link_category", json!(2));
    put("show_on_front", json!("posts"));
    // 2.2.0
    put("tag_base", json!(""));
    // 2.5.0
    put("show_avatars", json!("1"));
    put("avatar_rating", json!("G"));
    put("upload_url_path", json!(""));
    put("thumbnail_size_w", json!(150));
    put("thumbnail_size_h", json!(150));
    put("thumbnail_crop", json!(1));
    put("medium_size_w", json!(300));
    put("medium_size_h", json!(300));
    // 2.6.0
    put("avatar_default", json!("mystery"));
    // 2.7.0
    put("large_size_w", json!(1024));
    put("large_size_h", json!(1024));
    put("image_default_link_type", json!("none"));
    put("image_default_size", json!(""));
    put("image_default_align", json!(""));
    put("close_comments_for_old_posts", json!(0));
    put("close_comments_days_old", json!(14));
    put("thread_comments", json!(1));
    put("thread_comments_depth", json!(5));
    put("page_comments", json!(0));
    put("comments_per_page", json!(50));
    put("default_comments_page", json!("newest"));
    put("comment_order", json!("asc"));
    put("sticky_posts", json!([]));
    put("widget_categories", json!([]));
    put("widget_text", json!([]));
    put("widget_rss", json!([]));
    put("uninstall_plugins", json!([]));
    // 2.8.0
    put("timezone_string", timezone_string);
    // 3.0.0
    put("page_for_posts", json!(0));
    put("page_on_front", json!(0));
    // 3.1.0
    put("default_post_format", json!(0));
    // 3.5.0
    put("link_manager_enabled", json!(0));
    // 4.3.0
    put("finished_splitting_shared_terms", json!(1));
    put("site_icon", json!(0));
    // 4.4.0
    put("medium_large_size_w", json!(768));
    put("medium_large_size_h", json!(0));
    // 4.9.6
    put("wp_page_for_privacy_policy", json!(0));
    // 4.9.8
    put("show_comments_cookies_opt_in", json!(1));
    // 5.3.0
    put("admin_email_lifespan", json!(now + 6 * MONTH_IN_SECONDS));
    // 5.5.0
    put("disallowed_keys", json!(""));
    put("comment_previously_approved", json!(1));
    put("auto_plugin_theme_update_emails", json!([]));
    // 5.6.0
    put("auto_update_core_dev", json!("enabled"));
    put("auto_update_core_minor", json!("enabled"));
    put("auto_update_core_major", json!("enabled"));
    // 5.8.0
    put("wp_force_deactivated_plugins", json!([]));
    // 6.4.0
    put("wp_attachment_pages_enabled", json!(0));
    // 6.9.0
    put("wp_notes_notify", json!(1));
    // 3.3.0 (single site)
    let initial = match current_db_version {
        Some(c) if c != 0 && c < db_version => c,
        _ => db_version,
    };
    put("initial_db_version", json!(initial));
    d
}

/// `delete_expired_transients( true )` — removes expired transients and site transients
/// (with their timeout rows) from the options table.
pub fn delete_expired_transients(ctx: &Ctx) -> RfResult<()> {
    let t = ctx.db().options();
    let now = ctx.time();
    ctx.db().query(
        &format!(
            "DELETE a, b FROM {t} a, {t} b
			WHERE a.option_name LIKE ?
			AND a.option_name NOT LIKE ?
			AND b.option_name = CONCAT( '_transient_timeout_', SUBSTRING( a.option_name, 12 ) )
			AND b.option_value < ?"
        ),
        (r"\_transient\_%", r"\_transient\_timeout\_%", now),
    )?;
    ctx.db().query(
        &format!(
            "DELETE a, b FROM {t} a, {t} b
				WHERE a.option_name LIKE ?
				AND a.option_name NOT LIKE ?
				AND b.option_name = CONCAT( '_site_transient_timeout_', SUBSTRING( a.option_name, 17 ) )
				AND b.option_value < ?"
        ),
        (
            r"\_site\_transient\_%",
            r"\_site\_transient\_timeout\_%",
            now,
        ),
    )?;
    reset_alloptions_cache(ctx);
    Ok(())
}

/// `populate_options( $options )` — inserts every default option that does not exist yet
/// (one multi-row `INSERT`, `autoload` = `on`, or `off` for [`FAT_OPTIONS`]), makes sure
/// `home` is set, deletes obsolete options and expired transients. Fires `populate_options`.
pub fn populate_options(ctx: &Ctx, args: &PopulateOptions) -> RfResult<()> {
    do_action(ctx, "populate_options", &[]);

    let defaults = default_options(ctx, &args.guess_url, ctx.time(), args.current_db_version);
    // wp_parse_args( $options, $defaults )
    let mut options = defaults;
    for (k, v) in &args.options {
        options.insert(k.clone(), v.clone());
    }

    let db = ctx.db();
    let table = db.options();
    let keys: Vec<&String> = options.keys().collect();
    let existing: Vec<String> = db.get_col(
        &format!(
            "SELECT option_name FROM {table} WHERE option_name in ( {} )",
            rf_core::db::placeholders(keys.len())
        ),
        rf_core::db::params(&keys.iter().map(|k| k.to_string()).collect::<Vec<_>>()),
    )?;

    let mut rows: Vec<rf_core::db::DbValue> = Vec::new();
    let mut n = 0;
    for (option, value) in &options {
        if existing.iter().any(|e| e == option) {
            continue;
        }
        let autoload = if FAT_OPTIONS.contains(&option.as_str()) {
            "off"
        } else {
            "on"
        };
        let value = maybe_serialize(&sanitize_option(ctx, option, value.clone()));
        rows.push(option.clone().into());
        rows.push(value.into());
        rows.push(autoload.into());
        n += 1;
    }
    if n > 0 {
        let values = vec!["(?, ?, ?)"; n].join(", ");
        db.query(
            &format!("INSERT INTO {table} (option_name, option_value, autoload) VALUES {values}"),
            rf_core::db::DbParams::Positional(rows),
        )?;
        reset_alloptions_cache(ctx);
    }

    // In case it is set, but blank, update "home".
    if !truthy(&get_option_raw(ctx, "home")) {
        update_option(ctx, "home", json!(args.guess_url), None)?;
    }

    for option in UNUSED_OPTIONS {
        delete_option(ctx, option)?;
    }

    // Delete obsolete magpie stuff.
    db.query(
        &format!("DELETE FROM {table} WHERE option_name REGEXP '^rss_[0-9a-f]{{32}}(_ts)?$'"),
        (),
    )?;

    delete_expired_transients(ctx)?;
    Ok(())
}
