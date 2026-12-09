//! The Settings API registry (`register_setting()`, `unregister_setting()`,
//! `get_registered_settings()`, `filter_default_option()`, `register_initial_settings()`
//! from option.php; `add_allowed_options()`, `remove_allowed_options()`,
//! `option_update_filter()` from plugin.php) and `wp-admin/options.php` (the save handler
//! for every settings screen and the "All Settings" screen).

use crate::bootstrap::*;
use crate::template::{add_settings_error, get_settings_errors, submit_button, wp_admin_notice, NoticeArgs};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{Hooks, apply_filters, apply_filters_bool};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Response, RfResult, Value, json};
use std::sync::Arc;

/// A `sanitize_callback`.
pub type SanitizeCallback = Arc<dyn Fn(&Ctx, Value) -> Value + Send + Sync>;

/// Formerly this crate's own `$wp_registered_settings` / `$new_allowed_options`. The
/// registry is shared (`rf_core::options`, also read by the REST settings controller); this
/// type is unused and kept for API compatibility.
#[derive(Default, Clone)]
pub struct SettingsRegistry {
    /// option name → args (`type`, `group`, `label`, `description`, `show_in_rest`, `default`).
    pub settings: IndexMap<String, Value>,
    /// `$new_allowed_options`: group → option names.
    pub new_allowed_options: IndexMap<String, Vec<String>>,
}

/// `register_setting( $option_group, $option_name, $args )` (shared registry in
/// `rf_core::options`). `sanitize` is the `sanitize_callback` (attached as a
/// `sanitize_option_{$option_name}` filter).
pub fn register_setting(ctx: &Ctx, option_group: &str, option_name: &str, args: Value, sanitize: Option<SanitizeCallback>) {
    let sanitize = sanitize.map(|cb| -> rf_core::options::SettingSanitizer { Arc::new(move |ctx, v, _| cb(ctx, v)) });
    rf_core::options::register_setting_with(ctx, option_group, option_name, args, sanitize);
}

/// `unregister_setting( $option_group, $option_name )`.
pub fn unregister_setting(ctx: &Ctx, option_group: &str, option_name: &str) {
    rf_core::options::unregister_setting(ctx, option_group, option_name);
}

/// `get_registered_settings()`.
pub fn get_registered_settings(ctx: &Ctx) -> IndexMap<String, Value> {
    rf_core::options::get_registered_settings(ctx)
}

/// `filter_default_option( $default_value, $option, $passed_default )`.
pub fn filter_default_option(ctx: &Ctx, default_value: Value, option: &str, passed_default: bool) -> Value {
    rf_core::options::filter_default_option(ctx, default_value, option, passed_default)
}

/// `register_initial_settings()` (hooked to `rest_api_init`, as in WordPress 7.1 default-filters.php).
pub fn register_initial_settings(ctx: &Ctx) {
    let reg = |group: &str, name: &str, a: Value| register_setting(ctx, group, name, a, None);
    reg("general", "blogname", json!({"show_in_rest": {"name": "title"}, "type": "string", "label": __(ctx, "Title"), "description": __(ctx, "Site title.")}));
    reg("general", "blogdescription", json!({"show_in_rest": {"name": "description"}, "type": "string", "label": __(ctx, "Tagline"), "description": __(ctx, "Site tagline.")}));
    reg("general", "siteurl", json!({"show_in_rest": {"name": "url", "schema": {"format": "uri"}}, "type": "string", "description": __(ctx, "Site URL.")}));
    reg("general", "admin_email", json!({"show_in_rest": {"name": "email", "schema": {"format": "email"}}, "type": "string", "description": __(ctx, "This address is used for admin purposes, like new user notification.")}));
    reg("general", "timezone_string", json!({"show_in_rest": {"name": "timezone"}, "type": "string", "description": __(ctx, "A city in the same timezone as you.")}));
    reg("general", "date_format", json!({"show_in_rest": true, "type": "string", "description": __(ctx, "A date format for all date strings.")}));
    reg("general", "time_format", json!({"show_in_rest": true, "type": "string", "description": __(ctx, "A time format for all time strings.")}));
    reg("general", "start_of_week", json!({"show_in_rest": true, "type": "integer", "description": __(ctx, "A day number of the week that the week should start on.")}));
    reg("general", "WPLANG", json!({"show_in_rest": {"name": "language"}, "type": "string", "description": __(ctx, "WordPress locale code."), "default": "en_US"}));
    reg("writing", "use_smilies", json!({"show_in_rest": true, "type": "boolean", "description": __(ctx, "Convert emoticons like :-) and :-P to graphics on display."), "default": true}));
    reg("writing", "default_category", json!({"show_in_rest": true, "type": "integer", "description": __(ctx, "Default post category.")}));
    reg("writing", "default_post_format", json!({"show_in_rest": true, "type": "string", "description": __(ctx, "Default post format.")}));
    reg("reading", "posts_per_page", json!({"show_in_rest": true, "type": "integer", "label": __(ctx, "Maximum posts per page"), "description": __(ctx, "Blog pages show at most."), "default": 10}));
    reg("reading", "show_on_front", json!({"show_in_rest": true, "type": "string", "label": __(ctx, "Show on front"), "description": __(ctx, "What to show on the front page")}));
    reg("reading", "page_on_front", json!({"show_in_rest": true, "type": "integer", "label": __(ctx, "Page on front"), "description": __(ctx, "The ID of the page that should be displayed on the front page")}));
    reg("reading", "page_for_posts", json!({"show_in_rest": true, "type": "integer", "description": __(ctx, "The ID of the page that should display the latest posts")}));
    reg("discussion", "default_ping_status", json!({"show_in_rest": {"schema": {"enum": ["open", "closed"]}}, "type": "string", "description": __(ctx, "Allow link notifications from other blogs (pingbacks and trackbacks) on new articles.")}));
    reg("discussion", "default_comment_status", json!({"show_in_rest": {"schema": {"enum": ["open", "closed"]}}, "type": "string", "label": __(ctx, "Allow comments on new posts"), "description": __(ctx, "Allow people to submit comments on new posts.")}));
}

