//! Port of `wp_install()`, `wp_install_defaults()`,
//! `wp_install_maybe_enable_pretty_permalinks()` and `wp_new_blog_notification()`
//! (wp-admin/includes/upgrade.php).

use crate::cron::{HOUR_IN_SECONDS, wp_schedule_event, wp_unschedule_hook};
use crate::l10n::{__, _x, sprintf};
use crate::populate::{PopulateOptions, populate_options};
use crate::roles::populate_roles;
use crate::sanitize::sanitize_title;
use crate::upgrade::{make_db_current_silent, wp_check_mysql_version};
use crate::users::{
    set_role, update_user_meta, username_exists, wp_create_user, wp_update_user_url,
};
use crate::util::{current_time_mysql, update_option_wp, wp_cache_flush, wp_slash};
use rf_core::db::DbValue;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::options::get_option_str;
use rf_core::{Ctx, Map, RfResult, Value, json};

/// Callback that sends an email (`wp_mail()`); returns whether it was accepted.
pub type MailFn<'a> = &'a dyn Fn(&Ctx, &InstalledEmail) -> bool;

/// Callback used by [`wp_install_maybe_enable_pretty_permalinks`]: performs
/// `wp_remote_get( $url, array( 'timeout' => 5 ) )` and returns the response's
/// `X-Pingback` header (or `None` on error / missing header).
pub type PingbackProbeFn<'a> = &'a dyn Fn(&Ctx, &str) -> Option<String>;

/// Arguments of [`install`] (`wp_install( $blog_title, $user_name, $user_email, $is_public,
/// '', $user_password, $language )`).
pub struct InstallArgs<'a> {
    /// Site title.
    pub blog_title: String,
    /// The administrator's user name (should already satisfy `sanitize_user( $name, true )`).
    pub user_name: String,
    /// The administrator's email.
    pub user_email: String,
    /// `blog_public` — whether search engines may index the site (also controls the
    /// default pingback flag).
    pub is_public: bool,
    /// Chosen password; empty → a random 12-character password is generated (and the
    /// `default_password_nag` user meta is set).
    pub user_password: String,
    /// Language (`WPLANG`), e.g. `""`/`"en_US"`/`"de_DE"`; only stored when the language
    /// is installed (`get_available_languages()`).
    pub language: String,
    /// The site URL WordPress would compute with `wp_guess_url()`, e.g.
    /// `http://example.com` (trailing slash is removed). `WP_SITEURL` wins when defined.
    pub site_url: String,
    /// `wp_hash_password()` — rf-schema may not depend on rf-auth, so the caller passes
    /// the hasher. It is called once with the password exactly as WordPress' web installer
    /// hashes it: `wp_slash()`ed (install.php passes `wp_slash( $admin_password )` to
    /// `wp_install()`); for generated passwords slashing is a no-op.
    pub hash_password: &'a dyn Fn(&str) -> String,
    /// `wp_mail()` used for the "New WordPress Site" notification; `None` = don't send.
    pub mail: Option<MailFn<'a>>,
    /// HTTP probe for pretty-permalink detection; `None` behaves like a failed loopback
    /// request (WordPress then falls back to plain permalinks — what happened for the
    /// `wp_ref` reference install).
    pub pingback_probe: Option<PingbackProbeFn<'a>>,
}

/// Result of [`install`] (the array `wp_install()` returns).
#[derive(Debug, Clone, PartialEq)]
pub struct InstallResult {
    /// The site URL.
    pub url: String,
    /// The administrator's user ID.
    pub user_id: u64,
    /// The password (generated or chosen; empty if the user already existed and none given).
    pub password: String,
    /// `password_message` shown by install.php.
    pub password_message: String,
}

/// The email `wp_new_blog_notification()` sends (after the `wp_installed_email` filter).
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledEmail {
    pub to: String,
    pub subject: String,
    pub message: String,
    pub headers: String,
}

