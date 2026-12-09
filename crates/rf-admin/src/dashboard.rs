//! The Dashboard: `wp-admin/index.php` and wp-admin/includes/dashboard.php (widgets
//! registration, At a Glance, Activity, Quick Draft, Site Health status, Events and News,
//! the welcome panel and the community-events templates).

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::screen::{HelpTab, get_current_screen};
use crate::template::{MetaBox, MetaBoxCallback, NoticeArgs, add_meta_box, do_meta_boxes, get_submit_button_attrs, wp_admin_notice, wp_get_admin_notice};
use crate::util::*;
use rf_core::hooks::{add_action, apply_filters, apply_filters_str, do_action, has_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Response, RfResult, Value, json};
use rf_l10n::{DateTime, TimeZone};
use rf_models::comments::comment_to_value;
use rf_models::types::{Comment, Post};
use std::sync::Arc;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

fn cb(f: fn(&Ctx)) -> MetaBoxCallback {
    Arc::new(move |ctx: &Ctx, _: &Value, _: &MetaBox| f(ctx))
}

/// `wp_add_dashboard_widget( $widget_id, $widget_name, $callback, null, $callback_args,
/// $context, $priority )` (control callbacks are not supported).
pub fn wp_add_dashboard_widget(ctx: &Ctx, widget_id: &str, widget_name: &str, callback: MetaBoxCallback, callback_args: Option<Value>, context: &str, priority: &str) {
    let private = json!({"__widget_basename": widget_name});
    let args = match callback_args {
        None | Some(Value::Null) => private,
        Some(Value::Object(mut m)) => {
            m.insert("__widget_basename".into(), json!(widget_name));
            Value::Object(m)
        }
        Some(other) => other,
    };
    let mut context = if ["dashboard_quick_press", "dashboard_primary"].contains(&widget_id) { "side" } else { context };
    let mut priority = if ["dashboard_browser_nag", "dashboard_php_nag"].contains(&widget_id) { "high" } else { priority };
    if context.is_empty() {
        context = "normal";
    }
    if priority.is_empty() {
        priority = "core";
    }
    add_meta_box(ctx, widget_id, Some(widget_name), Some(callback), None, context, priority, args);
}

/// `wp_dashboard_setup()`. The browser and PHP version nags need api.wordpress.org (no
/// outgoing HTTP), which PHP also skips when the request fails.
pub fn wp_dashboard_setup(ctx: &Ctx) {
    if can(ctx, "view_site_health_checks") {
        site_health_get_instance(ctx);
        rf_assets::styles::wp_enqueue_style_handle(ctx, "site-health");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "site-health");
        wp_add_dashboard_widget(ctx, "dashboard_site_health", &__(ctx, "Site Health Status"), cb(wp_dashboard_site_health), None, "normal", "core");
    }
    if can(ctx, "edit_posts") {
        wp_add_dashboard_widget(ctx, "dashboard_right_now", &__(ctx, "At a Glance"), cb(wp_dashboard_right_now), None, "normal", "core");
    }
    wp_add_dashboard_widget(ctx, "dashboard_activity", &__(ctx, "Activity"), cb(wp_dashboard_site_activity), None, "normal", "core");
    let create_posts = rf_models::post_types::get_post_type_object(ctx, "post").and_then(|p| p.cap.get("create_posts").cloned()).unwrap_or_else(|| "edit_posts".into());
    if can(ctx, &create_posts) {
        let title = format!("<span class=\"hide-if-no-js\">{}</span> <span class=\"hide-if-js\">{}</span>", __(ctx, "Quick Draft"), __(ctx, "Your Recent Drafts"));
        wp_add_dashboard_widget(ctx, "dashboard_quick_press", &title, cb(|ctx| wp_dashboard_quick_press(ctx, None, "error")), None, "normal", "core");
    }
    if rf_auth::branding::enabled(ctx) {
        // RustFolio branding: a local RustFolio widget replaces "WordPress Events and News"
        // (which loads events and news from api.wordpress.org).
        wp_add_dashboard_widget(ctx, "rustfolio_dashboard", rf_auth::branding::PRODUCT, cb(rustfolio_dashboard_widget), None, "side", "core");
    } else {
        wp_add_dashboard_widget(ctx, "dashboard_primary", &__(ctx, "WordPress Events and News"), cb(wp_dashboard_events_news), None, "normal", "core");
    }
    do_action(ctx, "wp_dashboard_setup", &[]);
    // `wp_dashboard_widgets` lists sidebar widgets ($wp_registered_widgets); RustFolio has no
    // legacy widget registry, so the filtered list is only applied for its side effects.
    let _ = apply_filters(ctx, "wp_dashboard_widgets", json!([]), &[]);
    let id = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
    do_action(ctx, "do_meta_boxes", &[json!(id), json!("normal"), json!("")]);
    do_action(ctx, "do_meta_boxes", &[json!(id), json!("side"), json!("")]);
}

/// `WP_Site_Health::get_instance()` on the dashboard: hooks `enqueue_scripts` (the
/// `SiteHealth` script data). The scheduled check (`wp_schedule_event`) is not created.
pub fn site_health_get_instance(ctx: &Ctx) {
    add_action(ctx, "admin_enqueue_scripts", "WP_Site_Health::enqueue_scripts", 10, |ctx: &Ctx, _: &[Value]| {
        let Some(screen) = get_current_screen(ctx) else { return };
        let id = screen.borrow().id.clone();
        if id != "site-health" && id != "dashboard" {
            return;
        }
        let mut issues = json!({"good": 0, "recommended": 0, "critical": 0});
        let t = rf_core::options::get_transient(ctx, "health-check-site-status-result");
        if !(t == Value::Bool(false) || t.is_null()) {
            issues = serde_json::from_str(&to_php_string(&t)).unwrap_or(Value::Null);
        }
        let vars = json!({
            "screen": id,
            "nonce": {
                "site_status": rf_auth::nonces::wp_create_nonce(ctx, "health-check-site-status"),
                "site_status_result": rf_auth::nonces::wp_create_nonce(ctx, "health-check-site-status-result"),
            },
            "site_status": {"direct": [], "async": [], "issues": issues},
        });
        rf_assets::scripts::wp_localize_script(ctx, "site-health", "SiteHealth", vars);
    });
}

/// `wp_dashboard()`.
pub fn wp_dashboard(ctx: &Ctx) {
    let Some(screen) = get_current_screen(ctx) else { return };
    let columns = screen.borrow().get_columns().max(0);
    let columns_css = if columns > 0 { format!(" columns-{columns}") } else { String::new() };
    e(ctx, &format!("<div id=\"dashboard-widgets\" class=\"metabox-holder{columns_css}\">\n"));
    for (i, context) in ["normal", "side", "column3", "column4"].iter().enumerate() {
        e(ctx, &format!("\t<div id=\"postbox-container-{}\" class=\"postbox-container\">\n\t", i + 1));
        do_meta_boxes(ctx, Some(&screen), context, &json!(""));
        e(ctx, "\t</div>\n");
    }
    e(ctx, "</div>\n\n\t");
    e(ctx, &wp_nonce_field(ctx, "closedpostboxes", "closedpostboxesnonce", false));
    e(ctx, &wp_nonce_field(ctx, "meta-box-order", "meta-box-order-nonce", false));
}

/// `wp_get_theme()` display name: [`crate::slots::AdminSlots::theme_name`] or the active
/// theme's `style.css` `Theme Name` header (falling back to the directory name).
pub fn current_theme_name(ctx: &Ctx) -> String {
    if let Some(f) = crate::slots::slots(ctx).theme_name.clone() {
        return f(ctx);
    }
    let dir = rf_themejson::theme_env::get_stylesheet_directory(ctx);
    let file = dir.join("style.css");
    let data = rf_l10n::l10n::get_file_data(ctx, &file.to_string_lossy(), &[("Name", "Theme Name")], "theme");
    data.get("Name").cloned().filter(|n| !n.is_empty()).unwrap_or_else(|| rf_themejson::theme_env::get_stylesheet(ctx))
}

/// `get_preferred_from_update_core()` → `(response, current)` from the `update_core` site
/// transient (the first non-dismissed offer).
fn preferred_core_update(ctx: &Ctx) -> Option<(String, String)> {
    let t = rf_core::options::get_site_transient(ctx, "update_core");
    let updates = t.get("updates").and_then(Value::as_array)?;
    let dismissed = rf_core::options::get_site_option(ctx, "dismissed_update_core", json!([]));
    for u in updates {
        let key = format!("{}|{}", u.get("current").map(to_php_string).unwrap_or_default(), u.get("locale").map(to_php_string).unwrap_or_default());
        if dismissed.get(&key).is_some_and(truthy) {
            continue;
        }
        return Some((u.get("response").map(to_php_string).unwrap_or_default(), u.get("current").map(to_php_string).unwrap_or_default()));
    }
    Some(("latest".into(), String::new()))
}