/// `add_allowed_options( $new_options, $options )`.
pub fn add_allowed_options(new_options: &IndexMap<String, Vec<String>>, mut options: IndexMap<String, Vec<String>>) -> IndexMap<String, Vec<String>> {
    for (page, keys) in new_options {
        for key in keys {
            let list = options.entry(page.clone()).or_default();
            if !list.contains(key) {
                list.push(key.clone());
            }
        }
    }
    options
}

/// `remove_allowed_options( $del_options, $options )`.
pub fn remove_allowed_options(del_options: &IndexMap<String, Vec<String>>, mut options: IndexMap<String, Vec<String>>) -> IndexMap<String, Vec<String>> {
    for (page, keys) in del_options {
        if let Some(list) = options.get_mut(page) {
            list.retain(|k| !keys.contains(k));
        }
    }
    options
}

fn map_to_value(m: &IndexMap<String, Vec<String>>) -> Value {
    let mut o = Map::new();
    for (k, v) in m {
        o.insert(k.clone(), json!(v));
    }
    Value::Object(o)
}

fn value_to_map(v: &Value) -> IndexMap<String, Vec<String>> {
    let mut out = IndexMap::new();
    if let Value::Object(o) = v {
        for (k, list) in o {
            out.insert(k.clone(), crate::screen::value_to_str_list(list));
        }
    }
    out
}

/// `option_update_filter( $options )` (the `allowed_options` filter).
pub fn option_update_filter(ctx: &Ctx, options: Value) -> Value {
    let new = rf_core::options::get_registered_allowed_options(ctx);
    map_to_value(&add_allowed_options(&new, value_to_map(&options)))
}