/// `wp_guess_url()` given the request-derived URL: `WP_SITEURL` when defined and
/// non-empty, else `url`; trailing slashes removed.
pub fn wp_guess_url(ctx: &Ctx, url: &str) -> String {
    let u = match ctx.cfg().constant("WP_SITEURL") {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => url.to_string(),
    };
    u.trim_end_matches('/').to_string()
}

/// `wp_install()` — creates the tables, default options, roles, the administrator, the
/// default content, schedules the update checks and sends the notification email.
pub fn install(ctx: &Ctx, args: InstallArgs<'_>) -> RfResult<InstallResult> {
    wp_install(ctx, args)
}

/// `wp_install()`; see [`install`].
pub fn wp_install(ctx: &Ctx, args: InstallArgs<'_>) -> RfResult<InstallResult> {
    // install.php / upgrade.php run with WP_INSTALLING, and FORCE_SSL_ADMIN was fixed at
    // bootstrap (before any siteurl written here).
    rf_core::links::force_ssl_admin(ctx);
    ctx.env_mut().installing = true;
    wp_check_mysql_version(ctx)?;
    wp_cache_flush(ctx);
    make_db_current_silent(ctx, "all");

    // Ensure update checks are delayed after installation.
    wp_unschedule_hook(ctx, "wp_version_check")?;
    wp_unschedule_hook(ctx, "wp_update_plugins")?;
    wp_unschedule_hook(ctx, "wp_update_themes")?;
    let now = ctx.time();
    wp_schedule_event(
        ctx,
        now + HOUR_IN_SECONDS,
        "twicedaily",
        "wp_version_check",
        json!([]),
    )?;
    wp_schedule_event(
        ctx,
        now + (HOUR_IN_SECONDS * 3) / 2,
        "twicedaily",
        "wp_update_plugins",
        json!([]),
    )?;
    wp_schedule_event(
        ctx,
        now + 2 * HOUR_IN_SECONDS,
        "twicedaily",
        "wp_update_themes",
        json!([]),
    )?;

    let guessurl = wp_guess_url(ctx, &args.site_url);
    populate_options(
        ctx,
        &PopulateOptions {
            guess_url: guessurl.clone(),
            ..Default::default()
        },
    )?;
    populate_roles(ctx)?;

    update_option_wp(ctx, "blogname", json!(args.blog_title), None)?;
    update_option_wp(ctx, "admin_email", json!(args.user_email), None)?;
    update_option_wp(
        ctx,
        "blog_public",
        json!(if args.is_public { 1 } else { 0 }),
        None,
    )?;

    // Freshness of site.
    update_option_wp(ctx, "fresh_site", json!(1), Some(false))?;

    if !args.language.is_empty() {
        update_option_wp(ctx, "WPLANG", json!(args.language), None)?;
    }

    update_option_wp(ctx, "siteurl", json!(guessurl), None)?;

    if !args.is_public {
        update_option_wp(ctx, "default_pingback_flag", json!(0), None)?;
    }

    // Create default user. If the user already exists, just set the role.
    let existing = username_exists(ctx, &args.user_name)?;
    let mut user_password = args.user_password.trim().to_string();
    let mut email_password = false;
    let mut user_created = false;
    let message;
    let user_id = match existing {
        None if user_password.is_empty() => {
            let generated = rf_core::util::wp_generate_password(12, false, false);
            let generated = rf_core::hooks::apply_filters_str(
                ctx,
                "random_password",
                generated,
                &[json!(12), json!(false), json!(false)],
            );
            user_password = generated;
            message = __(
                ctx,
                "<strong><em>Note that password</em></strong> carefully! It is a <em>random</em> password that was generated just for you.",
            );
            let id = wp_create_user(
                ctx,
                &args.user_name,
                &user_password,
                &args.user_email,
                args.hash_password,
            )?;
            update_user_meta(ctx, id, "default_password_nag", &json!(true))?;
            email_password = true;
            user_created = true;
            id
        }
        None => {
            message = format!("<em>{}</em>", __(ctx, "Your chosen password."));
            let id = wp_create_user(
                ctx,
                &args.user_name,
                &wp_slash(&user_password),
                &args.user_email,
                args.hash_password,
            )?;
            user_created = true;
            id
        }
        Some(id) => {
            message = __(ctx, "User already exists. Password inherited.");
            id
        }
    };

    set_role(ctx, user_id, "administrator")?;
    if user_created {
        wp_update_user_url(ctx, user_id, &guessurl)?;
    }

    wp_install_defaults(ctx, user_id)?;
    wp_install_maybe_enable_pretty_permalinks(ctx, args.pingback_probe)?;
    flush_rewrite_rules(ctx)?;

    let notify_password = if email_password {
        user_password.clone()
    } else {
        __(ctx, "The password you chose during installation.")
    };
    wp_new_blog_notification(
        ctx,
        &args.blog_title,
        &guessurl,
        user_id,
        &notify_password,
        args.mail,
    )?;

    wp_cache_flush(ctx);
    do_action(
        ctx,
        "wp_install",
        &[crate::users::wp_user_value(ctx, user_id)?],
    );

    Ok(InstallResult {
        url: guessurl,
        user_id,
        password: user_password,
        password_message: message,
    })
}