/// `update_right_now_message()`.
pub fn update_right_now_message(ctx: &Ctx) {
    let mut theme_name = current_theme_name(ctx);
    if can(ctx, "switch_themes") {
        theme_name = format!("<a href=\"themes.php\">{theme_name}</a>");
    }
    let content = apply_filters_str(ctx, "update_right_now_text", __(ctx, "WordPress %1$s running %2$s theme."), &[]);
    let mut msg = sprintf(&format!("<span id=\"wp-version\">{content}</span>"), &[&get_bloginfo_filter(ctx, "version", "display"), &theme_name]);
    if can(ctx, "update_core")
        && let Some((response, current)) = preferred_core_update(ctx)
        && response == "upgrade"
    {
        let label = if current.is_empty() { __(ctx, "Latest") } else { current };
        msg.push_str(&format!(
            "<a href=\"{}\" class=\"button\" aria-describedby=\"wp-version\">{}</a>",
            admin_url(ctx, "update-core.php"),
            sprintf(&__(ctx, "Update to %s"), &[&label])
        ));
    }
    e(ctx, &format!("<p id='wp-version-message'>{msg}</p>"));
}

/// `wp_dashboard_right_now()` (At a Glance).
pub fn wp_dashboard_right_now(ctx: &Ctx) {
    e(ctx, "\t<div class=\"main\">\n\t<ul>\n\t");
    for post_type in ["post", "page"] {
        let counts = rf_models::posts::counts::wp_count_posts(ctx, post_type, "").unwrap_or(Value::Null);
        let publish = counts.get("publish").map(value_intval).unwrap_or(0);
        if publish == 0 {
            continue;
        }
        let text = if post_type == "post" {
            _n(ctx, "%s Published post", "%s Published posts", publish)
        } else {
            _n(ctx, "%s Published page", "%s Published pages", publish)
        };
        let text = sprintf(&text, &[&number_format_i18n(ctx, publish)]);
        let edit_cap = rf_models::post_types::get_post_type_object(ctx, post_type).and_then(|p| p.cap.get("edit_posts").cloned());
        if let Some(cap) = edit_cap.filter(|c| can(ctx, c)) {
            let _ = cap;
            let url = rf_core::util::add_query_arg(&[("post_status", Some("publish")), ("post_type", Some(post_type))], &admin_url(ctx, "edit.php"));
            e(ctx, &format!("<li class=\"{post_type}-count\"><a href=\"{}\">{}</a></li>", esc_url(ctx, &url), esc_html(ctx, &text)));
        } else {
            e(ctx, &format!("<li class=\"{post_type}-count\"><span>{text}</span></li>"));
        }
    }
    let num = rf_models::comments::wp_count_comments(ctx, 0).unwrap_or(Value::Null);
    let approved = num.get("approved").map(value_intval).unwrap_or(0);
    let moderated = num.get("moderated").map(value_intval).unwrap_or(0);
    if approved > 0 || moderated > 0 {
        let text = sprintf(&_n(ctx, "%s Comment", "%s Comments", approved), &[&number_format_i18n(ctx, approved)]);
        e(ctx, &format!("\t\t<li class=\"comment-count\">\n\t\t\t<a href=\"edit-comments.php\">{text}</a>\n\t\t</li>\n\t\t"));
        let text = sprintf(&_n(ctx, "%s Comment in moderation", "%s Comments in moderation", moderated), &[&number_format_i18n(ctx, moderated)]);
        e(ctx, &format!(
            "\t\t<li class=\"comment-mod-count{}\">\n\t\t\t<a href=\"edit-comments.php?comment_status=moderated\" class=\"comments-in-moderation-text\">{text}</a>\n\t\t</li>\n\t\t",
            if moderated == 0 { " hidden" } else { "" }
        ));
    }
    let elements = crate::screen::value_to_str_list(&apply_filters(ctx, "dashboard_glance_items", json!([]), &[]));
    if !elements.is_empty() {
        e(ctx, &format!("<li>{}</li>\n", elements.join("</li>\n<li>")));
    }
    e(ctx, "\t</ul>\n\t");
    update_right_now_message(ctx);
    if can(ctx, "manage_options") && !truthy(&opt_value(ctx, "blog_public")) {
        let title = apply_filters_str(ctx, "privacy_on_link_title", String::new(), &[]);
        let content = apply_filters_str(ctx, "privacy_on_link_text", __(ctx, "Search engines discouraged"), &[]);
        let title_attr = if title.is_empty() { String::new() } else { format!(" title='{title}'") };
        e(ctx, &format!("<p class='search-engines-info'><a href='options-reading.php'{title_attr}>{content}</a></p>"));
    }
    e(ctx, "\t</div>\n\t");
    let actions = ctx.capture(|| {
        do_action(ctx, "rightnow_end", &[]);
        do_action(ctx, "activity_box_end", &[]);
    });
    if !actions.is_empty() {
        e(ctx, &format!("\t<div class=\"sub\">\n\t\t{actions}\t</div>\n\t\t"));
    }
}

/// `get_default_post_to_edit( 'post', true )`: a new `auto-draft` (the
/// `wp_scheduled_auto_draft_delete` cron event and default post format are not set).
fn create_auto_draft(ctx: &Ctx) -> RfResult<Option<Post>> {
    let id = match rf_models::posts::insert::wp_insert_post(ctx, &json!({"post_title": __(ctx, "Auto Draft"), "post_type": "post", "post_status": "auto-draft"}), false)? {
        Ok(id) => id,
        Err(_) => return Ok(None),
    };
    let post = rf_models::posts::get_post(ctx, id)?;
    if post.is_some() {
        rf_models::posts::insert::wp_after_insert_post(ctx, id, false, None)?;
    }
    Ok(post)
}

/// `wp_dashboard_quick_press( $message, $notice_type )`.
pub fn wp_dashboard_quick_press(ctx: &Ctx, message: Option<&str>, notice_type: &str) {
    if !can(ctx, "edit_posts") {
        return;
    }
    let uid = ctx.current_user_id();
    let last = value_intval(&rf_models::users::get_user_option(ctx, "dashboard_quick_press_last_post_id", uid)).max(0) as u64;
    let mut post_id = 0u64;
    let reuse = last > 0 && rf_models::posts::get_post(ctx, last).ok().flatten().is_some_and(|p| p.post_status == "auto-draft");
    if reuse {
        post_id = last;
    } else if let Ok(Some(p)) = create_auto_draft(ctx) {
        post_id = p.id;
        let _ = rf_models::users::update_user_option(ctx, uid, "dashboard_quick_press_last_post_id", json!(post_id), false);
    }
    e(ctx, &format!("\n\t<form name=\"post\" action=\"{}\" method=\"post\" id=\"quick-press\" class=\"hide-if-no-js\">\n\n\t\t", esc_url(ctx, &admin_url(ctx, "post.php"))));
    if let Some(m) = message {
        wp_admin_notice(ctx, m, &NoticeArgs { kind: notice_type.into(), attributes: vec![("role".into(), Some("alert".into()))], ..Default::default() });
    }
    let title = apply_filters_str(ctx, "enter_title_here", __(ctx, "Title"), &[json!(post_id)]);
    e(ctx, &format!(
        "\n\t\t<div class=\"input-text-wrap\" id=\"title-wrap\">\n\t\t\t<label for=\"title\">\n\t\t\t\t{title}\t\t\t</label>\n\t\t\t<input type=\"text\" name=\"post_title\" id=\"title\" autocomplete=\"off\" />\n\t\t</div>\n\n\t\t<div class=\"textarea-wrap\" id=\"description-wrap\">\n\t\t\t<label for=\"content\">{}</label>\n\t\t\t<textarea name=\"content\" id=\"content\" placeholder=\"{}\" class=\"mceEditor\" rows=\"3\" cols=\"15\" autocomplete=\"off\"></textarea>\n\t\t</div>\n\n\t\t<p class=\"submit\">\n\t\t\t<input type=\"hidden\" name=\"action\" id=\"quickpost-action\" value=\"post-quickdraft-save\" />\n\t\t\t<input type=\"hidden\" name=\"post_ID\" value=\"{post_id}\" />\n\t\t\t<input type=\"hidden\" name=\"post_type\" value=\"post\" />\n\t\t\t{}\t\t\t{}\t\t\t<br class=\"clear\" />\n\t\t</p>\n\n\t</form>\n\t",
        __(ctx, "Content"),
        esc_attr__(ctx, "What&#8217;s on your mind?"),
        wp_nonce_field(ctx, "add-post", "_wpnonce", true),
        get_submit_button_attrs(ctx, &__(ctx, "Save Draft"), "primary", "save", false, &[("id", "save-post")]),
    ));
    wp_dashboard_recent_drafts(ctx);
}

/// `get_post_time( $format, $gmt, $post, $translate )` (`None` = PHP `false`).
fn post_time(ctx: &Ctx, post: &Post, format: &str, translate: bool) -> Option<String> {
    if post.post_date.is_empty() || post.post_date == "0000-00-00 00:00:00" {
        return None;
    }
    let tz = rf_l10n::wp_timezone(ctx);
    let dt = DateTime::create(&post.post_date, &tz, rf_l10n::now(ctx))?;
    let v = if format == "U" || format == "G" {
        (dt.get_timestamp() + dt.get_offset() as i64).to_string()
    } else if translate {
        rf_l10n::wp_date(ctx, format, Some(dt.get_timestamp()), None)
    } else {
        dt.format(format)
    };
    Some(apply_filters_str(ctx, "get_post_time", v, &[json!(format), json!(false), post.to_value()]))
}