/// The `$allowed_options` array built by options.php (before the filters).
pub fn default_allowed_options(ctx: &Ctx) -> IndexMap<String, Vec<String>> {
    let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut a: IndexMap<String, Vec<String>> = IndexMap::new();
    a.insert(
        "general".into(),
        v(&["blogname", "blogdescription", "site_icon", "gmt_offset", "date_format", "time_format", "start_of_week", "timezone_string", "WPLANG", "new_admin_email"]),
    );
    a.insert(
        "discussion".into(),
        v(&[
            "default_pingback_flag", "default_ping_status", "default_comment_status", "comments_notify", "moderation_notify", "comment_moderation",
            "require_name_email", "comment_previously_approved", "comment_max_links", "moderation_keys", "disallowed_keys", "show_avatars",
            "avatar_rating", "avatar_default", "close_comments_for_old_posts", "close_comments_days_old", "thread_comments",
            "thread_comments_depth", "page_comments", "comments_per_page", "default_comments_page", "comment_order", "comment_registration",
            "show_comments_cookies_opt_in", "wp_notes_notify",
        ]),
    );
    a.insert(
        "media".into(),
        v(&[
            "thumbnail_size_w", "thumbnail_size_h", "thumbnail_crop", "medium_size_w", "medium_size_h", "large_size_w", "large_size_h",
            "image_default_size", "image_default_align", "image_default_link_type",
        ]),
    );
    a.insert("reading".into(), v(&["posts_per_page", "posts_per_rss", "rss_use_excerpt", "show_on_front", "page_on_front", "page_for_posts", "blog_public"]));
    a.insert("writing".into(), v(&["default_category", "default_email_category", "default_link_category", "default_post_format"]));
    a.insert("misc".into(), vec![]);
    a.insert("options".into(), vec![]);
    a.insert("privacy".into(), vec![]);
    if apply_filters_bool(ctx, "enable_post_by_email_configuration", true, &[]) {
        a["writing"].extend(v(&["mailserver_url", "mailserver_port", "mailserver_login", "mailserver_pass"]));
    }
    let charset = opt(ctx, "blog_charset");
    let is_utf8 = ["utf8", "utf-8"].contains(&charset.to_lowercase().as_str());
    if !is_utf8 {
        a["reading"].push("blog_charset".into());
    }
    let idv = rf_core::php::value_intval(&rf_core::options::get_site_option(ctx, "initial_db_version", Value::Bool(false)));
    if idv < 32453 {
        a["writing"].extend(v(&["use_smilies", "use_balanceTags"]));
    }
    if ctx.cfg().constant("WP_SITEURL").is_none() {
        a["general"].push("siteurl".into());
    }
    if ctx.cfg().constant("WP_HOME").is_none() {
        a["general"].push("home".into());
    }
    a["general"].extend(v(&["users_can_register", "default_role"]));
    if opt(ctx, "blog_public") == "1" {
        a["writing"].push("ping_sites".into());
    }
    a["media"].push("uploads_use_yearmonth_folders".into());
    let up = opt(ctx, "upload_path");
    if !opt(ctx, "upload_url_path").is_empty() || (!up.is_empty() && up != "wp-content/uploads") {
        a["media"].extend(v(&["upload_path", "upload_url_path"]));
    }
    a
}