/// The block markup of the default "Hello world!" post (single site).
pub fn first_post_content(ctx: &Ctx) -> String {
    format!(
        "<!-- wp:paragraph -->\n<p>{}</p>\n<!-- /wp:paragraph -->",
        __(
            ctx,
            "Welcome to WordPress. This is your first post. Edit or delete it, then start writing!"
        )
    )
}

/// The default comment text: `sprintf( __( 'Hi, this is a comment. …%s…' ), esc_url( __( 'https://gravatar.com/' ) ) )`.
pub fn first_comment_content(ctx: &Ctx) -> String {
    let gravatar = crate::sanitize::esc_url(ctx, &__(ctx, "https://gravatar.com/"));
    sprintf(
        &__(
            ctx,
            "Hi, this is a comment.\nTo get started with moderating, editing, and deleting comments, please visit the Comments screen in the dashboard.\nCommenter avatars come from <a href=\"%s\">Gravatar</a>.",
        ),
        &[&gravatar],
    )
}

/// The block markup of the default "Sample Page"; `admin_url` is `admin_url()`.
pub fn first_page_content(ctx: &Ctx, admin_url: &str) -> String {
    let mut p = String::from("<!-- wp:paragraph -->\n<p>");
    p.push_str(&__(ctx, "This is an example page. It's different from a blog post because it will stay in one place and will show up in your site navigation (in most themes). Most people start with an About page that introduces them to potential site visitors. It might say something like this:"));
    p.push_str("</p>\n<!-- /wp:paragraph -->\n\n");
    p.push_str(
        "<!-- wp:quote -->\n<blockquote class=\"wp-block-quote\">\n<!-- wp:paragraph -->\n<p>",
    );
    p.push_str(&__(ctx, "Hi there! I'm a bike messenger by day, aspiring actor by night, and this is my website. I live in Los Angeles, have a great dog named Jack, and I like pi&#241;a coladas. (And gettin' caught in the rain.)"));
    p.push_str("</p>\n<!-- /wp:paragraph -->\n</blockquote>\n<!-- /wp:quote -->\n\n");
    p.push_str("<!-- wp:paragraph -->\n<p>");
    p.push_str(&__(ctx, "...or something like this:"));
    p.push_str("</p>\n<!-- /wp:paragraph -->\n\n");
    p.push_str(
        "<!-- wp:quote -->\n<blockquote class=\"wp-block-quote\">\n<!-- wp:paragraph -->\n<p>",
    );
    p.push_str(&__(ctx, "The XYZ Doohickey Company was founded in 1971, and has been providing quality doohickeys to the public ever since. Located in Gotham City, XYZ employs over 2,000 people and does all kinds of awesome things for the Gotham community."));
    p.push_str("</p>\n<!-- /wp:paragraph -->\n</blockquote>\n<!-- /wp:quote -->\n\n");
    p.push_str("<!-- wp:paragraph -->\n<p>");
    p.push_str(&sprintf(
        &__(ctx, "As a new WordPress user, you should go to <a href=\"%s\">your dashboard</a> to delete this page and create new pages for your content. Have fun!"),
        &[admin_url],
    ));
    p.push_str("</p>\n<!-- /wp:paragraph -->");
    p
}