/// `get_the_time( $format, $post )`.
fn get_the_time(ctx: &Ctx, format: &str, post: &Post) -> String {
    let f = if format.is_empty() { opt(ctx, "time_format") } else { format.to_string() };
    let t = post_time(ctx, post, &f, true).unwrap_or_default();
    apply_filters_str(ctx, "get_the_time", t, &[json!(format), post.to_value()])
}

/// `wp_dashboard_recent_drafts()`.
pub fn wp_dashboard_recent_drafts(ctx: &Ctx) {
    let args = apply_filters(
        ctx,
        "dashboard_recent_drafts_query_args",
        json!({"post_type": "post", "post_status": "draft", "author": ctx.current_user_id(), "posts_per_page": 4, "orderby": "modified", "order": "DESC"}),
        &[],
    );
    let db = ctx.db();
    let author = value_intval(&args["author"]).max(0) as u64;
    let limit = value_intval(&args["posts_per_page"]).max(1);
    let sql = format!(
        "SELECT * FROM {} WHERE post_author IN ({author}) AND post_type = 'post' AND post_status = 'draft' ORDER BY post_modified DESC LIMIT 0, {limit}",
        db.posts()
    );
    let drafts: Vec<Post> = db.get_results(&sql, ()).unwrap_or_default().iter().map(Post::from_row).collect();
    if drafts.is_empty() {
        return;
    }
    e(ctx, "<div class=\"drafts\">");
    if drafts.len() > 3 {
        e(ctx, &format!("<p class=\"view-all\"><a href=\"{}\">{}</a></p>\n", esc_url(ctx, &admin_url(ctx, "edit.php?post_status=draft")), __(ctx, "View all drafts")));
    }
    e(ctx, &format!("<h2 class=\"hide-if-no-js\">{}</h2>\n<ul>", __(ctx, "Your Recent Drafts")));
    let draft_length = value_intval(&json!(_x(ctx, "10", "draft_length")));
    for d in drafts.iter().take(3) {
        let url = crate::links::get_edit_post_link(ctx, d.id, "display").unwrap_or_default();
        let title = crate::comments_screen::draft_or_post_title(ctx, d.id);
        e(ctx, "<li>\n");
        e(ctx, &format!(
            "<div class=\"draft-title\"><a href=\"{}\" aria-label=\"{}\">{}</a><time datetime=\"{}\">{}</time></div>",
            esc_url(ctx, &url),
            esc_attr(ctx, &sprintf(&__(ctx, "Edit &#8220;%s&#8221;"), &[&title])),
            esc_html(ctx, &title),
            get_the_time(ctx, "c", d),
            get_the_time(ctx, &__(ctx, "F j, Y"), d)
        ));
        let content = rf_formatting::text::wp_trim_words(ctx, &d.post_content, draft_length, None);
        if !content.is_empty() {
            e(ctx, &format!("<p class=\"draft-content\">{content}</p>"));
        }
        e(ctx, "</li>\n");
    }
    e(ctx, "</ul>\n</div>");
}

/// `wp_dashboard_site_activity()`.
pub fn wp_dashboard_site_activity(ctx: &Ctx) {
    e(ctx, "<div id=\"activity-widget\">");
    let future = wp_dashboard_recent_posts(ctx, 5, "future", "ASC", &__(ctx, "Publishing Soon"), "future-posts");
    let recent = wp_dashboard_recent_posts(ctx, 5, "publish", "DESC", &__(ctx, "Recently Published"), "published-posts");
    let comments = wp_dashboard_recent_comments(ctx, 5);
    if !future && !recent && !comments {
        e(ctx, &format!("<div class=\"no-activity\"><p>{}</p></div>", __(ctx, "No activity yet!")));
    }
    e(ctx, "</div>");
}

/// `wp_dashboard_recent_posts( $args )` (the `WP_Query` is run as SQL: `post` type, the
/// given status, by `post_date`; `future` posts are limited to editable ones).
pub fn wp_dashboard_recent_posts(ctx: &Ctx, max: i64, status: &str, order: &str, title: &str, id: &str) -> bool {
    let args = apply_filters(
        ctx,
        "dashboard_recent_posts_query_args",
        json!({"post_type": "post", "post_status": status, "orderby": "date", "order": order, "posts_per_page": max, "no_found_rows": true, "cache_results": true, "perm": if status == "future" { "editable" } else { "readable" }}),
        &[],
    );
    let db = ctx.db();
    let status = to_php_string(&args["post_status"]);
    let order = if to_php_string(&args["order"]).eq_ignore_ascii_case("ASC") { "ASC" } else { "DESC" };
    let limit = value_intval(&args["posts_per_page"]);
    let mut perm = String::new();
    if status == "future" && !can(ctx, "edit_others_posts") {
        perm = format!(" AND post_author = {}", ctx.current_user_id());
    }
    let limit_sql = if limit > 0 { format!(" LIMIT 0, {limit}") } else { String::new() };
    let sql = format!(
        "SELECT * FROM {} WHERE post_type = 'post' AND post_status = '{}'{perm} ORDER BY post_date {order}{limit_sql}",
        db.posts(),
        status.replace('\'', "")
    );
    let posts: Vec<Post> = db.get_results(&sql, ()).unwrap_or_default().iter().map(Post::from_row).collect();
    if posts.is_empty() {
        return false;
    }
    e(ctx, &format!("<div id=\"{id}\" class=\"activity-block\"><h3>{title}</h3><ul>"));
    let today = rf_l10n::current_time(ctx, "Y-m-d", false);
    let tomorrow = DateTime::from_timestamp(rf_l10n::current_time_timestamp(ctx, false) + 86400, TimeZone::utc()).format("Y-m-d");
    let year = rf_l10n::current_time(ctx, "Y", false);
    for p in &posts {
        let time = post_time(ctx, p, "U", false).and_then(|t| t.parse::<i64>().ok());
        let date = match time {
            None => {
                let f = __(ctx, "M jS Y");
                let d = post_time(ctx, p, &f, true).unwrap_or_default();
                apply_filters_str(ctx, "get_the_date", d, &[json!(f), p.to_value()])
            }
            Some(t) => {
                let g = |f: &str| DateTime::from_timestamp(t, TimeZone::utc()).format(f);
                if g("Y-m-d") == today {
                    __(ctx, "Today")
                } else if g("Y-m-d") == tomorrow {
                    __(ctx, "Tomorrow")
                } else if g("Y") != year {
                    rf_l10n::date_i18n(ctx, &__(ctx, "M jS Y"), Some(t), false)
                } else {
                    rf_l10n::date_i18n(ctx, &__(ctx, "M jS"), Some(t), false)
                }
            }
        };
        let link = if can_id(ctx, "edit_post", p.id) {
            crate::links::get_edit_post_link(ctx, p.id, "display").unwrap_or_default()
        } else {
            crate::links::get_permalink(ctx, p.id)
        };
        let t = crate::comments_screen::draft_or_post_title(ctx, p.id);
        e(ctx, &format!(
            "<li><span>{}</span> <a href=\"{link}\" aria-label=\"{}\">{t}</a></li>",
            sprintf(&_x(ctx, "%1$s, %2$s", "dashboard"), &[&date, &get_the_time(ctx, "", p)]),
            esc_attr(ctx, &sprintf(&__(ctx, "Edit &#8220;%s&#8221;"), &[&t]))
        ));
    }
    e(ctx, "</ul></div>");
    true
}

/// `get_comment_author_link( $comment )`.
pub fn get_comment_author_link(ctx: &Ctx, c: &Comment) -> String {
    let url = crate::comments_screen::get_comment_author_url(ctx, c);
    let author = crate::comments_screen::get_comment_author(ctx, c);
    let link = if url.is_empty() || url == "http://" {
        author.clone()
    } else {
        let mut rel = vec!["ugc".to_string()];
        if !rf_formatting::url::wp_is_internal_link(ctx, &url) {
            rel.push("external".into());
            rel.push("nofollow".into());
        }
        let rel = crate::screen::value_to_str_list(&apply_filters(ctx, "comment_author_link_rel", json!(rel), &[comment_to_value(c)])).join(" ");
        let rel = esc_attr(ctx, &rel);
        let rel = if rel.is_empty() { String::new() } else { format!(" rel=\"{rel}\"") };
        format!("<a href=\"{url}\" class=\"url\"{rel}>{author}</a>")
    };
    apply_filters_str(ctx, "get_comment_author_link", link, &[json!(author), json!(c.comment_id)])
}

