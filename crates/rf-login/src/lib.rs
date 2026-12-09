//! # rf-login
//!
//! The non-admin PHP entry scripts of WordPress 7.1.5 and the e-mail / cron machinery they
//! need, ported 1:1 (same database, URLs, markup and headers):
//!
//! | entry script | handler |
//! |---|---|
//! | `wp-login.php` (every action) | [`login::wp_login_php`] |
//! | `wp-comments-post.php` | [`comments_post::wp_comments_post_php`] |
//! | `wp-trackback.php` | [`trackback::wp_trackback_php`] |
//! | `wp-links-opml.php` | [`opml::wp_links_opml_php`] |
//! | `wp-signup.php` / `wp-activate.php` (single site) | [`signup::wp_signup_php`] / [`signup::wp_activate_php`] |
//! | `wp-mail.php` (post by e-mail, POP3) | [`postbyemail::wp_mail_php`] |
//! | `wp-cron.php` | [`cron::wp_cron_php`] |
//! | `robots.txt` / `favicon.ico` (virtual, front controller) | [`robots::robots_response`] / [`robots::favicon_response`] |
//!
//! ## Public API (modules)
//! * [`login`] — `login_header()`, `login_footer()`, `wp_shake_js()`,
//!   `wp_login_viewport_meta()`, [`login::set_pagenow`], [`login::LoginGlobals`].
//! * [`mail`] — `wp_mail()` ([`mail::wp_mail`], [`mail::wp_mail_embeds`],
//!   [`mail::wp_mail_simple`]) with the filters/actions of pluggable.php, PHPMailer-compatible
//!   message building, SMTP (`RUSTFOLIO_SMTP_*` constants) / sendmail / log-file transports,
//!   the [`mail::MailTransport`] registry slot and [`mail::install_mailer`] (rf-auth `Mailer`).
//! * [`user`] — `register_new_user()`, `retrieve_password()` (translated; used by
//!   wp-login.php instead of rf-auth's English version), `wp_send_new_user_notifications()`,
//!   `wp_new_user_notification()`, `wp_password_change_notification()`,
//!   `wp_site_admin_email_change_notification()`, the `wp_update_user()` password / e-mail
//!   change notices ([`user::register_user_update_emails`]), `send_confirmation_on_profile_email()`
//!   (results in [`user::ProfileEmailState`]), `update_option_new_admin_email()`,
//!   `self_admin_url()`.
//! * [`user_request`] — personal data requests (`WP_User_Request`, `wp_create_user_request()`,
//!   `wp_send_user_request()`, `wp_validate_user_request_key()`, confirmation handlers,
//!   `_wp_privacy_send_erasure_fulfillment_notification()`).
//! * [`notify`] — `wp_notify_postauthor()`, `wp_notify_moderator()`,
//!   `wp_new_comment_notify_moderator()`, `wp_new_comment_notify_postauthor()`,
//!   `wp_new_comment_via_rest_notify_postauthor()`.
//! * [`comments_post`] — `get_comment_link()` and the comment submission script.
//! * [`cron`] — all of `cron.php` (`wp_schedule_single_event()`, `wp_schedule_event()`,
//!   `wp_reschedule_event()`, `wp_unschedule_event()`, `wp_clear_scheduled_hook()`,
//!   `wp_unschedule_hook()`, `wp_get_scheduled_event()`, `wp_next_scheduled()`,
//!   `spawn_cron()`, `wp_cron()`, `_wp_cron()`, `wp_get_schedules()`, `wp_get_schedule()`,
//!   `wp_get_ready_cron_jobs()`, `_get_cron_array()`, `_set_cron_array()`,
//!   `_upgrade_cron_array()`) and the `wp-cron.php` runner [`cron::run_cron_jobs`].
//! * [`robots`] — `wp_robots()` and its filters, `do_robots()`, `do_favicon()`, sitemap line.
//! * [`site_icon`] — `get_site_icon_url()`, `has_site_icon()`, `wp_site_icon()`.
//! * [`template`] — `wp_get_admin_notice()`, `wp_admin_notice()`, toggletips,
//!   privacy-policy link, `send_frame_options_header()`, `wp_admin_headers()`,
//!   `wp_resource_hints()`.
//! * [`opml`] — `get_bookmarks()` and the OPML export.
//! * [`postbyemail`] — the bundled `POP3` client (plain TCP, or implicit TLS for `ssl://` /
//!   `tls://` server names like `fsockopen()`) and `wp-mail.php` (byte-exact body handling,
//!   `iconv()` / `iconv_mime_decode()` equivalents: [`postbyemail::iconv_to_utf8`],
//!   [`postbyemail::iconv_mime_decode`]).
//! * [`bridges`] — [`bridges::LoginBridges`]: optional providers from sibling crates
//!   (`is_embed`, `is_search`, permalinks, `get_the_title`, sitemaps, main-query post,
//!   non-blocking HTTP POST for `spawn_cron()`, `get_comment_link()` override).
//! * [`util::respond`] — turns a handler result (including `exit` / `wp_die()` halts) into
//!   the final response exactly like the server dispatcher.
//!
//! ## Wiring ([`register`])
//! * Routes (`rf_core::routes::Routes`): `wp-login.php`, `wp-comments-post.php`, `wp-trackback.php`,
//!   `wp-links-opml.php`, `wp-signup.php`, `wp-activate.php`, `wp-mail.php`, `wp-cron.php`.
//! * Registries: [`bridges::LoginBridges`], [`mail::MailTransport`], rf-auth's `Mailer`
//!   (set to [`mail::wp_mail`]).
//! * Default hooks (default-filters.php): `wp_robots` filters, `do_robots`, `do_favicon`,
//!   `robots_txt` sitemap line; `login_head`: `wp_robots`@1, `wp_resource_hints`@8,
//!   `wp_site_icon`@99 (rf-assets adds the print-scripts/styles callbacks);
//!   `login_init`: `send_frame_options_header`, `wp_admin_headers`; `init`: `wp_cron`
//!   (unless `DOING_CRON`); `set_comment_cookies`: `wp_set_comment_cookies`;
//!   `user_request_action_confirmed`: `_wp_privacy_account_request_confirmed`,
//!   `_wp_privacy_send_request_confirmation_notification`@12; `comment_post`:
//!   `wp_new_comment_notify_moderator`, `wp_new_comment_notify_postauthor`;
//!   `after_password_reset`: `wp_password_change_notification`; `register_new_user` /
//!   `edit_user_created_user`: `wp_send_new_user_notifications`; `opml_head`: `the_generator`;
//!   `rest_insert_comment`: `wp_new_comment_via_rest_notify_postauthor`;
//!   `muplugins_loaded` (first): `wp_robots_no_robots` for `replytocom` /
//!   `unapproved`+`moderation-hash` requests; `send_password_change_email` /
//!   `send_email_change_email` (last priority) + `wp_update_user` (first priority): the
//!   `wp_update_user()` notices.
//! * admin-filters.php hooks, active only when `ctx.is_admin()`: `update_option_admin_email`
//!   → `wp_site_admin_email_change_notification`; `add_option_new_admin_email` /
//!   `update_option_new_admin_email` → `update_option_new_admin_email`;
//!   `personal_options_update` → `send_confirmation_on_profile_email`;
//!   `wp_privacy_personal_data_erased` → `_wp_privacy_send_erasure_fulfillment_notification`.
//!
//! ## Integrator notes
//! * `wp_cron()` defers `_wp_cron()` to the `shutdown` action like PHP: the server must fire
//!   `do_action( 'shutdown' )` after each request for WP-Cron to be spawned.
//! * The front controller should answer `is_robots()` / `is_favicon()` requests with
//!   [`robots::robots_response`] / [`robots::favicon_response`].
//! * The admin-filters.php notification hooks are installed by [`register`] (guarded by
//!   `is_admin()`); rf-admin must not add them again. After firing `personal_options_update`
//!   the profile screen reads [`user::ProfileEmailState`] (PHP's global `$errors` and the
//!   rewritten `$_POST['email']`).
//! * Undeliverable mail goes to `rustfolio-mail.log` in the directory above the web root
//!   (mode 0600) unless the `RUSTFOLIO_MAIL_LOG` constant points elsewhere
//!   ([`mail::mail_log_path`]); it holds password-reset links and must never be served.
//! * `wp-trackback.php/<id>` (PATH_INFO) must be routed to the `wp-trackback.php` handler:
//!   the dispatcher has to match the script name before any `/...` suffix.
//! * [`util::respond`] converts rf-models' `RfError::Wp` (its `wp_die( $message, $status )`
//!   paths: duplicate comment, comment flood) into the matching `wp_die()` handler output;
//!   every handler of this crate already goes through it.
//! * Output printed by rf-assets into its own buffer is moved into the request output by
//!   this crate ([`util::flush_assets`]) before every echo, so the integrator glue that
//!   wraps the `login_*` print hooks keeps working too.
#![allow(clippy::if_same_then_else)]