/// The default `widget_block` option value.
pub fn default_widget_block(ctx: &Ctx) -> Value {
    let group = |title: String, block: &str| {
        format!(
            "<!-- wp:group --><div class=\"wp-block-group\"><!-- wp:heading --><h2>{title}</h2><!-- /wp:heading -->{block}</div><!-- /wp:group -->"
        )
    };
    json!({
        "2": {"content": "<!-- wp:search /-->"},
        "3": {"content": group(__(ctx, "Recent Posts"), "<!-- wp:latest-posts /-->")},
        "4": {"content": group(__(ctx, "Recent Comments"), "<!-- wp:latest-comments {\"displayAvatar\":false,\"displayDate\":false,\"displayExcerpt\":false} /-->")},
        "5": {"content": group(__(ctx, "Archives"), "<!-- wp:archives /-->")},
        "6": {"content": group(__(ctx, "Categories"), "<!-- wp:categories /-->")},
        "_multiwidget": 1,
    })
}

/// The default `sidebars_widgets` option value.
pub fn default_sidebars_widgets() -> Value {
    json!({
        "wp_inactive_widgets": [],
        "sidebar-1": ["block-2", "block-3", "block-4"],
        "sidebar-2": ["block-5", "block-6"],
        "array_version": 3,
    })
}

fn insert(ctx: &Ctx, table: &str, data: &[(&str, DbValue)]) -> RfResult<u64> {
    ctx.db().insert(table, data)
}