/// `get_comment_excerpt( $comment )` + the `comment_excerpt` filter.
pub fn comment_excerpt(ctx: &Ctx, c: &Comment) -> String {
    let text = if rf_models::posts::password::post_password_required(ctx, c.comment_post_id).unwrap_or(false) {
        __(ctx, "Password protected")
    } else {
        rf_formatting::phpfn::strip_tags(&c.comment_content.replace(['\n', '\r'], " "))
    };
    let len = value_intval(&json!(_x(ctx, "20", "comment_excerpt_length")));
    let len = value_intval(&apply_filters(ctx, "comment_excerpt_length", json!(len), &[comment_to_value(c)]));
    let ex = rf_formatting::text::wp_trim_words(ctx, &text, len, Some("&hellip;"));
    let ex = apply_filters_str(ctx, "get_comment_excerpt", ex, &[json!(c.comment_id), comment_to_value(c)]);
    apply_filters_str(ctx, "comment_excerpt", ex, &[json!(c.comment_id)])
}

/// `_wp_dashboard_recent_comments_row( $comment )`.
pub fn wp_dashboard_recent_comments_row(ctx: &Ctx, c: &Comment) {
    let post_link = if c.comment_post_id > 0 {
        let title = crate::comments_screen::draft_or_post_title(ctx, c.comment_post_id);
        let url = apply_filters_str(ctx, "the_permalink", crate::links::get_permalink(ctx, c.comment_post_id), &[json!(c.comment_post_id)]);
        format!("<a href=\"{}\">{title}</a>", esc_url(ctx, &url))
    } else {
        String::new()
    };
    let mut actions_string = String::new();
    if can_id(ctx, "edit_comment", c.comment_id) {
        let id = c.comment_id;
        let approve_nonce = esc_html(ctx, &format!("_wpnonce={}", rf_auth::nonces::wp_create_nonce(ctx, &format!("approve-comment_{id}"))));
        let del_nonce = esc_html(ctx, &format!("_wpnonce={}", rf_auth::nonces::wp_create_nonce(ctx, &format!("delete-comment_{id}"))));
        let url = |action: &str, nonce: &str| format!("comment.php?action={action}&p={}&c={id}&{nonce}", c.comment_post_id);
        let mut actions: Vec<(String, String)> = vec![
            (
                "approve".into(),
                format!(
                    "<a href=\"{}\" data-wp-lists=\"dim:the-comment-list:comment-{id}:unapproved:e7e7d3:e7e7d3:new=approved\" class=\"vim-a aria-button-if-js\" aria-label=\"{}\">{}</a>",
                    esc_url(ctx, &url("approvecomment", &approve_nonce)),
                    esc_attr__(ctx, "Approve this comment"),
                    __(ctx, "Approve")
                ),
            ),
            (
                "unapprove".into(),
                format!(
                    "<a href=\"{}\" data-wp-lists=\"dim:the-comment-list:comment-{id}:unapproved:e7e7d3:e7e7d3:new=unapproved\" class=\"vim-u aria-button-if-js\" aria-label=\"{}\">{}</a>",
                    esc_url(ctx, &url("unapprovecomment", &approve_nonce)),
                    esc_attr__(ctx, "Unapprove this comment"),
                    __(ctx, "Unapprove")
                ),
            ),
            (
                "reply".into(),
                format!(
                    "<button type=\"button\" onclick=\"window.commentReply && commentReply.open('{id}','{}');\" class=\"vim-r button-link hide-if-no-js\" aria-label=\"{}\">{}</button>",
                    c.comment_post_id,
                    esc_attr__(ctx, "Reply to this comment"),
                    _x(ctx, "Reply", "verb")
                ),
            ),
            ("edit".into(), format!("<a href=\"comment.php?action=editcomment&amp;c={id}\" aria-label=\"{}\">{}</a>", esc_attr__(ctx, "Edit this comment"), __(ctx, "Edit"))),
            (
                "spam".into(),
                format!(
                    "<a href=\"{}\" data-wp-lists=\"delete:the-comment-list:comment-{id}::spam=1\" class=\"vim-s vim-destructive aria-button-if-js\" aria-label=\"{}\">{}</a>",
                    esc_url(ctx, &url("spamcomment", &del_nonce)),
                    esc_attr__(ctx, "Mark this comment as spam"),
                    _x(ctx, "Spam", "verb")
                ),
            ),
        ];
        if rf_models::comments::empty_trash_days(ctx) == 0 {
            actions.push((
                "delete".into(),
                format!(
                    "<a href=\"{}\" data-wp-lists=\"delete:the-comment-list:comment-{id}::trash=1\" class=\"delete vim-d vim-destructive aria-button-if-js\" aria-label=\"{}\">{}</a>",
                    esc_url(ctx, &url("deletecomment", &del_nonce)),
                    esc_attr__(ctx, "Delete this comment permanently"),
                    __(ctx, "Delete Permanently")
                ),
            ));
        } else {
            actions.push((
                "trash".into(),
                format!(
                    "<a href=\"{}\" data-wp-lists=\"delete:the-comment-list:comment-{id}::trash=1\" class=\"delete vim-d vim-destructive aria-button-if-js\" aria-label=\"{}\">{}</a>",
                    esc_url(ctx, &url("trashcomment", &del_nonce)),
                    esc_attr__(ctx, "Move this comment to the Trash"),
                    _x(ctx, "Trash", "verb")
                ),
            ));
        }
        actions.push((
            "view".into(),
            format!(
                "<a class=\"comment-link\" href=\"{}\" aria-label=\"{}\">{}</a>",
                esc_url(ctx, &crate::ajax::get_comment_link(ctx, id)),
                esc_attr__(ctx, "View this comment"),
                __(ctx, "View")
            ),
        ));
        let map: rf_core::Map<String, Value> = actions.into_iter().map(|(k, v)| (k, json!(v))).collect();
        let filtered = apply_filters(ctx, "comment_row_actions", Value::Object(map), &[comment_to_value(c)]);
        let actions = crate::screen::value_to_str_map(&filtered);
        for (i, (action, link)) in actions.iter().enumerate() {
            let i = i + 1;
            let sep = if ((action == "approve" || action == "unapprove") && i == 2) || i == 1 { "" } else { " | " };
            let mut a = action.clone();
            if a == "reply" || a == "quickedit" {
                a.push_str(" hide-if-no-js");
            }
            if a == "view" && c.comment_approved != "1" {
                a.push_str(" hidden");
            }
            actions_string.push_str(&format!("<span class='{a}'>{sep}{link}</span>"));
        }
    }
    let status = rf_models::comments::wp_get_comment_status(ctx, c.comment_id).ok().flatten().unwrap_or("");
    let classes = crate::comments_screen::get_comment_class(ctx, &format!("comment-item {status}"), c, c.comment_post_id);
    e(ctx, &format!("\n\t\t<li id=\"comment-{}\" class=\"{}\">\n\n\t\t\t", c.comment_id, esc_attr(ctx, &classes.join(" "))));
    let mut row_class = String::new();
    if truthy(&opt_value(ctx, "show_avatars")) {
        e(ctx, &crate::avatar::get_avatar(ctx, &crate::avatar::AvatarFor::Comment(Box::new(c.clone())), 50, "mystery", "", &json!({})).unwrap_or_default());
        row_class.push_str(" has-avatar");
    }
    e(ctx, "\n\t\t\t");
    let pending = format!("<span class=\"approve\">{}</span>", __(ctx, "[Pending]"));
    let author_link = get_comment_author_link(ctx, c);
    if c.comment_type.is_empty() || c.comment_type == "comment" {
        e(ctx, &format!("\n\t\t\t<div class=\"dashboard-comment-wrap has-row-actions {row_class}\">\n\t\t\t<p class=\"comment-meta\">\n\t\t\t\t"));
        let cite = format!("<cite class=\"comment-author\">{author_link}</cite>");
        if !post_link.is_empty() {
            e(ctx, &sprintf(&__(ctx, "From %1$s on %2$s %3$s"), &[&cite, &post_link, &pending]));
        } else {
            e(ctx, &sprintf(&__(ctx, "From %1$s %2$s"), &[&cite, &pending]));
        }
        e(ctx, "\t\t\t</p>\n\n\t\t\t\t");
    } else {
        let kind = match c.comment_type.as_str() {
            "pingback" => __(ctx, "Pingback"),
            "trackback" => __(ctx, "Trackback"),
            other => ucwords(other),
        };
        let kind = format!("<strong>{}</strong>", esc_html(ctx, &kind));
        e(ctx, "\t\t\t<div class=\"dashboard-comment-wrap has-row-actions\">\n\t\t\t<p class=\"comment-meta\">\n\t\t\t\t");
        if !post_link.is_empty() {
            e(ctx, &sprintf(&_x(ctx, "%1$s on %2$s %3$s", "dashboard"), &[&kind, &post_link, &pending]));
        } else {
            e(ctx, &sprintf(&_x(ctx, "%1$s %2$s", "dashboard"), &[&kind, &pending]));
        }
        let shown = apply_filters_str(ctx, "comment_author_link", author_link.clone(), &[]);
        e(ctx, &format!("\t\t\t</p>\n\t\t\t<p class=\"comment-author\">{shown}</p>\n\n\t\t\t"));
    }
    e(ctx, &format!("\t\t\t<blockquote><p>{}</p></blockquote>\n\t\t\t", comment_excerpt(ctx, c)));
    if !actions_string.is_empty() {
        e(ctx, &format!("\t\t\t<p class=\"row-actions\">{actions_string}</p>\n\t\t\t"));
    }
    e(ctx, "\t\t\t</div>\n\t\t</li>\n\t");
}