pub mod bridges;
pub mod comments_post;
pub mod cron;
pub mod login;
pub mod mail;
pub mod notify;
pub mod opml;
pub mod postbyemail;
pub mod robots;
pub mod signup;
pub mod site_icon;
pub mod template;
pub mod trackback;
pub mod user;
pub mod user_request;
pub mod util;

use rf_core::php::{to_php_string, value_intval};
use rf_core::{AppBuilder, Value};
use std::sync::Arc;

fn arg_u64(args: &[Value], i: usize) -> u64 {
    args.get(i).map(value_intval).unwrap_or(0).max(0) as u64
}

fn log_err<T>(what: &str, r: rf_core::RfResult<T>) {
    if let Err(e) = r {
        tracing::warn!("{what}: {e}");
    }
}

/// Install routes, registries and the default hooks of this crate (see the module docs).
pub fn register(b: &mut AppBuilder) {
    b.registry::<bridges::LoginBridges>();
    cron::install_cron_bridges(b);
    // rf-core's own strings (cron schedule labels, HTTP API errors) are translated by
    // rf-l10n unless the integrator installed a translator.
    if !b.ext.contains::<rf_core::l10n::Translator>() {
        b.ext.insert(rf_core::l10n::Translator(Arc::new(|ctx: &rf_core::Ctx, text: &str, context: &str, domain: &str| {
            if context.is_empty() { rf_l10n::__(ctx, text, domain) } else { rf_l10n::_x(ctx, text, context, domain) }
        })));
    }
    b.registry::<mail::MailTransport>();
    mail::install_mailer(b);

    {
        let routes = b.registry::<rf_core::routes::Routes>();
        routes.script("wp-login.php", Arc::new(login::wp_login_php));
        routes.script("wp-comments-post.php", Arc::new(comments_post::wp_comments_post_php));
        routes.script("wp-trackback.php", Arc::new(trackback::wp_trackback_php));
        routes.script("wp-links-opml.php", Arc::new(opml::wp_links_opml_php));
        routes.script("wp-signup.php", Arc::new(signup::wp_signup_php));
        routes.script("wp-activate.php", Arc::new(signup::wp_activate_php));
        routes.script("wp-mail.php", Arc::new(postbyemail::wp_mail_php));
        routes.script("wp-cron.php", Arc::new(cron::wp_cron_php));
    }

    let h = &mut b.hooks;
    robots::register_hooks(h);

    // Login screen.
    h.add_action("login_head", "wp_robots", 1, |ctx, _| robots::wp_robots(ctx));
    // `login_head` `wp_resource_hints`@8 is registered by rf-assets.
    h.add_action("login_head", "wp_site_icon", 99, |ctx, _| site_icon::wp_site_icon(ctx));
    h.add_action("login_init", "send_frame_options_header", 10, |ctx, _| template::send_frame_options_header(ctx));
    h.add_action("login_init", "wp_admin_headers", 10, |ctx, _| template::wp_admin_headers(ctx));

    // WP-Cron.
    h.add_action("init", "wp_cron", 10, |ctx, _| {
        if !cron::wp_doing_cron_constant(ctx) {
            cron::wp_cron(ctx);
        }
    });

    // Comments.
    h.add_action("set_comment_cookies", "wp_set_comment_cookies", 10, comments_post::set_comment_cookies_action);
    h.add_action("comment_post", "wp_new_comment_notify_moderator", 10, |ctx, args| {
        log_err("wp_new_comment_notify_moderator", notify::wp_new_comment_notify_moderator(ctx, arg_u64(args, 0)));
    });
    h.add_action("comment_post", "wp_new_comment_notify_postauthor", 10, |ctx, args| {
        log_err("wp_new_comment_notify_postauthor", notify::wp_new_comment_notify_postauthor(ctx, arg_u64(args, 0)));
    });

    // Privacy requests.
    h.add_action("user_request_action_confirmed", "_wp_privacy_account_request_confirmed", 10, |ctx, args| {
        log_err(
            "_wp_privacy_account_request_confirmed",
            user_request::_wp_privacy_account_request_confirmed(ctx, arg_u64(args, 0)),
        );
    });
    h.add_action("user_request_action_confirmed", "_wp_privacy_send_request_confirmation_notification", 12, |ctx, args| {
        log_err(
            "_wp_privacy_send_request_confirmation_notification",
            user_request::_wp_privacy_send_request_confirmation_notification(ctx, arg_u64(args, 0)),
        );
    });

    // Account notifications.
    h.add_action("after_password_reset", "wp_password_change_notification", 10, |ctx, args| {
        let id = args.first().and_then(|u| u.get("ID")).map(value_intval).unwrap_or(0).max(0) as u64;
        if let Ok(Some(user)) = user::auth_user(ctx, id) {
            log_err("wp_password_change_notification", user::wp_password_change_notification(ctx, &user));
        }
    });
    h.add_action("register_new_user", "wp_send_new_user_notifications", 10, |ctx, args| {
        log_err("wp_send_new_user_notifications", user::wp_send_new_user_notifications(ctx, arg_u64(args, 0), "both"));
    });
    h.add_action("edit_user_created_user", "wp_send_new_user_notifications", 10, |ctx, args| {
        let notify = args.get(1).map(to_php_string).unwrap_or_else(|| "both".into());
        log_err("wp_send_new_user_notifications", user::wp_send_new_user_notifications(ctx, arg_u64(args, 0), &notify));
    });

    // `wp_update_user()` password / e-mail change notices (rf-models runs the filters only).
    user::register_user_update_emails(h);

    // REST: notes notify the post author.
    h.add_action("rest_insert_comment", "wp_new_comment_via_rest_notify_postauthor", 10, |ctx, args| {
        let comment = args.first().cloned().unwrap_or(Value::Null);
        log_err("wp_new_comment_via_rest_notify_postauthor", notify::wp_new_comment_via_rest_notify_postauthor(ctx, &comment));
    });

    // admin-filters.php (only loaded in wp-admin: the callbacks check `is_admin()`).
    h.add_action("update_option_admin_email", "wp_site_admin_email_change_notification", 10, |ctx, args| {
        if ctx.is_admin() {
            let s = |i: usize| args.get(i).map(to_php_string).unwrap_or_default();
            user::wp_site_admin_email_change_notification(ctx, &s(0), &s(1), &s(2));
        }
    });
    for tag in ["add_option_new_admin_email", "update_option_new_admin_email"] {
        h.add_action(tag, "update_option_new_admin_email", 10, |ctx, args| {
            if ctx.is_admin() {
                let old = args.first().cloned().unwrap_or(Value::Null);
                let value = args.get(1).map(to_php_string).unwrap_or_default();
                log_err("update_option_new_admin_email", user::update_option_new_admin_email(ctx, &old, &value));
            }
        });
    }
    h.add_action("wp_privacy_personal_data_erased", "_wp_privacy_send_erasure_fulfillment_notification", 10, |ctx, args| {
        if ctx.is_admin() {
            log_err(
                "_wp_privacy_send_erasure_fulfillment_notification",
                user_request::_wp_privacy_send_erasure_fulfillment_notification(ctx, arg_u64(args, 0)),
            );
        }
    });
    h.add_action("personal_options_update", "send_confirmation_on_profile_email", 10, |ctx, args| {
        if ctx.is_admin() {
            log_err("send_confirmation_on_profile_email", user::send_confirmation_on_profile_email(ctx, arg_u64(args, 0)));
        }
    });

    // Feeds.
    h.add_action("opml_head", "the_generator", 10, |ctx, _| opml::opml_the_generator(ctx));
}