/// `wp_install_defaults( $user_id )` — the Uncategorized category, the "Hello world!" post
/// with its comment, the "Sample Page", the draft "Privacy Policy" page, the default block
/// widgets and the admin's `show_welcome_panel` meta.
pub fn wp_install_defaults(ctx: &Ctx, user_id: u64) -> RfResult<()> {
    let db = ctx.db();
    let cat_name = __(ctx, "Uncategorized");
    let cat_slug = sanitize_title(ctx, &_x(ctx, "Uncategorized", "Default category slug"));
    let cat_id: u64 = 1;
    insert(
        ctx,
        &db.terms(),
        &[
            ("term_id", cat_id.into()),
            ("name", cat_name.into()),
            ("slug", cat_slug.into()),
            ("term_group", 0u64.into()),
        ],
    )?;
    let cat_tt_id = insert(
        ctx,
        &db.term_taxonomy(),
        &[
            ("term_id", cat_id.into()),
            ("taxonomy", "category".into()),
            ("description", "".into()),
            ("parent", 0u64.into()),
            ("count", 1u64.into()),
        ],
    )?;

    // First post.
    let now = current_time_mysql(ctx, false);
    let now_gmt = current_time_mysql(ctx, true);
    let home = get_option_str(ctx, "home");
    let first_post_guid = format!("{home}/?p=1");
    insert(
        ctx,
        &db.posts(),
        &[
            ("post_author", user_id.into()),
            ("post_date", now.clone().into()),
            ("post_date_gmt", now_gmt.clone().into()),
            ("post_content", first_post_content(ctx).into()),
            ("post_excerpt", "".into()),
            ("post_title", __(ctx, "Hello world!").into()),
            (
                "post_name",
                sanitize_title(ctx, &_x(ctx, "hello-world", "Default post slug")).into(),
            ),
            ("post_modified", now.clone().into()),
            ("post_modified_gmt", now_gmt.clone().into()),
            ("guid", first_post_guid.into()),
            ("comment_count", 1u64.into()),
            ("to_ping", "".into()),
            ("pinged", "".into()),
            ("post_content_filtered", "".into()),
        ],
    )?;
    insert(
        ctx,
        &db.term_relationships(),
        &[
            ("term_taxonomy_id", cat_tt_id.into()),
            ("object_id", 1u64.into()),
        ],
    )?;

    // Default comment.
    let first_comment_author = __(ctx, "A WordPress Commenter");
    let first_comment_url = crate::sanitize::esc_url(ctx, &__(ctx, "https://wordpress.org/"));
    let first_comment = first_comment_content(ctx);
    insert(
        ctx,
        &db.comments(),
        &[
            ("comment_post_ID", 1u64.into()),
            ("comment_author", first_comment_author.into()),
            ("comment_author_email", "wapuu@wordpress.example".into()),
            ("comment_author_url", first_comment_url.into()),
            ("comment_date", now.clone().into()),
            ("comment_date_gmt", now_gmt.clone().into()),
            ("comment_content", first_comment.into()),
            ("comment_type", "comment".into()),
        ],
    )?;

    // First page.
    let first_page = first_page_content(ctx, &rf_core::links::admin_url(ctx, ""));
    let first_page_guid = format!("{home}/?page_id=2");
    insert(
        ctx,
        &db.posts(),
        &[
            ("post_author", user_id.into()),
            ("post_date", now.clone().into()),
            ("post_date_gmt", now_gmt.clone().into()),
            ("post_content", first_page.into()),
            ("post_excerpt", "".into()),
            ("comment_status", "closed".into()),
            ("post_title", __(ctx, "Sample Page").into()),
            ("post_name", __(ctx, "sample-page").into()),
            ("post_modified", now.clone().into()),
            ("post_modified_gmt", now_gmt.clone().into()),
            ("guid", first_page_guid.into()),
            ("post_type", "page".into()),
            ("to_ping", "".into()),
            ("pinged", "".into()),
            ("post_content_filtered", "".into()),
        ],
    )?;
    insert(
        ctx,
        &db.postmeta(),
        &[
            ("post_id", 2u64.into()),
            ("meta_key", "_wp_page_template".into()),
            ("meta_value", "default".into()),
        ],
    )?;

    // Privacy Policy page.
    let privacy_policy_content = crate::privacy::get_default_content(ctx, false, true);
    if !privacy_policy_content.is_empty() && privacy_policy_content != "0" {
        let privacy_policy_guid = format!("{home}/?page_id=3");
        insert(
            ctx,
            &db.posts(),
            &[
                ("post_author", user_id.into()),
                ("post_date", now.clone().into()),
                ("post_date_gmt", now_gmt.clone().into()),
                ("post_content", privacy_policy_content.into()),
                ("post_excerpt", "".into()),
                ("comment_status", "closed".into()),
                ("post_title", __(ctx, "Privacy Policy").into()),
                ("post_name", __(ctx, "privacy-policy").into()),
                ("post_modified", now.clone().into()),
                ("post_modified_gmt", now_gmt.clone().into()),
                ("guid", privacy_policy_guid.into()),
                ("post_type", "page".into()),
                ("post_status", "draft".into()),
                ("to_ping", "".into()),
                ("pinged", "".into()),
                ("post_content_filtered", "".into()),
            ],
        )?;
        insert(
            ctx,
            &db.postmeta(),
            &[
                ("post_id", 3u64.into()),
                ("meta_key", "_wp_page_template".into()),
                ("meta_value", "default".into()),
            ],
        )?;
        update_option_wp(ctx, "wp_page_for_privacy_policy", json!(3), None)?;
    }

    // Set up default widgets for default theme.
    update_option_wp(ctx, "widget_block", default_widget_block(ctx), None)?;
    update_option_wp(ctx, "sidebars_widgets", default_sidebars_widgets(), None)?;

    update_user_meta(ctx, user_id, "show_welcome_panel", &json!(1))?;
    Ok(())
}