fn ucwords(s: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for ch in s.chars() {
        if up {
            out.extend(ch.to_uppercase());
        } else {
            out.push(ch);
        }
        up = matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{c}' | '\u{b}');
    }
    out
}

/// `wp_dashboard_recent_comments( $total_items )`.
pub fn wp_dashboard_recent_comments(ctx: &Ctx, total_items: usize) -> bool {
    let mut comments: Vec<Comment> = Vec::new();
    let mut number = total_items * 5;
    let mut offset = 0usize;
    let status = if can(ctx, "edit_posts") { None } else { Some("approve") };
    'outer: loop {
        let mut q = json!({"number": number, "offset": offset});
        if let Some(s) = status {
            q["status"] = json!(s);
        }
        let possible = rf_models::comments::query::get_comments(ctx, &q).map(|r| r.comments()).unwrap_or_default();
        if possible.is_empty() {
            break;
        }
        for c in possible {
            if !can_id(ctx, "edit_post", c.comment_post_id)
                && (rf_models::posts::password::post_password_required(ctx, c.comment_post_id).unwrap_or(false) || !can_id(ctx, "read_post", c.comment_post_id))
            {
                continue;
            }
            comments.push(c);
            if comments.len() == total_items {
                break 'outer;
            }
        }
        offset += number;
        number = total_items * 10;
        if comments.len() >= total_items {
            break;
        }
    }
    if comments.is_empty() {
        return false;
    }
    e(ctx, &format!("<div id=\"latest-comments\" class=\"activity-block table-view-list\"><h3>{}</h3><ul id=\"the-comment-list\" data-wp-lists=\"list:comment\">", __(ctx, "Recent Comments")));
    for c in &comments {
        wp_dashboard_recent_comments_row(ctx, c);
    }
    e(ctx, "</ul>");
    if can(ctx, "edit_posts") {
        e(ctx, &format!("<h3 class=\"screen-reader-text\">{}</h3>", __(ctx, "View more comments")));
        let table = crate::comments_screen::WpCommentsListTable::new(ctx, None);
        crate::list_table::ListTable::views(&table, ctx);
    }
    // `wp_comment_reply()` instantiates a second `WP_Comments_List_Table` (another
    // `_js_vars` footer callback in PHP).
    let id = get_current_screen(ctx).map(|s| (s.borrow().id.clone(), s.borrow().base.clone())).unwrap_or_default();
    add_action(ctx, "admin_footer", "WP_Comments_List_Table::_js_vars#2", 10, move |ctx: &Ctx, _: &[Value]| {
        let args = json!({"class": "WP_Comments_List_Table", "screen": {"id": id.0, "base": id.1}});
        ctx.echo(&format!("<script>list_args = {};</script>\n", crate::util::wp_json_encode(&args)));
    });
    crate::comments_screen::wp_comment_reply(ctx, "-1", false, "dashboard", false, 0);
    crate::comments_screen::wp_comment_trashnotice(ctx);
    e(ctx, "</div>");
    true
}

/// `wp_dashboard_site_health()`.
pub fn wp_dashboard_site_health(ctx: &Ctx) {
    let t = rf_core::options::get_transient(ctx, "health-check-site-status-result");
    let missing = t == Value::Bool(false) || t.is_null();
    let mut counts: Value = if missing { Value::Null } else { serde_json::from_str(&to_php_string(&t)).unwrap_or(Value::Null) };
    if !counts.as_object().is_some_and(|m| !m.is_empty()) {
        counts = json!({"good": 0, "recommended": 0, "critical": 0});
    }
    let n = |k: &str| counts.get(k).map(value_intval).unwrap_or(0);
    let total = n("recommended") + n("critical");
    e(ctx, "\t<div class=\"health-check-widget\">\n\t\t<div class=\"health-check-widget-title-section site-health-progress-wrapper loading hide-if-no-js\">\n\t\t\t<div class=\"site-health-progress\">\n\t\t\t\t<svg aria-hidden=\"true\" focusable=\"false\" width=\"100%\" height=\"100%\" viewBox=\"0 0 200 200\" version=\"1.1\" xmlns=\"http://www.w3.org/2000/svg\">\n\t\t\t\t\t<circle r=\"90\" cx=\"100\" cy=\"100\" fill=\"transparent\" stroke-dasharray=\"565.48\" stroke-dashoffset=\"0\"></circle>\n\t\t\t\t\t<circle id=\"bar\" r=\"90\" cx=\"100\" cy=\"100\" fill=\"transparent\" stroke-dasharray=\"565.48\" stroke-dashoffset=\"0\"></circle>\n\t\t\t\t</svg>\n\t\t\t</div>\n\t\t\t<div class=\"site-health-progress-label\">\n\t\t\t\t");
    if missing {
        e(ctx, &format!("\t\t\t\t\t{}\t\t\t\t\t\t\t</div>\n\t\t</div>\n\n\t\t<div class=\"site-health-details\">\n\t\t\t", __(ctx, "No information yet&hellip;")));
    } else {
        e(ctx, &format!("\t\t\t\t\t{}\t\t\t\t\t\t\t</div>\n\t\t</div>\n\n\t\t<div class=\"site-health-details\">\n\t\t\t", __(ctx, "Results are still loading&hellip;")));
    }
    if missing {
        e(ctx, "\t\t\t\t<p>\n\t\t\t\t\t");
        e(ctx, &sprintf(
            &__(ctx, "Site health checks will automatically run periodically to gather information about your site. You can also <a href=\"%s\">visit the Site Health screen</a> to gather information about your site now."),
            &[&esc_url(ctx, &admin_url(ctx, "site-health.php"))],
        ));
        e(ctx, "\t\t\t\t</p>\n\t\t\t");
    } else {
        e(ctx, "\t\t\t\t<p>\n\t\t\t\t\t");
        let text = if total <= 0 {
            __(ctx, "Great job! Your site currently passes all site health checks.")
        } else if n("critical") == 1 {
            __(ctx, "Your site has a critical issue that should be addressed as soon as possible to improve its performance and security.")
        } else if n("critical") > 1 {
            __(ctx, "Your site has critical issues that should be addressed as soon as possible to improve its performance and security.")
        } else if n("recommended") == 1 {
            __(ctx, "Your site&#8217;s health is looking good, but there is still one thing you can do to improve its performance and security.")
        } else {
            __(ctx, "Your site&#8217;s health is looking good, but there are still some things you can do to improve its performance and security.")
        };
        e(ctx, &format!("\t\t\t\t\t\t{text}\t\t\t\t\t\t\t\t\t</p>\n\t\t\t"));
    }
    e(ctx, "\n\t\t\t");
    if total > 0 && !missing {
        e(ctx, "\t\t\t\t<p>\n\t\t\t\t\t");
        e(ctx, &sprintf(
            &_n(
                ctx,
                "Take a look at the <strong>%1$d item</strong> on the <a href=\"%2$s\">Site Health screen</a>.",
                "Take a look at the <strong>%1$d items</strong> on the <a href=\"%2$s\">Site Health screen</a>.",
                total,
            ),
            &[&total.to_string(), &esc_url(ctx, &admin_url(ctx, "site-health.php"))],
        ));
        e(ctx, "\t\t\t\t</p>\n\t\t\t");
    }
    e(ctx, "\t\t</div>\n\t</div>\n\n\t");
}

/// `wp_print_community_events_markup()`.
pub fn wp_print_community_events_markup(ctx: &Ctx) {
    let notice = format!(
        "<p class=\"hide-if-js\">{}</p><p class=\"community-events-error-occurred\" aria-hidden=\"true\">{}</p><p class=\"community-events-could-not-locate\" aria-hidden=\"true\"></p>",
        __(ctx, "This widget requires JavaScript."),
        __(ctx, "An error occurred. Please try again.")
    );
    wp_admin_notice(
        ctx,
        &notice,
        &NoticeArgs {
            kind: "error".into(),
            additional_classes: vec!["community-events-errors".into(), "inline".into(), "hide-if-js".into()],
            paragraph_wrap: false,
            ..Default::default()
        },
    );
    e(ctx, &format!(
        "\t<div id=\"community-events\" class=\"community-events\" aria-hidden=\"true\">\n\t\t<div class=\"activity-block\">\n\t\t\t<p>\n\t\t\t\t<span id=\"community-events-location-message\"></span>\n\n\t\t\t\t<button class=\"button-link community-events-toggle-location\" aria-expanded=\"false\">\n\t\t\t\t\t<span class=\"dashicons dashicons-location\" aria-hidden=\"true\"></span>\n\t\t\t\t\t<span class=\"community-events-location-edit\">{}</span>\n\t\t\t\t</button>\n\t\t\t</p>\n\n\t\t\t<form class=\"community-events-form\" aria-hidden=\"true\" action=\"{}\" method=\"post\">\n\t\t\t\t<label for=\"community-events-location\">\n\t\t\t\t\t{}\t\t\t\t</label>\n\t\t\t\t\t\t\t\t<input id=\"community-events-location\" class=\"regular-text\" type=\"text\" name=\"community-events-location\" placeholder=\"{}\" />\n\n\t\t\t\t{}\n\t\t\t\t<button class=\"community-events-cancel button-link\" type=\"button\" aria-expanded=\"false\">\n\t\t\t\t\t{}\t\t\t\t</button>\n\n\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t</form>\n\t\t</div>\n\n\t\t<ul class=\"community-events-results activity-block last\"></ul>\n\t</div>\n\n\t",
        __(ctx, "Select location"),
        esc_url(ctx, &admin_url(ctx, "admin-ajax.php")),
        __(ctx, "City:"),
        esc_attr__(ctx, "Cincinnati"),
        crate::template::get_submit_button(ctx, &__(ctx, "Submit"), "secondary", "community-events-submit", false, None),
        __(ctx, "Cancel"),
    ));
}