/// `wp-admin/options.php`.
pub fn options_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    crate::state::set_title(ctx, &__(ctx, "Settings"));
    crate::state::set_parent_file(ctx, "options-general.php");
    let action = req(ctx, "action").filter(|a| !a.is_empty()).map(|a| sanitize_text_field(ctx, &a)).unwrap_or_default();
    let mut option_page = req(ctx, "option_page").filter(|a| !a.is_empty()).map(|a| sanitize_text_field(ctx, &a)).unwrap_or_default();
    if option_page.is_empty() {
        option_page = "options".into();
    }
    let capability = rf_core::hooks::apply_filters_str(ctx, &format!("option_page_capability_{option_page}"), "manage_options", &[]);
    if !can(ctx, &capability) {
        let m = format!(
            "<h1>{}</h1><p>{}</p>",
            __(ctx, "You need a higher level of permission."),
            __(ctx, "Sorry, you are not allowed to manage options for this site.")
        );
        return Err(rf_auth::die::wp_die(ctx, m.as_str(), "", 403u16));
    }
    if let Some(hash) = get(ctx, "adminhash").filter(|h| !h.is_empty()) {
        let details = opt_value(ctx, "adminhash");
        let mut redirect = "options-general.php?updated=false";
        let stored = details.get("hash").map(to_php_string);
        let newemail = details.get("newemail").map(to_php_string).unwrap_or_default();
        // `hash_equals( $new_admin_details['hash'], $_GET['adminhash'] )`: timing-safe
        // (roadmap quick win 16, security audit S-14).
        let matches = details.is_object() && stored.as_deref().is_some_and(|known| rf_auth::crypto::hash_equals(known, &hash));
        if matches && !newemail.is_empty() {
            rf_core::options::update_option(ctx, "admin_email", json!(newemail), None)?;
            rf_core::options::delete_option(ctx, "adminhash")?;
            rf_core::options::delete_option(ctx, "new_admin_email")?;
            redirect = "options-general.php?updated=true";
        }
        return Err(redirect_exit(ctx, &admin_url(ctx, redirect)));
    } else if get(ctx, "dismiss").as_deref() == Some("new_admin_email") {
        check_admin_referer(ctx, "dismiss-1-new_admin_email", "_wpnonce")?;
        rf_core::options::delete_option(ctx, "adminhash")?;
        rf_core::options::delete_option(ctx, "new_admin_email")?;
        return Err(redirect_exit(ctx, &admin_url(ctx, "options-general.php?updated=true")));
    }
    let allowed = default_allowed_options(ctx);
    let allowed_v = apply_filters(ctx, "whitelist_options", map_to_value(&allowed), &[]);
    let allowed_v = apply_filters(ctx, "allowed_options", allowed_v, &[]);
    let allowed = value_to_map(&allowed_v);

    if action == "update" {
        let unregistered = option_page == "options" && !post_isset(ctx, "option_page");
        if unregistered {
            check_admin_referer(ctx, "update-options", "_wpnonce")?;
        } else {
            check_admin_referer(ctx, &format!("{option_page}-options"), "_wpnonce")?;
        }
        if !allowed.contains_key(&option_page) {
            let m = sprintf(
                &__(ctx, "<strong>Error:</strong> The %s options page is not in the allowed options list."),
                &[&format!("<code>{}</code>", esc_html(ctx, &option_page))],
            );
            return Err(die(ctx, &m));
        }
        let mut postv: Map<String, Value> = match &ctx.req.post {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        let options: Option<Vec<String>> = if option_page == "options" {
            postv.get("page_options").map(|p| to_php_string(p).split(',').map(str::to_string).collect())
        } else {
            Some(allowed[&option_page].clone())
        };
        if option_page == "general" {
            fix_general_post(ctx, &mut postv);
        }
        match options {
            Some(list) if !list.is_empty() => {
                for option in list {
                    let option = option.trim().to_string();
                    let value = match postv.get(&option) {
                        Some(Value::String(s)) => json!(s.trim()),
                        Some(v @ (Value::Array(_) | Value::Object(_))) => v.clone(),
                        Some(v) => json!(to_php_string(v).trim()),
                        None => Value::Null,
                    };
                    rf_core::options::update_option(ctx, &option, value, None)?;
                }
            }
            _ => add_settings_error(ctx, "general", "settings_updated", &__(ctx, "Settings save failed."), "error"),
        }
        if get_settings_errors(ctx, "", false).is_empty() {
            add_settings_error(ctx, "general", "settings_updated", &__(ctx, "Settings saved."), "success");
        }
        let errs: Vec<Value> = get_settings_errors(ctx, "", false).iter().map(|e| e.to_value()).collect();
        rf_core::options::set_transient(ctx, "settings_errors", Value::Array(errs), 30)?;
        let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default();
        let goback = rf_core::util::add_query_arg(&[("settings-updated", Some("true"))], &referer);
        return Err(redirect_exit(ctx, &goback));
    }

    crate::header::admin_header(ctx)?;
    all_settings_body(ctx)?;
    crate::header::admin_footer(ctx);
    Ok(finish(ctx))
}

fn fix_general_post(ctx: &Ctx, postv: &mut Map<String, Value>) {
    let custom = "\\c\\u\\s\\t\\o\\m";
    for f in ["date_format", "time_format"] {
        let cf = format!("{f}_custom");
        if postv.get(f).is_some_and(truthy) && postv.contains_key(&cf) && postv.get(f).map(to_php_string).as_deref() == Some(custom) {
            let c = postv[&cf].clone();
            postv.insert(f.into(), c);
        }
    }
    let tz = postv.get("timezone_string").map(to_php_string);
    if let Some(tz) = tz {
        let utc_re = regex::Regex::new(r"^UTC[+-]").expect("regex");
        if !tz.is_empty() && utc_re.is_match(&tz) {
            let off = regex::Regex::new(r"UTC\+?").expect("regex").replace(&tz, "").into_owned();
            postv.insert("gmt_offset".into(), json!(off));
            postv.insert("timezone_string".into(), json!(""));
        } else if !TIMEZONES_BC.lines().any(|z| z == tz) {
            let current = opt(ctx, "timezone_string");
            if !current.is_empty() {
                postv.insert("timezone_string".into(), json!(current));
            } else {
                postv.insert("gmt_offset".into(), opt_value(ctx, "gmt_offset"));
                postv.insert("timezone_string".into(), json!(""));
            }
            add_settings_error(ctx, "general", "settings_updated", &__(ctx, "The timezone you have entered is not valid. Please select a valid timezone."), "error");
        }
    }
    // WPLANG: language packs cannot be downloaded (offline); the posted value is kept.
}