/// `$wp_rewrite->set_permalink_structure( $structure )` — updates the option and fires
/// `permalink_structure_changed` when it changes.
pub fn set_permalink_structure(ctx: &Ctx, structure: &str) -> RfResult<()> {
    let old = get_option_str(ctx, "permalink_structure");
    if old != structure {
        update_option_wp(ctx, "permalink_structure", json!(structure), None)?;
        do_action(
            ctx,
            "permalink_structure_changed",
            &[json!(old), json!(structure)],
        );
    }
    Ok(())
}

/// `flush_rewrite_rules()` as far as the database is concerned: empties `rewrite_rules`.
///
/// WordPress regenerates the rules right away (`WP_Rewrite::wp_rewrite_rules()`) and
/// rewrites `.htaccess`; RustFolio's rewrite layer regenerates the rules lazily when the
/// option is empty (the same code path WordPress takes when the option is missing), and no
/// web-server config file is written. With plain permalinks (the default) the stored
/// value is `''` in both implementations.
pub fn flush_rewrite_rules(ctx: &Ctx) -> RfResult<()> {
    update_option_wp(ctx, "rewrite_rules", json!(""), None)?;
    Ok(())
}

/// Permalink of the default post for a permalink structure (`get_permalink()` restricted
/// to the tags used by the install-time structures).
fn first_post_permalink(ctx: &Ctx, structure: &str) -> Option<String> {
    let row = ctx
        .db()
        .get_row(
            &format!(
                "SELECT ID, post_date, post_name FROM {} WHERE post_name = ? AND post_type = 'post' LIMIT 1",
                ctx.db().posts()
            ),
            (sanitize_title(ctx, &_x(ctx, "hello-world", "Default post slug")),),
        )
        .ok()
        .flatten()?;
    let date = row.s("post_date");
    let (y, m, d) = (date.get(0..4)?, date.get(5..7)?, date.get(8..10)?);
    let path = structure
        .replace("%year%", y)
        .replace("%monthnum%", m)
        .replace("%day%", d)
        .replace("%postname%", row.s("post_name"))
        .replace("%post_id%", row.s("ID"));
    Some(rf_core::links::home_url(ctx, &path))
}

/// `wp_install_maybe_enable_pretty_permalinks()` — tries `/%year%/%monthnum%/%day%/%postname%/`
/// and `/index.php/%year%/%monthnum%/%day%/%postname%/`, keeping the first one for which
/// a request to the "Hello world!" permalink answers with the expected `X-Pingback`
/// header; otherwise falls back to plain permalinks. Returns whether pretty permalinks
/// are enabled.
pub fn wp_install_maybe_enable_pretty_permalinks(
    ctx: &Ctx,
    probe: Option<PingbackProbeFn<'_>>,
) -> RfResult<bool> {
    if rf_core::options::get_option_bool(ctx, "permalink_structure") {
        return Ok(true);
    }
    for structure in [
        "/%year%/%monthnum%/%day%/%postname%/",
        "/index.php/%year%/%monthnum%/%day%/%postname%/",
    ] {
        set_permalink_structure(ctx, structure)?;
        flush_rewrite_rules(ctx)?;
        let test_url = first_post_permalink(ctx, structure).unwrap_or_default();
        let header = probe.and_then(|p| p(ctx, &test_url));
        let pingback_url = rf_core::links::site_url(ctx, "xmlrpc.php");
        if header.is_some_and(|h| !h.is_empty() && h == pingback_url) {
            return Ok(true);
        }
    }
    set_permalink_structure(ctx, "")?;
    flush_rewrite_rules(ctx)?;
    Ok(false)
}

/// The "New WordPress Site" email text (`wp_new_blog_notification()` message).
pub fn new_blog_notification_message(
    ctx: &Ctx,
    blog_url: &str,
    user_login: &str,
    password: &str,
    login_url: &str,
) -> String {
    sprintf(
        &__(
            ctx,
            "Your new WordPress site has been successfully set up at:\n\n%1$s\n\nYou can log in to the administrator account with the following information:\n\nUsername: %2$s\nPassword: %3$s\nLog in here: %4$s\n\nWe hope you enjoy your new site. Thanks!\n\n--The WordPress Team\nhttps://wordpress.org/\n",
        ),
        &[blog_url, user_login, password, login_url],
    )
}