/// `WP_Community_Events::get_unsafe_client_ip()` (the first address header, anonymized
/// with `wp_privacy_anonymize_ip( $ip, true )`; IPv6 addresses are not anonymized here
/// and yield `None`).
fn community_events_client_ip(ctx: &Ctx) -> Option<String> {
    let headers = ["client-ip", "x-forwarded-for", "x-forwarded", "x-cluster-client-ip", "forwarded-for", "forwarded"];
    let raw = headers.iter().find_map(|h| ctx.req.header(h).map(str::to_string)).unwrap_or_else(|| ctx.req.remote_addr.clone());
    let ip = raw.split(',').next().unwrap_or("").trim().to_string();
    let addr: std::net::Ipv4Addr = ip.parse().ok()?;
    let o = addr.octets();
    let anon = format!("{}.{}.{}.0", o[0], o[1], o[2]);
    (anon != "0.0.0.0").then_some(anon)
}

/// `WP_Community_Events::trim_events()`: future events (by `end_unix_timestamp`), titles
/// entity-decoded, the first three, with the soonest WordCamp pinned.
fn trim_events(ctx: &Ctx, events: &[Value]) -> Vec<Value> {
    let now = ctx.time();
    let future: Vec<Value> = events
        .iter()
        .filter(|e| value_intval(&e["end_unix_timestamp"]) > now)
        .map(|e| {
            let mut e = e.clone();
            let t = rf_formatting::entities::decode_text_node(&to_php_string(&e["title"]));
            e["title"] = json!(t);
            e
        })
        .collect();
    let wordcamp = future.iter().find(|e| to_php_string(&e["type"]) == "wordcamp").cloned();
    let mut trimmed: Vec<Value> = future.into_iter().take(3).collect();
    if let Some(w) = wordcamp
        && !trimmed.iter().any(|e| to_php_string(&e["type"]) == "wordcamp")
    {
        trimmed.pop();
        trimmed.push(w);
    }
    trimmed
}

/// `wp_localize_community_events()` (on `admin_print_scripts-index.php`): the
/// `communityEventsData` object for dashboard.js, with the cached events of
/// `WP_Community_Events::get_cached_events()` (no Events API request is made).
pub fn wp_localize_community_events(ctx: &Ctx) {
    if !rf_assets::scripts::wp_script_is(ctx, "dashboard", "enqueued") {
        return;
    }
    let uid = ctx.current_user_id();
    let mut saved = rf_models::users::get_user_option(ctx, "community-events-location", uid);
    let saved_ip = saved.get("ip").map(to_php_string).filter(|s| !s.is_empty() && s != "0");
    let current_ip = community_events_client_ip(ctx);
    if let (Some(old), Some(cur)) = (&saved_ip, &current_ip)
        && old != cur
    {
        saved["ip"] = json!(cur);
        let _ = rf_models::users::update_user_meta(ctx, uid, "community-events-location", saved.clone());
    }
    let key = if let Some(ip) = saved.get("ip").filter(|v| !v.is_null()) {
        Some(format!("community-events-{}", rf_core::util::md5_hex(to_php_string(ip).as_bytes())))
    } else if let (Some(lat), Some(lng)) = (saved.get("latitude").filter(|v| !v.is_null()), saved.get("longitude").filter(|v| !v.is_null())) {
        Some(format!("community-events-{}", rf_core::util::md5_hex(format!("{}{}", to_php_string(lat), to_php_string(lng)).as_bytes())))
    } else {
        None
    };
    let cache = match key {
        None => json!(""),
        Some(k) => {
            let mut c = rf_core::options::get_site_transient(ctx, &k);
            if let Some(ev) = c.get("events").and_then(Value::as_array).cloned() {
                c["events"] = Value::Array(trim_events(ctx, &ev));
            }
            if c == Value::Bool(false) || c.is_null() { json!("") } else { c }
        }
    };
    rf_assets::scripts::wp_localize_script(
        ctx,
        "dashboard",
        "communityEventsData",
        json!({"nonce": rf_auth::nonces::wp_create_nonce(ctx, "community_events"), "cache": cache, "time_format": opt(ctx, "time_format")}),
    );
}

/// `wp_dashboard_events_news()`. The news feeds come from the `dash_v2_*` transient that
/// the `dashboard-widgets` Ajax action fills; without it the loading placeholder is shown.
pub fn wp_dashboard_events_news(ctx: &Ctx) {
    wp_print_community_events_markup(ctx);
    e(ctx, "\n\t<div class=\"wordpress-news hide-if-no-js\">\n\t\t");
    let loading = format!(
        "<p class=\"widget-loading hide-if-no-js\">{}</p>{}",
        __(ctx, "Loading&hellip;"),
        wp_get_admin_notice(ctx, &__(ctx, "This widget requires JavaScript."), &NoticeArgs { kind: "error".into(), additional_classes: vec!["inline".into(), "hide-if-js".into()], ..Default::default() })
    );
    let locale = rf_l10n::get_user_locale(ctx, 0);
    let key = format!("dash_v2_{}", rf_core::util::md5_hex(format!("dashboard_primary_{locale}").as_bytes()));
    let cached = rf_core::options::get_transient(ctx, &key);
    if cached == Value::Bool(false) || cached.is_null() {
        e(ctx, &loading);
    } else {
        e(ctx, &to_php_string(&cached));
    }
    let link = |url: &str, text: &str| {
        format!(
            "<a href=\"{url}\" target=\"_blank\">{text} <span class=\"screen-reader-text\"> {}</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a>",
            __(ctx, "(opens in a new tab)")
        )
    };
    e(ctx, &format!(
        "\t</div>\n\n\t<p class=\"community-events-footer\">\n\t\t{}\n\t\t|\n\n\t\t{}\n\t\t|\n\n\t\t{}\t</p>\n\n\t",
        link("https://make.wordpress.org/community/meetups-landing-page", &__(ctx, "Meetups")),
        link("https://central.wordcamp.org/schedule/", &__(ctx, "WordCamps")),
        link(&esc_url(ctx, &_x(ctx, "https://wordpress.org/news/", "Events and News dashboard widget")), &__(ctx, "News")),
    ));
}

/// The RustFolio dashboard widget (branding on): version, compatibility and project links.
/// Local content only: no request leaves the server.
pub fn rustfolio_dashboard_widget(ctx: &Ctx) {
    use rf_auth::branding::{PROJECT_URL, compat_label, product_version};
    let logo = rf_core::links::includes_url(ctx, "images/rustfolio/rustfolio-logo.png");
    e(ctx, &format!(
        "\n\t<div class=\"rustfolio-dashboard\">\n\t\t<p><img src=\"{}\" alt=\"RustFolio\" width=\"160\" height=\"33\" style=\"height:auto;max-width:100%\" /></p>\n\t\t<p><strong>{}</strong> &middot; {}</p>\n\t\t<p>{}</p>\n\t\t<ul>\n\t\t\t<li><a href=\"{}\">{}</a></li>\n\t\t\t<li><a href=\"{PROJECT_URL}\">{}</a></li>\n\t\t\t<li><a href=\"{PROJECT_URL}/issues\">{}</a></li>\n\t\t</ul>\n\t</div>\n\t",
        esc_url(ctx, &logo),
        esc_html(ctx, &product_version()),
        esc_html(ctx, &compat_label()),
        "RustFolio runs your site without PHP: the same database, URLs, block themes and APIs, served by one Rust process.",
        esc_url(ctx, &admin_url(ctx, "about.php")),
        "What&#8217;s new in RustFolio",
        "Project home and release notes",
        "Report an issue",
    ));
}