/// `timezone_identifiers_list()` of the reference PHP (8.3).
pub const TIMEZONES: &str = include_str!("../data/timezones.txt");
/// `timezone_identifiers_list( DateTimeZone::ALL_WITH_BC )`.
pub const TIMEZONES_BC: &str = include_str!("../data/timezones_bc.txt");

fn is_serialized(s: &str) -> bool {
    rf_core::php::is_serialized(s)
}

fn all_settings_body(ctx: &Ctx) -> RfResult<()> {
    ctx.echo(&format!("\n<div class=\"wrap\">\n\t<h1>{}</h1>\n\n\t", esc_html__(ctx, "All Settings")));
    wp_admin_notice(
        ctx,
        &format!(
            "<strong>{}</strong> {}",
            __(ctx, "Warning:"),
            __(ctx, "This page allows direct access to your site settings. You can break things here. Please be cautious!")
        ),
        &NoticeArgs::typed("warning"),
    );
    ctx.echo("\t<form name=\"form\" action=\"options.php\" method=\"post\" id=\"all-options\">\n\t\t");
    ctx.echo(&crate::util::wp_nonce_field(ctx, "options-options", "_wpnonce", true));
    ctx.echo("\t\t<input type=\"hidden\" name=\"action\" value=\"update\" />\n\t\t<input type=\"hidden\" name=\"option_page\" value=\"options\" />\n\t\t<table class=\"form-table\" role=\"presentation\">\n");
    let rows = ctx.db().get_results(&format!("SELECT * FROM {}options ORDER BY option_name", ctx.db().prefix), ())?;
    let mut to_update: Vec<String> = Vec::new();
    for r in rows {
        let name = r.s("option_name").to_string();
        let raw = r.s("option_value").to_string();
        if name.is_empty() {
            continue;
        }
        let mut disabled = (name == "home" && ctx.cfg().constant("WP_HOME").is_some()) || (name == "siteurl" && ctx.cfg().constant("WP_SITEURL").is_some());
        let value: String;
        if is_serialized(&raw) {
            if raw.starts_with("s:") && raw.ends_with("\";") {
                value = to_php_string(&rf_core::php::maybe_unserialize(&raw));
                to_update.push(name.clone());
            } else {
                value = "SERIALIZED DATA".into();
                disabled = true;
            }
        } else if name.starts_with("connectors_") && name.ends_with("_api_key") {
            value = mask_api_key(&raw);
            disabled = true;
        } else {
            value = raw;
            to_update.push(name.clone());
        }
        let class = if disabled { "all-options disabled" } else { "all-options" };
        let n = esc_attr(ctx, &name);
        ctx.echo(&format!("<tr>\n\t<th scope=\"row\"><label for=\"{n}\">{}</label></th>\n<td>\n\t", esc_html(ctx, &name)));
        if value.contains('\n') {
            ctx.echo(&format!(
                "\t\t<textarea class=\"{class}\" name=\"{n}\" id=\"{n}\" cols=\"30\" rows=\"5\">{}</textarea>\n\t",
                esc_textarea(ctx, &value)
            ));
        } else {
            ctx.echo(&format!(
                "\t\t<input class=\"regular-text {class}\" type=\"text\" name=\"{n}\" id=\"{n}\" value=\"{}\"{} />\n\t",
                esc_attr(ctx, &value),
                disabled_bool(disabled)
            ));
        }
        ctx.echo("</td>\n</tr>\n");
    }
    ctx.echo(&format!("</table>\n\n<input type=\"hidden\" name=\"page_options\" value=\"{}\" />\n\n", esc_attr(ctx, &to_update.join(","))));
    submit_button(ctx, &__(ctx, "Save Changes"), "primary", "Update", true, None);
    ctx.echo("\n</form>\n</div>\n\n");
    Ok(())
}

/// `_wp_connectors_mask_api_key( $key )`.
pub fn mask_api_key(key: &str) -> String {
    let n = key.len();
    if n <= 4 {
        return key.to_string();
    }
    let tail = String::from_utf8_lossy(&key.as_bytes()[n - 4..]).into_owned();
    format!("{}{tail}", "\u{2022}".repeat(16.min(n - 4)))
}

/// Install the Settings API hooks.
pub fn register_hooks(h: &mut Hooks) {
    h.add_action("rest_api_init", "register_initial_settings", 10, |ctx, _| register_initial_settings(ctx));
    h.add_filter("allowed_options", "option_update_filter", 10, |ctx, v, _| option_update_filter(ctx, v));
}