/// `wp_new_blog_notification( $blog_title, $blog_url, $user_id, $password )` — builds the
/// email, applies `wp_installed_email` (args: email array, the `WP_User` value of
/// [`crate::users::wp_user_value`], blog title, blog URL, password) and hands it to `mail` (`wp_mail()`). Returns the final email.
pub fn wp_new_blog_notification(
    ctx: &Ctx,
    blog_title: &str,
    blog_url: &str,
    user_id: u64,
    password: &str,
    mail: Option<MailFn<'_>>,
) -> RfResult<InstalledEmail> {
    let user = ctx.db().get_row(
        &format!(
            "SELECT user_login, user_email FROM {} WHERE ID = ?",
            ctx.db().users()
        ),
        (user_id,),
    )?;
    let (login, email) = user
        .map(|r| (r.s("user_login").to_string(), r.s("user_email").to_string()))
        .unwrap_or_default();
    let login_url = rf_core::links::wp_login_url(ctx, "", false);
    let message = new_blog_notification_message(ctx, blog_url, &login, password, &login_url);
    let mut m = Map::new();
    m.insert("to".into(), json!(email));
    m.insert("subject".into(), json!(__(ctx, "New WordPress Site")));
    m.insert("message".into(), json!(message));
    m.insert("headers".into(), json!(""));
    let v = apply_filters(
        ctx,
        "wp_installed_email",
        Value::Object(m),
        &[
            crate::users::wp_user_value(ctx, user_id)?,
            json!(blog_title),
            json!(blog_url),
            json!(password),
        ],
    );
    let s = |k: &str| {
        v.get(k)
            .map(rf_core::php::to_php_string)
            .unwrap_or_default()
    };
    let email = InstalledEmail {
        to: s("to"),
        subject: s("subject"),
        message: s("message"),
        headers: s("headers"),
    };
    if let Some(send) = mail {
        send(ctx, &email);
    }
    Ok(email)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_block_serializes_like_php() {
        let php = r#"a:6:{i:2;a:1:{s:7:"content";s:19:"<!-- wp:search /-->";}i:3;a:1:{s:7:"content";s:154:"<!-- wp:group --><div class="wp-block-group"><!-- wp:heading --><h2>Recent Posts</h2><!-- /wp:heading --><!-- wp:latest-posts /--></div><!-- /wp:group -->";}i:4;a:1:{s:7:"content";s:227:"<!-- wp:group --><div class="wp-block-group"><!-- wp:heading --><h2>Recent Comments</h2><!-- /wp:heading --><!-- wp:latest-comments {"displayAvatar":false,"displayDate":false,"displayExcerpt":false} /--></div><!-- /wp:group -->";}i:5;a:1:{s:7:"content";s:146:"<!-- wp:group --><div class="wp-block-group"><!-- wp:heading --><h2>Archives</h2><!-- /wp:heading --><!-- wp:archives /--></div><!-- /wp:group -->";}i:6;a:1:{s:7:"content";s:150:"<!-- wp:group --><div class="wp-block-group"><!-- wp:heading --><h2>Categories</h2><!-- /wp:heading --><!-- wp:categories /--></div><!-- /wp:group -->";}s:12:"_multiwidget";i:1;}"#;
        let ctx = Ctx::cli(rf_core::testing::offline_app());
        assert_eq!(rf_core::php::serialize(&default_widget_block(&ctx)), php);
        let sw = r#"a:4:{s:19:"wp_inactive_widgets";a:0:{}s:9:"sidebar-1";a:3:{i:0;s:7:"block-2";i:1;s:7:"block-3";i:2;s:7:"block-4";}s:9:"sidebar-2";a:2:{i:0;s:7:"block-5";i:1;s:7:"block-6";}s:13:"array_version";i:3;}"#;
        assert_eq!(rf_core::php::serialize(&default_sidebars_widgets()), sw);
    }
}