/// `wp_print_community_events_templates()`.
pub fn wp_print_community_events_templates(ctx: &Ctx) {
    e(ctx, &format!(
        "\n\t<script id=\"tmpl-community-events-attend-event-near\" type=\"text/template\">\n\t\t{}\t</script>\n\n\t<script id=\"tmpl-community-events-could-not-locate\" type=\"text/template\">\n\t\t{}\t</script>\n\n\t<script id=\"tmpl-community-events-event-list\" type=\"text/template\">\n\t\t<# _.each( data.events, function( event ) {{ #>\n\t\t\t<li class=\"event event-{{{{ event.type }}}} wp-clearfix\">\n\t\t\t\t<div class=\"event-info\">\n\t\t\t\t\t<div class=\"dashicons event-icon\" aria-hidden=\"true\"></div>\n\t\t\t\t\t<div class=\"event-info-inner\">\n\t\t\t\t\t\t<a class=\"event-title\" href=\"{{{{ event.url }}}}\">{{{{ event.title }}}}</a>\n\t\t\t\t\t\t<# if ( event.type ) {{\n\t\t\t\t\t\t\tconst titleCaseEventType = event.type.replace(\n\t\t\t\t\t\t\t\t/\\w\\S*/g,\n\t\t\t\t\t\t\t\tfunction ( type ) {{ return type.charAt(0).toUpperCase() + type.substr(1).toLowerCase(); }}\n\t\t\t\t\t\t\t);\n\t\t\t\t\t\t#>\n\t\t\t\t\t\t\t{{{{ 'wordcamp' === event.type ? 'WordCamp' : titleCaseEventType }}}}\n\t\t\t\t\t\t\t<span class=\"ce-separator\" aria-hidden=\"true\"></span>\n\t\t\t\t\t\t<# }} #>\n\t\t\t\t\t\t<span class=\"event-city\">{{{{ event.location.location }}}}</span>\n\t\t\t\t\t</div>\n\t\t\t\t</div>\n\n\t\t\t\t<div class=\"event-date-time\">\n\t\t\t\t\t<span class=\"event-date\">{{{{ event.user_formatted_date }}}}</span>\n\t\t\t\t\t<# if ( 'meetup' === event.type ) {{ #>\n\t\t\t\t\t\t<span class=\"event-time\">\n\t\t\t\t\t\t\t{{{{ event.user_formatted_time }}}} {{{{ event.timeZoneAbbreviation }}}}\n\t\t\t\t\t\t</span>\n\t\t\t\t\t<# }} #>\n\t\t\t\t</div>\n\t\t\t</li>\n\t\t<# }} ) #>\n\n\t\t<# if ( data.events.length <= 2 ) {{ #>\n\t\t\t<li class=\"event-none\">\n\t\t\t\t{}\t\t\t</li>\n\t\t<# }} #>\n\n\t</script>\n\n\t<script id=\"tmpl-community-events-no-upcoming-events\" type=\"text/template\">\n\t\t<li class=\"event-none\">\n\t\t\t<# if ( data.location.description ) {{ #>\n\t\t\t\t{}\n\t\t\t<# }} else {{ #>\n\t\t\t\t{}\t\t\t<# }} #>\n\t\t</li>\n\t</script>\n\t",
        sprintf(&__(ctx, "Attend an upcoming event near %s."), &["<strong>{{ data.location.description }}</strong>"]),
        sprintf(&__(ctx, "%s could not be located. Please try another nearby city. For example: Kansas City; Springfield; Portland."), &["<em>{{data.unknownCity}}</em>"]),
        sprintf(&__(ctx, "Want more events? <a href=\"%s\">Help organize the next one</a>!"), &[&__(ctx, "https://make.wordpress.org/community/organize-event-landing-page/")]),
        sprintf(
            &__(ctx, "There are no events scheduled near %1$s at the moment. Would you like to <a href=\"%2$s\">organize a WordPress event</a>?"),
            &["{{ data.location.description }}", &__(ctx, "https://make.wordpress.org/community/handbook/meetup-organizer/welcome/")]
        ),
        sprintf(
            &__(ctx, "There are no events scheduled near you at the moment. Would you like to <a href=\"%s\">organize a WordPress event</a>?"),
            &[&__(ctx, "https://make.wordpress.org/community/handbook/meetup-organizer/welcome/")]
        ),
    ));
}

/// `wp_welcome_panel()` (the `welcome_panel` action). The header image is read from
/// `wp-admin/images/dashboard-background.svg` under the web root, as PHP does.
pub fn wp_welcome_panel(ctx: &Ctx) {
    // RustFolio branding: "Learn more about the 0.0.1 version." (the About screen is RustFolio's).
    let version = if rf_auth::branding::enabled(ctx) { rf_core::RUSTFOLIO_VERSION } else { rf_core::WP_VERSION };
    let display_version = version.split('-').next().unwrap_or("").to_string();
    let svg = std::fs::read_to_string(ctx.cfg().web_root.join("wp-admin/images/dashboard-background.svg")).unwrap_or_default();
    let is_block_theme = rf_themejson::theme_env::wp_is_block_theme(ctx);
    e(ctx, &format!(
        "\t<div class=\"welcome-panel-content\">\n\t<div class=\"welcome-panel-header-wrap\">\n\t\t<div class=\"welcome-panel-header\">\n\t\t\t<div class=\"welcome-panel-header-image\">\n\t\t\t\t{svg}\t\t\t</div>\n\t\t\t<h2>{}</h2>\n\t\t\t<p>\n\t\t\t\t<a href=\"{}\">\n\t\t\t\t{}\t\t\t\t</a>\n\t\t\t</p>\n\t\t</div>\n\t</div>\n\t<div class=\"welcome-panel-column-container\">\n\t\t<div class=\"welcome-panel-column\">\n\t\t\t<svg width=\"48\" height=\"48\" viewBox=\"0 0 48 48\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" focusable=\"false\">\n\t\t\t\t<rect width=\"48\" height=\"48\" rx=\"4\" fill=\"#1E1E1E\"/>\n\t\t\t\t<path fill-rule=\"evenodd\" clip-rule=\"evenodd\" d=\"M32.0668 17.0854L28.8221 13.9454L18.2008 24.671L16.8983 29.0827L21.4257 27.8309L32.0668 17.0854ZM16 32.75H24V31.25H16V32.75Z\" fill=\"white\"/>\n\t\t\t</svg>\n\t\t\t<div class=\"welcome-panel-column-content\">\n\t\t\t\t<h3>{}</h3>\n\t\t\t\t<p>{}</p>\n\t\t\t\t<a href=\"{}\">{}</a>\n\t\t\t</div>\n\t\t</div>\n\t\t<div class=\"welcome-panel-column\">\n\t\t\t<svg width=\"48\" height=\"48\" viewBox=\"0 0 48 48\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" focusable=\"false\">\n\t\t\t\t<rect width=\"48\" height=\"48\" rx=\"4\" fill=\"#1E1E1E\"/>\n\t\t\t\t<path fill-rule=\"evenodd\" clip-rule=\"evenodd\" d=\"M18 16h12a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H18a2 2 0 0 1-2-2V18a2 2 0 0 1 2-2zm12 1.5H18a.5.5 0 0 0-.5.5v3h13v-3a.5.5 0 0 0-.5-.5zm.5 5H22v8h8a.5.5 0 0 0 .5-.5v-7.5zm-10 0h-3V30a.5.5 0 0 0 .5.5h2.5v-8z\" fill=\"#fff\"/>\n\t\t\t</svg>\n\t\t\t<div class=\"welcome-panel-column-content\">\n\t\t\t",
        __(ctx, "Welcome to WordPress!"),
        esc_url(ctx, &admin_url(ctx, "about.php")),
        sprintf(&__(ctx, "Learn more about the %s version."), &[&esc_html(ctx, &display_version)]),
        __(ctx, "Author rich content with blocks and patterns"),
        __(ctx, "Block patterns are pre-configured block layouts. Use them to get inspired or create new pages in a flash."),
        esc_url(ctx, &admin_url(ctx, "post-new.php?post_type=page")),
        __(ctx, "Add a new page"),
    ));
    if is_block_theme {
        e(ctx, &format!(
            "\t\t\t\t<h3>{}</h3>\n\t\t\t\t<p>{}</p>\n\t\t\t\t<a href=\"{}\">{}</a>\n\t\t\t",
            __(ctx, "Customize your entire site with block themes"),
            __(ctx, "Design everything on your site &#8212; from the header down to the footer, all using blocks and patterns."),
            esc_url(ctx, &admin_url(ctx, "site-editor.php")),
            __(ctx, "Open site editor")
        ));
    } else {
        e(ctx, &format!("\t\t\t\t<h3>{}</h3>\n\t\t\t\t<p>{}</p>\n\t\t\t\t", __(ctx, "Start Customizing"), __(ctx, "Configure your site&#8217;s logo, header, menus, and more in the Customizer.")));
        if can(ctx, "customize") {
            let url = crate::slots::slots(ctx).customize_url.clone().map(|f| f(ctx)).unwrap_or_else(|| admin_url(ctx, "customize.php"));
            e(ctx, &format!("\t<a class=\"load-customize hide-if-no-customize\" href=\"{url}\">{}</a>\n\t\t\t\t", __(ctx, "Open the Customizer")));
        }
        e(ctx, "\t\t\t");
    }
    e(ctx, "\t\t\t</div>\n\t\t</div>\n\t\t<div class=\"welcome-panel-column\">\n\t\t\t<svg width=\"48\" height=\"48\" viewBox=\"0 0 48 48\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" focusable=\"false\">\n\t\t\t\t<rect width=\"48\" height=\"48\" rx=\"4\" fill=\"#1E1E1E\"/>\n\t\t\t\t<path fill-rule=\"evenodd\" clip-rule=\"evenodd\" d=\"M31 24a7 7 0 0 1-7 7V17a7 7 0 0 1 7 7zm-7-8a8 8 0 1 1 0 16 8 8 0 0 1 0-16z\" fill=\"#fff\"/>\n\t\t\t</svg>\n\t\t\t<div class=\"welcome-panel-column-content\">\n\t\t\t");
    if is_block_theme {
        e(ctx, &format!(
            "\t\t\t\t<h3>{}</h3>\n\t\t\t\t<p>{}</p>\n\t\t\t\t<a href=\"{}\">{}</a>\n\t\t\t",
            __(ctx, "Switch up your site&#8217;s look & feel with Styles"),
            __(ctx, "Tweak your site, or give it a whole new look! Get creative &#8212; how about a new color palette or font?"),
            esc_url(ctx, &rf_core::util::add_query_arg(&[("p", Some(&rf_core::util::rawurlencode("/styles")))], &admin_url(ctx, "site-editor.php"))),
            __(ctx, "Edit styles")
        ));
    } else {
        e(ctx, &format!(
            "\t\t\t\t<h3>{}</h3>\n\t\t\t\t<p>{}</p>\n\t\t\t\t<a href=\"{}\">{}</a>\n\t\t\t",
            __(ctx, "Discover a new way to build your site."),
            __(ctx, "There is a new kind of WordPress theme, called a block theme, that lets you build the site you&#8217;ve always wanted &#8212; with blocks and styles."),
            esc_url(ctx, &__(ctx, "https://wordpress.org/documentation/article/block-themes/")),
            __(ctx, "Learn about block themes")
        ));
    }
    e(ctx, "\t\t\t</div>\n\t\t</div>\n\t</div>\n\t</div>\n\t");
}

/// `wp-admin/index.php` (the Dashboard).
pub fn index_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    wp_dashboard_setup(ctx);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "dashboard");
    if can(ctx, "install_plugins") {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "plugin-install");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
    }
    if can(ctx, "upload_files") {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "media-upload");
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "thickbox");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "thickbox");
    if wp_is_mobile(ctx) {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "jquery-touch-punch");
    }
    let title = __(ctx, "Dashboard");
    crate::state::set_title(ctx, &title);
    crate::state::set_parent_file(ctx, "index.php");
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        let p = |t: &str| format!("<p>{}</p>", __(ctx, t));
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &(p("Welcome to your WordPress Dashboard!") + &p("The Dashboard is the first place you will come to every time you log into your site. It is where you will find all your WordPress tools. If you need help, just click the &#8220;Help&#8221; tab above the screen title."))));
        s.add_help_tab(ctx, HelpTab::new("help-navigation", &__(ctx, "Navigation"), &(p("The left-hand navigation menu provides links to all of the WordPress administration screens, with submenu items displayed on hover. You can minimize this menu to a narrow icon strip by clicking on the Collapse Menu arrow at the bottom.") + &p("Links in the Toolbar at the top of the screen connect your dashboard and the front end of your site, and provide access to your profile and helpful WordPress information."))));
        s.add_help_tab(ctx, HelpTab::new("help-layout", &__(ctx, "Layout"), &(p("You can use the following controls to arrange your Dashboard screen to suit your workflow. This is true on most other administration screens as well.") + &p("<strong>Screen Options</strong> &mdash; Use the Screen Options tab to choose which Dashboard boxes to show.") + &p("<strong>Drag and Drop</strong> &mdash; To rearrange the boxes, drag and drop by clicking on the title bar of the selected box and releasing when you see a gray dotted-line rectangle appear in the location you want to place the box.") + &p("<strong>Box Controls</strong> &mdash; Click the title bar of the box to expand or collapse it. Some boxes added by plugins may have configurable content, and will show a &#8220;Configure&#8221; link in the title bar if you hover over it."))));
        let mut help = p("The boxes on your Dashboard screen are:");
        if can(ctx, "edit_theme_options") {
            help += &p("<strong>Welcome</strong> &mdash; Shows links for some of the most common tasks when setting up a new site.");
        }
        if can(ctx, "view_site_health_checks") {
            help += &p("<strong>Site Health Status</strong> &mdash; Informs you of any potential issues that should be addressed to improve the performance or security of your website.");
        }
        if can(ctx, "edit_posts") {
            help += &p("<strong>At a Glance</strong> &mdash; Displays a summary of the content on your site and identifies which theme and version of WordPress you are using.");
        }
        help += &p("<strong>Activity</strong> &mdash; Shows the upcoming scheduled posts, recently published posts, and the most recent comments on your posts and allows you to moderate them.");
        if can(ctx, "edit_posts") {
            help += &p("<strong>Quick Draft</strong> &mdash; Allows you to create a new post and save it as a draft. Also displays links to the 3 most recent draft posts you've started.");
        }
        if rf_auth::branding::enabled(ctx) {
            help += "<p><strong>RustFolio</strong> &mdash; Shows your RustFolio version and links to the release notes and the project.</p>";
        } else {
        help += &format!(
            "<p>{}</p>",
            sprintf(
                &__(ctx, "<strong>WordPress Events and News</strong> &mdash; Upcoming events near you as well as the latest news from the official WordPress project and the <a href=\"%s\">WordPress Planet</a>."),
                &[&__(ctx, "https://planet.wordpress.org/")]
            )
        );
        }
        s.add_help_tab(ctx, HelpTab::new("help-content", &__(ctx, "Content"), &help));
        let wp_version = get_bloginfo_filter(ctx, "version", "display");
        let mut version_text = sprintf(&__(ctx, "Version %s"), &[&wp_version]);
        if !regex::Regex::new("alpha|beta|RC").unwrap().is_match(&wp_version) {
            let url = sprintf(&esc_url(ctx, &__(ctx, "https://wordpress.org/documentation/wordpress-version/version-%s/")), &[&rf_formatting::sanitize::sanitize_title(ctx, &wp_version, "", "save")]);
            version_text = format!("<a href=\"{url}\">{version_text}</a>");
        }
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p><p>{version_text}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/dashboard-screen/\">Documentation on Dashboard</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    // admin-filters.php: `add_action( 'admin_print_scripts-index.php', 'wp_localize_community_events' )`.
    let branded = rf_auth::branding::enabled(ctx);
    if !branded {
        add_action(ctx, "admin_print_scripts-index.php", "wp_localize_community_events", 10, |ctx: &Ctx, _: &[Value]| wp_localize_community_events(ctx));
    }
    admin_header(ctx)?;
    e(ctx, &format!("\n<div class=\"wrap\">\n\t<h1>{}</h1>\n\n\t", esc_html(ctx, &title)));
    if req_nonempty(ctx, "admin_email_remind_later") && get(ctx, "admin_email_remind_later").is_some() {
        let interval = value_intval(&apply_filters(ctx, "admin_email_remind_interval", json!(3 * 86400), &[]));
        let postponed = value_intval(&opt_value(ctx, "admin_email_lifespan"));
        let passed = ctx.time() - (postponed - interval);
        if passed < 60 {
            let msg = sprintf(&__(ctx, "The admin email verification page will reappear after %s."), &[&rf_formatting::text::human_time_diff(ctx, ctx.time() + interval, None)]);
            wp_admin_notice(ctx, &msg, &NoticeArgs { kind: "success".into(), dismissible: true, ..Default::default() });
        }
    }
    e(ctx, "\n");
    if has_filter(ctx, "welcome_panel") && can(ctx, "edit_theme_options") {
        let uid = ctx.current_user_id();
        let option = value_intval(&rf_models::users::get_user_meta(ctx, uid, "show_welcome_panel", true));
        let email = rf_models::users::get_userdata(ctx, uid).ok().flatten().map(|u| u.user_email).unwrap_or_default();
        let hide = option == 0 || (option == 2 && email != opt(ctx, "admin_email"));
        let classes = if hide { "welcome-panel hidden" } else { "welcome-panel" };
        e(ctx, &format!("\n\t<div id=\"welcome-panel\" class=\"{}\">\n\t\t", esc_attr(ctx, classes)));
        e(ctx, &wp_nonce_field(ctx, "welcome-panel-nonce", "welcomepanelnonce", false));
        e(ctx, &format!(
            "\t\t<a class=\"welcome-panel-close\" href=\"{}\" aria-label=\"{}\">{}</a>\n\t\t",
            esc_url(ctx, &admin_url(ctx, "?welcome=0")),
            esc_attr__(ctx, "Dismiss the welcome panel"),
            __(ctx, "Dismiss")
        ));
        do_action(ctx, "welcome_panel", &[]);
        e(ctx, "\t</div>\n");
    }
    e(ctx, "\n\t<div id=\"dashboard-widgets-wrap\">\n\t");
    wp_dashboard(ctx);
    e(ctx, "\t</div><!-- dashboard-widgets-wrap -->\n\n</div><!-- wrap -->\n\n");
    if !branded {
        wp_print_community_events_templates(ctx);
    }
    admin_footer(ctx);
    Ok(finish(ctx))
}
