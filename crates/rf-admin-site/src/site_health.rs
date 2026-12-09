//! `WP_Site_Health` (wp-admin/includes/class-wp-site-health.php), `wp-admin/site-health.php`
//! (Status tab, plus the Info tab of [`crate::debug_data`]) and the
//! `health-check-site-status-result` Ajax action.
//!
//! The direct tests run on the Status screen and are localized as `SiteHealth` exactly like
//! PHP. The async tests are listed by REST URL (they are answered by rf-rest-site's
//! `wp-site-health/v1` controller; [`site_health_test`] is the backend for its slot).
//! PHP runtime facts come from [`crate::php_env`].

use crate::php_env;
use crate::util::*;
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_admin::template::{NoticeArgs, wp_admin_notice};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::{Ctx, Map, Response, RfResult, Value};
use serde_json::json;

const MB_IN_BYTES: f64 = 1_048_576.0;

/// Per-request `WP_Site_Health` instance state.
#[derive(Default)]
struct Instance {
    constructed: bool,
    mysql_server_version: Option<String>,
    is_mariadb: bool,
}

fn instance(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<Instance>> {
    ctx.st::<Instance>()
}

/// PHP's `version_compare( $a, $b, $op )`.
fn vc(a: &str, b: &str, op: &str) -> bool {
    let c = rf_admin::header::version_compare(a, b);
    match op {
        "<" => c < 0,
        "<=" => c <= 0,
        ">" => c > 0,
        ">=" => c >= 0,
        _ => c == 0,
    }
}

/// `WP_Site_Health::get_instance()`: the constructor's side effects run once per request
/// (the weekly `wp_site_health_scheduled_check` event and the screen hooks).
pub fn get_instance(ctx: &Ctx) -> RfResult<()> {
    if instance(ctx).borrow().constructed {
        return Ok(());
    }
    instance(ctx).borrow_mut().constructed = true;
    maybe_create_scheduled_event(ctx)?;
    rf_core::hooks::add_filter(ctx, "admin_body_class", "WP_Site_Health::admin_body_class", 10, |ctx, v, _| {
        let screen_id = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
        if screen_id != "site-health" {
            return v;
        }
        json!(format!("{} site-health", vs(&v)))
    });
    rf_core::hooks::add_action(ctx, "admin_enqueue_scripts", "WP_Site_Health::enqueue_scripts", 10, |ctx, _| enqueue_scripts(ctx));
    rf_core::hooks::add_action(ctx, "site_health_tab_content", "WP_Site_Health::show_site_health_tab", 10, |ctx, args| {
        if args.first().map(vs).as_deref() == Some("debug") {
            crate::debug_data::site_health_info_tab(ctx);
        }
    });
    Ok(())
}

/// `maybe_create_scheduled_event()`.
fn maybe_create_scheduled_event(ctx: &Ctx) -> RfResult<()> {
    if rf_core::cron::wp_next_scheduled(ctx, "wp_site_health_scheduled_check", &json!([]))?.is_none() && !rf_l10n::state::wp_installing(ctx) {
        let ts = ctx.time() + 86_400;
        rf_core::cron::wp_schedule_event(ctx, &json!(ts), "weekly", "wp_site_health_scheduled_check", &json!([]), false)?;
    }
    Ok(())
}

fn badge(ctx: &Ctx, label: &str) -> Value {
    json!({"label": __(ctx, label), "color": "blue"})
}

fn p(s: &str) -> String {
    format!("<p>{s}</p>")
}

fn external_action(ctx: &Ctx, url: &str, label: &str) -> String {
    format!(
        "<p><a href=\"{}\" target=\"_blank\">{}<span class=\"screen-reader-text\"> {}</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a></p>",
        esc_url(ctx, url),
        __(ctx, label),
        __(ctx, "(opens in a new tab)")
    )
}

fn append(r: &mut Value, key: &str, s: &str) {
    let cur = r.get(key).map(vs).unwrap_or_default();
    r[key] = json!(cur + s);
}

fn set(r: &mut Value, key: &str, v: impl Into<Value>) {
    r[key] = v.into();
}

fn ntr(ctx: &Ctx, single: &str, plural: &str, n: i64) -> String {
    _n(ctx, single, plural, n)
}

fn is_development_environment(ctx: &Ctx) -> bool {
    matches!(rf_auth::request::wp_get_environment_type(ctx).as_str(), "development" | "local")
}

/// `WP_Site_Health::get_test_wordpress_version()`.
pub fn get_test_wordpress_version(ctx: &Ctx) -> Value {
    let mut r = json!({"label": "", "status": "", "badge": badge(ctx, "Performance"), "description": "", "actions": "", "test": "wordpress_version"});
    let current = wp_version();
    match rf_admin::menu::get_core_updates(ctx, true, false) {
        None => {
            set(&mut r, "status", "recommended");
            set(&mut r, "label", sprintf(&__(ctx, "WordPress version %s"), &[current]));
            set(&mut r, "description", p(&__(ctx, "Unable to check if any new versions of WordPress are available.")));
            set(&mut r, "actions", format!("<a href=\"{}\">{}</a>", esc_url(ctx, &admin_url(ctx, "update-core.php?force-check=1")), __(ctx, "Check for updates manually")));
        }
        Some(updates) => {
            for update in updates {
                if update.get("response").map(vs).as_deref() == Some("upgrade") {
                    let version = update.get("version").map(vs).unwrap_or_default();
                    let major = |v: &str| {
                        let parts: Vec<&str> = v.split('.').collect();
                        format!("{}.{}", parts.first().unwrap_or(&""), parts.get(1).unwrap_or(&""))
                    };
                    set(&mut r, "label", sprintf(&__(ctx, "WordPress update available (%s)"), &[&version]));
                    set(&mut r, "actions", format!("<a href=\"{}\">{}</a>", esc_url(ctx, &admin_url(ctx, "update-core.php")), __(ctx, "Install the latest version of WordPress")));
                    if major(current) != major(&version) {
                        set(&mut r, "status", "recommended");
                        set(&mut r, "description", p(&__(ctx, "A new version of WordPress is available.")));
                    } else {
                        set(&mut r, "status", "critical");
                        r["badge"]["label"] = json!(__(ctx, "Security"));
                        set(
                            &mut r,
                            "description",
                            p(&__(ctx, "A new minor update is available for your site. Because minor updates often address security, it&#8217;s important to install them.")),
                        );
                    }
                } else {
                    set(&mut r, "status", "good");
                    set(&mut r, "label", sprintf(&__(ctx, "Your version of WordPress (%s) is up to date"), &[current]));
                    set(&mut r, "description", p(&__(ctx, "You are currently running the latest version of WordPress available, keep it up!")));
                }
            }
        }
    }
    r
}

/// `WP_Site_Health::get_test_plugin_version()`.
pub fn get_test_plugin_version(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Your plugins are all up to date"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&__(ctx, "Plugins extend your site&#8217;s functionality with things like contact forms, ecommerce and much more. That means they have deep access to your site, so it&#8217;s vital to keep them up to date.")),
        "actions": format!("<p><a href=\"{}\">{}</a></p>", esc_url(ctx, &admin_url(ctx, "plugins.php")), __(ctx, "Manage your plugins")),
        "test": "plugin_version",
    });
    let plugins = crate::plugin_api::get_plugins(ctx, "");
    let updates: Vec<String> = crate::update_core_screen::get_plugin_updates(ctx).into_iter().map(|(k, _, _)| k).collect();
    let (mut active, mut total, mut need) = (0i64, 0i64, 0i64);
    for path in plugins.keys() {
        total += 1;
        if crate::plugin_api::is_plugin_active(ctx, path) {
            active += 1;
        }
        if updates.contains(path) {
            need += 1;
        }
    }
    if need > 0 {
        set(&mut r, "status", "critical");
        set(&mut r, "label", __(ctx, "You have plugins waiting to be updated"));
        append(
            &mut r,
            "description",
            &p(&sprintf(&ntr(ctx, "Your site has %d plugin waiting to be updated.", "Your site has %d plugins waiting to be updated.", need), &[&need.to_string()])),
        );
        append(&mut r, "actions", &format!("<p><a href=\"{}\">{}</a></p>", esc_url(ctx, &admin_url(ctx, "plugins.php?plugin_status=upgrade")), __(ctx, "Update your plugins")));
    } else if active == 1 {
        append(&mut r, "description", &p(&__(ctx, "Your site has 1 active plugin, and it is up to date.")));
    } else if active > 0 {
        append(
            &mut r,
            "description",
            &p(&sprintf(&ntr(ctx, "Your site has %d active plugin, and it is up to date.", "Your site has %d active plugins, and they are all up to date.", active), &[&active.to_string()])),
        );
    } else {
        append(&mut r, "description", &p(&__(ctx, "Your site does not have any active plugins.")));
    }
    if total > active {
        let unused = total - active;
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "You should remove inactive plugins"));
        append(
            &mut r,
            "description",
            &format!(
                "<p>{} {}</p>",
                sprintf(&ntr(ctx, "Your site has %d inactive plugin.", "Your site has %d inactive plugins.", unused), &[&unused.to_string()]),
                __(ctx, "Inactive plugins are tempting targets for attackers. If you are not going to use a plugin, you should consider removing it.")
            ),
        );
        append(&mut r, "actions", &format!("<p><a href=\"{}\">{}</a></p>", esc_url(ctx, &admin_url(ctx, "plugins.php?plugin_status=inactive")), __(ctx, "Manage inactive plugins")));
    }
    r
}

/// `WP_Site_Health::get_test_theme_version()`.
pub fn get_test_theme_version(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Your themes are all up to date"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&__(ctx, "Themes add your site&#8217;s look and feel. It&#8217;s important to keep them up to date, to stay consistent with your brand and keep your site secure.")),
        "actions": format!("<p><a href=\"{}\">{}</a></p>", esc_url(ctx, &admin_url(ctx, "themes.php")), __(ctx, "Manage your themes")),
        "test": "theme_version",
    });
    let updates: Vec<String> = crate::update_core_screen::get_theme_updates(ctx).into_iter().map(|(k, _, _)| k).collect();
    let all = rf_theme::themes::wp_get_themes(ctx, &Default::default());
    let active = rf_theme::themes::wp_get_theme(ctx, "", "");
    let default_slug = rf_theme::themes::wp_default_theme(ctx);
    let mut default_theme = Some(rf_theme::themes::wp_get_theme(ctx, &default_slug, ""));
    if !default_theme.as_ref().is_some_and(|t| t.exists()) {
        default_theme = rf_theme::theme::get_core_default_theme(ctx);
    }
    let is_child = rf_theme::dirs::is_child_theme(ctx);
    let mut using_default = false;
    let has_default = default_theme.is_some();
    if let Some(d) = &default_theme
        && (active.get_stylesheet() == d.get_stylesheet() || (is_child && active.get_template() == d.get_template()))
    {
        using_default = true;
    }
    let total = all.len() as i64;
    let need = all.keys().filter(|k| updates.contains(k)).count() as i64;
    let mut allowed = 1i64;
    if is_child {
        allowed += 1;
    }
    if has_default && !using_default {
        allowed += 1;
    }
    let (has_unused, inactive) = if total > allowed { (true, total - allowed) } else { (false, 0) };
    if need > 0 {
        set(&mut r, "status", "critical");
        set(&mut r, "label", __(ctx, "You have themes waiting to be updated"));
        append(
            &mut r,
            "description",
            &p(&sprintf(&ntr(ctx, "Your site has %d theme waiting to be updated.", "Your site has %d themes waiting to be updated.", need), &[&need.to_string()])),
        );
    } else if total == 1 {
        append(&mut r, "description", &p(&__(ctx, "Your site has 1 installed theme, and it is up to date.")));
    } else if total > 0 {
        append(
            &mut r,
            "description",
            &p(&sprintf(&ntr(ctx, "Your site has %d installed theme, and it is up to date.", "Your site has %d installed themes, and they are all up to date.", total), &[&total.to_string()])),
        );
    } else {
        append(&mut r, "description", &p(&__(ctx, "Your site does not have any installed themes.")));
    }
    let name_of = |t: &rf_theme::theme::WpTheme| t.get_str(ctx, "Name");
    let default_name = default_theme.as_ref().map(|d| name_of(d)).unwrap_or_else(|| default_slug.clone());
    if has_unused {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "You should remove inactive themes"));
        let count = sprintf(&ntr(ctx, "Your site has %d inactive theme.", "Your site has %d inactive themes.", inactive), &[&inactive.to_string()]);
        let text = if let Some(parent) = active.parent() {
            if using_default {
                format!(
                    "<p>{count} {}</p>",
                    sprintf(
                        &__(ctx, "To enhance your site&#8217;s security, you should consider removing any themes you are not using. You should keep your active theme, %1$s, and %2$s, its parent theme."),
                        &[&name_of(&active), &name_of(&parent)]
                    )
                )
            } else {
                format!(
                    "<p>{count} {}</p>",
                    sprintf(
                        &__(ctx, "To enhance your site&#8217;s security, you should consider removing any themes you are not using. You should keep %1$s, the default WordPress theme, %2$s, your active theme, and %3$s, its parent theme."),
                        &[&default_name, &name_of(&active), &name_of(&parent)]
                    )
                )
            }
        } else if using_default {
            format!(
                "<p>{} {}</p>",
                sprintf(
                    &ntr(ctx, "Your site has %1$d inactive theme, other than %2$s, your active theme.", "Your site has %1$d inactive themes, other than %2$s, your active theme.", inactive),
                    &[&inactive.to_string(), &name_of(&active)]
                ),
                __(ctx, "You should consider removing any unused themes to enhance your site&#8217;s security.")
            )
        } else {
            format!(
                "<p>{} {}</p>",
                sprintf(
                    &ntr(
                        ctx,
                        "Your site has %1$d inactive theme, other than %2$s, the default WordPress theme, and %3$s, your active theme.",
                        "Your site has %1$d inactive themes, other than %2$s, the default WordPress theme, and %3$s, your active theme.",
                        inactive
                    ),
                    &[&inactive.to_string(), &default_name, &name_of(&active)]
                ),
                __(ctx, "You should consider removing any unused themes to enhance your site&#8217;s security.")
            )
        };
        append(&mut r, "description", &text);
    }
    if !has_default {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "Have a default theme available"));
        append(
            &mut r,
            "description",
            &p(&__(ctx, "Your site does not have any default theme. Default themes are used by WordPress automatically if anything is wrong with your chosen theme.")),
        );
    }
    r
}

/// `wp_check_php_version()`: the Serve Happy answer, `None` when unavailable.
pub fn wp_check_php_version(ctx: &Ctx) -> Option<Value> {
    let version = rf_theme::util::PHP_VERSION;
    let key = format!("php_check_{}", md5(version));
    let mut response = rf_core::options::get_site_transient(ctx, &key);
    if response == Value::Bool(false) {
        let url = rf_core::util::add_query_arg(&[("php_version", Some(version))], "https://api.wordpress.org/core/serve-happy/1.0/");
        let r = rf_core::http_api::wp_remote_get(ctx, &url, Default::default()).ok()?;
        if r.code != 200 {
            return None;
        }
        let v: Value = serde_json::from_slice(&r.body).ok()?;
        if !v.is_object() && !v.is_array() {
            return None;
        }
        let _ = rf_core::options::set_site_transient(ctx, &key, v.clone(), 7 * 86_400);
        response = v;
    }
    if !response.is_object() {
        response = json!({});
    }
    if response.get("is_acceptable").is_some_and(rf_core::php::truthy) {
        response["is_acceptable"] = json!(rf_core::php::truthy(&apply_filters(ctx, "wp_is_php_version_acceptable", json!(true), &[json!(version)])));
    }
    response["is_lower_than_future_minimum"] = json!(false);
    if vc(version, "8.0", "<") {
        response["is_lower_than_future_minimum"] = json!(true);
        response["is_acceptable"] = json!(false);
    }
    Some(response)
}

/// `WP_Site_Health::get_test_php_version()`.
pub fn get_test_php_version(ctx: &Ctx) -> Value {
    let v = rf_theme::util::PHP_VERSION;
    let response = wp_check_php_version(ctx);
    let mut r = json!({
        "label": sprintf(&__(ctx, "Your site is running PHP %s"), &[v]),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&__(ctx, "PHP is one of the programming languages used to build WordPress. Newer versions of PHP receive regular security updates and may increase your site&#8217;s performance.")),
        "actions": format!(
            "<p><a href=\"{}\" target=\"_blank\">{}<span class=\"screen-reader-text\"> {}</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a></p>",
            esc_url(ctx, &crate::plugin_api::wp_get_update_php_url(ctx)),
            __(ctx, "Learn more about updating PHP"),
            __(ctx, "(opens in a new tab)")
        ),
        "test": "php_version",
    });
    let Some(response) = response else {
        set(&mut r, "label", sprintf(&__(ctx, "Unable to determine the status of the current PHP version (%s)"), &[v]));
        set(&mut r, "status", "recommended");
        let d = format!(
            "<p><em>{}</em></p>{}",
            sprintf(&__(ctx, "Unable to access the WordPress.org API for <a href=\"%s\">Serve Happy</a>."), &["https://codex.wordpress.org/WordPress.org_API#Serve_Happy"]),
            vs(&r["description"])
        );
        set(&mut r, "description", d);
        return r;
    };
    let recommended = response.get("recommended_version").map(vs).unwrap_or_default();
    append(&mut r, "description", &p(&sprintf(&__(ctx, "The minimum recommended version of PHP is %s."), &[&recommended])));
    if vc(v, &recommended, ">=") {
        set(&mut r, "label", sprintf(&__(ctx, "Your site is running a recommended version of PHP (%s)"), &[v]));
        set(&mut r, "status", "good");
        return r;
    }
    let flag = |k: &str| response.get(k).is_some_and(rf_core::php::truthy);
    if flag("is_supported") {
        set(&mut r, "label", sprintf(&__(ctx, "Your site is running on an older version of PHP (%s)"), &[v]));
        set(&mut r, "status", "recommended");
        return r;
    }
    if flag("is_secure") && flag("is_lower_than_future_minimum") {
        set(&mut r, "label", sprintf(&__(ctx, "Your site is running on an outdated version of PHP (%s), which soon will not be supported by WordPress."), &[v]));
        set(&mut r, "status", "critical");
        r["badge"]["label"] = json!(__(ctx, "Requirements"));
        return r;
    }
    if flag("is_secure") {
        set(&mut r, "label", sprintf(&__(ctx, "Your site is running on an older version of PHP (%s), which should be updated"), &[v]));
        set(&mut r, "status", "recommended");
        return r;
    }
    let message = if flag("is_lower_than_future_minimum") {
        sprintf(&__(ctx, "Your site is running on an outdated version of PHP (%s), which does not receive security updates and soon will not be supported by WordPress."), &[v])
    } else {
        sprintf(&__(ctx, "Your site is running on an outdated version of PHP (%s), which does not receive security updates. It should be updated."), &[v])
    };
    set(&mut r, "label", message);
    set(&mut r, "status", "critical");
    r["badge"]["label"] = json!(__(ctx, "Security"));
    r
}

/// `WP_Site_Health::get_test_php_extensions()`.
pub fn get_test_php_extensions(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Required and recommended modules are installed"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "PHP modules perform most of the tasks on the server that make your site run. Any changes to these must be made by your server administrator."),
            sprintf(
                &__(ctx, "The WordPress Hosting Team maintains a list of those modules, both recommended and required, in <a href=\"%1$s\" %2$s>the team handbook%3$s</a>."),
                &[
                    &esc_url(ctx, &__(ctx, "https://make.wordpress.org/hosting/handbook/handbook/server-environment/#php-extensions")),
                    "target=\"_blank\"",
                    &format!("<span class=\"screen-reader-text\"> {}</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span>", __(ctx, "(opens in a new tab)")),
                ]
            )
        ),
        "actions": "",
        "test": "php_extensions",
    });
    let modules = json!({
        "curl": {"function": "curl_version", "required": false},
        "dom": {"class": "DOMNode", "required": false},
        "exif": {"function": "exif_read_data", "required": false},
        "fileinfo": {"function": "finfo_file", "required": false},
        "hash": {"function": "hash", "required": true},
        "imagick": {"extension": "imagick", "required": false},
        "json": {"function": "json_last_error", "required": true},
        "mbstring": {"function": "mb_check_encoding", "required": false},
        "mysqli": {"function": "mysqli_connect", "required": false},
        "libsodium": {"constant": "SODIUM_LIBRARY_VERSION", "required": false, "php_bundled_version": "7.2.0"},
        "openssl": {"function": "openssl_encrypt", "required": false},
        "pcre": {"function": "preg_match", "required": false},
        "mod_xml": {"extension": "libxml", "required": false},
        "zip": {"class": "ZipArchive", "required": false},
        "filter": {"function": "filter_list", "required": false},
        "gd": {"extension": "gd", "required": false, "fallback_for": "imagick"},
        "iconv": {"function": "iconv", "required": false},
        "intl": {"extension": "intl", "required": false},
        "mcrypt": {"extension": "mcrypt", "required": false, "fallback_for": "libsodium"},
        "simplexml": {"extension": "simplexml", "required": false, "fallback_for": "mod_xml"},
        "xmlreader": {"extension": "xmlreader", "required": false, "fallback_for": "mod_xml"},
        "zlib": {"extension": "zlib", "required": false, "fallback_for": "zip"},
    });
    let modules = apply_filters(ctx, "site_status_test_php_modules", modules, &[]);
    let mut failures: Vec<(String, String)> = Vec::new();
    for (library, module) in modules.as_object().cloned().unwrap_or_default() {
        let get = |k: &str| module.get(k).filter(|v| !v.is_null()).map(vs).filter(|s| !s.is_empty());
        let mut required = module.get("required").is_some_and(rf_core::php::truthy);
        if let Some(fb) = get("fallback_for") {
            if failures.iter().any(|(k, _)| *k == fb) {
                required = true;
            } else {
                continue;
            }
        }
        let (ext, func, cons, class) = (get("extension"), get("function"), get("constant"), get("class"));
        let available = if ext.is_none() && func.is_none() && cons.is_none() && class.is_none() {
            false
        } else {
            ext.as_deref().is_none_or(php_env::extension_loaded)
                && func.as_deref().is_none_or(php_env::function_exists)
                && cons.as_deref().is_none_or(php_env::constant_defined)
                && class.as_deref().is_none_or(php_env::class_exists)
        };
        let bundled_ok = get("php_bundled_version").is_some_and(|b| !vc(rf_theme::util::PHP_VERSION, &b, "<"));
        if !available && !bundled_ok {
            let (class, sr, message) = if required {
                set(&mut r, "status", "critical");
                ("error", __(ctx, "Error"), sprintf(&__(ctx, "The required module, %s, is not installed, or has been disabled."), &[&library]))
            } else {
                ("warning", __(ctx, "Warning"), sprintf(&__(ctx, "The optional module, %s, is not installed, or has been disabled."), &[&library]))
            };
            if !required && r["status"] == "good" {
                set(&mut r, "status", "recommended");
            }
            failures.retain(|(k, _)| *k != library);
            failures.push((library.clone(), format!("<span class='dashicons {class}' aria-hidden='true'></span><span class='screen-reader-text'>{sr}</span> {message}")));
        }
    }
    if r["status"] != "good" {
        if r["status"] == "recommended" {
            set(&mut r, "label", __(ctx, "One or more recommended modules are missing"));
        }
        if r["status"] == "critical" {
            set(&mut r, "label", __(ctx, "One or more required modules are missing"));
        }
        let mut out = String::from("<ul>");
        for (_, f) in &failures {
            out.push_str(&format!("<li>{f}</li>"));
        }
        out.push_str("</ul>");
        append(&mut r, "description", &out);
    }
    r
}

/// `WP_Site_Health::get_test_php_default_timezone()` (always UTC here).
pub fn get_test_php_default_timezone(ctx: &Ctx) -> Value {
    json!({
        "label": __(ctx, "PHP default timezone is valid"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&__(ctx, "PHP default timezone was configured by WordPress on loading. This is necessary for correct calculations of dates and times.")),
        "actions": "",
        "test": "php_default_timezone",
    })
}

/// `WP_Site_Health::get_test_php_sessions()` (no PHP sessions exist).
pub fn get_test_php_sessions(ctx: &Ctx) -> Value {
    json!({
        "label": __(ctx, "No PHP sessions detected"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&sprintf(
            &__(ctx, "PHP sessions created by a %1$s function call may interfere with REST API and loopback requests. An active session should be closed by %2$s before making any HTTP requests."),
            &["<code>session_start()</code>", "<code>session_write_close()</code>"]
        )),
        "test": "php_sessions",
    })
}

fn prepare_sql_data(ctx: &Ctx) -> String {
    if let Some(v) = instance(ctx).borrow().mysql_server_version.clone() {
        return v;
    }
    let version = ctx.db().get_var("SELECT VERSION()", ()).ok().flatten().unwrap_or_default();
    let mariadb = version.to_lowercase().contains("mariadb");
    let inst = instance(ctx);
    let mut i = inst.borrow_mut();
    i.mysql_server_version = Some(version.clone());
    i.is_mariadb = mariadb;
    version
}

/// `WP_Site_Health::get_test_sql_server()`.
pub fn get_test_sql_server(ctx: &Ctx) -> Value {
    let version = prepare_sql_data(ctx);
    let mariadb = instance(ctx).borrow().is_mariadb;
    let recommended = if mariadb { "10.6" } else { "8.0" };
    let required = "5.5.5";
    let acceptable = vc(required, &version, "<=");
    let is_recommended = vc(recommended, &version, "<=");
    let mut r = json!({
        "label": __(ctx, "SQL server is up to date"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&__(ctx, "The SQL server is a required piece of software for the database WordPress uses to store all your site&#8217;s content and settings.")),
        "actions": external_action(ctx, &__(ctx, "https://wordpress.org/about/requirements/"), "Learn more about what WordPress requires to run."),
        "test": "sql_server",
    });
    let db_name = if mariadb { "MariaDB" } else { "MySQL" };
    if !is_recommended {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "Outdated SQL server"));
        append(
            &mut r,
            "description",
            &p(&sprintf(
                &__(ctx, "For optimal performance and security reasons, you should consider running %1$s version %2$s or higher. Contact your web hosting company to correct this."),
                &[db_name, recommended],
            )),
        );
    }
    if !acceptable {
        set(&mut r, "status", "critical");
        set(&mut r, "label", __(ctx, "Severely outdated SQL server"));
        r["badge"]["label"] = json!(__(ctx, "Security"));
        append(
            &mut r,
            "description",
            &p(&sprintf(&__(ctx, "WordPress requires %1$s version %2$s or higher. Contact your web hosting company to correct this."), &[db_name, required])),
        );
    }
    if std::path::Path::new(&format!("{}/db.php", crate::plugin_api::content_dir(ctx))).exists() {
        let text = sprintf(&__(ctx, "You are using a %1$s drop-in which might mean that a %2$s database is not being used."), &["<code>wp-content/db.php</code>", db_name]);
        append(&mut r, "description", &p(&rf_formatting::kses::wp_kses(ctx, &text, rf_formatting::kses::AllowedHtml::Html(&json!({"code": true})), &[])));
    }
    r
}

/// `WP_Site_Health::get_test_is_in_debug_mode()`.
pub fn get_test_is_in_debug_mode(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Your site is not set to output debug information"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&__(ctx, "Debug mode is often enabled to gather more details about an error or site failure, but may contain sensitive information which should not be available on a publicly available website.")),
        "actions": external_action(ctx, &__(ctx, "https://developer.wordpress.org/advanced-administration/debug/debug-wordpress/"), "Learn more about debugging in WordPress."),
        "test": "is_in_debug_mode",
    });
    if ctx.constant_bool("WP_DEBUG", false) {
        if ctx.constant_bool("WP_DEBUG_LOG", false) {
            set(&mut r, "label", __(ctx, "Your site is set to log errors to a potentially public file"));
            let abspath = ctx.cfg().web_root.to_string_lossy().trim_end_matches('/').to_string() + "/";
            let error_log = php_env::ini_get("error_log").unwrap_or("");
            set(&mut r, "status", if error_log.starts_with(&abspath) { "critical" } else { "recommended" });
            append(
                &mut r,
                "description",
                &p(&sprintf(
                    &__(ctx, "The value, %s, has been added to this website&#8217;s configuration file. This means any errors on the site will be written to a file which is potentially available to all users."),
                    &["<code>WP_DEBUG_LOG</code>"],
                )),
            );
        }
        if ctx.constant_bool("WP_DEBUG_DISPLAY", true) {
            set(&mut r, "label", __(ctx, "Your site is set to display errors to site visitors"));
            set(&mut r, "status", if is_development_environment(ctx) { "recommended" } else { "critical" });
            append(
                &mut r,
                "description",
                &p(&sprintf(
                    &__(ctx, "The value, %1$s, has either been enabled by %2$s or added to your configuration file. This will make errors display on the front end of your site."),
                    &["<code>WP_DEBUG_DISPLAY</code>", "<code>WP_DEBUG</code>"],
                )),
            );
        }
    }
    r
}

/// `WP_Site_Health::get_test_ssl_support()` (`wp_http_supports( array( 'ssl' ) )` holds).
pub fn get_test_ssl_support(ctx: &Ctx) -> Value {
    json!({
        "label": __(ctx, "Your site can communicate securely with other services"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&__(ctx, "Securely communicating between servers are needed for transactions such as fetching files, conducting sales on store sites, and much more.")),
        "actions": "",
        "test": "ssl_support",
    })
}

/// `WP_Site_Health::get_test_scheduled_events()`.
pub fn get_test_scheduled_events(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Scheduled events are running"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&__(ctx, "Scheduled events are what periodically looks for updates to plugins, themes and WordPress itself. It is also what makes sure scheduled posts are published on time. It may also be used by various plugins to make sure that planned actions are executed.")),
        "actions": "",
        "test": "scheduled_events",
    });
    let disabled = ctx.constant_bool("DISABLE_WP_CRON", false);
    let (late, missed) = if disabled { (-15 * 60, -3600) } else { (0, -5 * 60) };
    let crons: Vec<(String, i64)> = rf_core::cron::_get_cron_array(ctx)
        .unwrap_or_default()
        .iter()
        .filter_map(|(ts, hooks)| ts.parse::<i64>().ok().map(|t| (t, hooks)))
        .flat_map(|(t, hooks)| hooks.as_object().into_iter().flat_map(move |h| h.iter().flat_map(move |(hook, sigs)| sigs.as_object().into_iter().flat_map(move |s| s.keys().map(move |_| (hook.clone(), t))))))
        .collect();
    let now = ctx.time();
    if crons.is_empty() {
        set(&mut r, "status", "critical");
        set(&mut r, "label", __(ctx, "It was not possible to check your scheduled events"));
        set(
            &mut r,
            "description",
            p(&sprintf(&__(ctx, "While trying to test your site&#8217;s scheduled events, the following error was returned: %s"), &[&__(ctx, "No scheduled events exist on this site.")])),
        );
    } else if let Some((hook, _)) = crons.iter().find(|(_, t)| t - now < missed) {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "A scheduled event has failed"));
        set(
            &mut r,
            "description",
            p(&sprintf(&__(ctx, "The scheduled event, %s, failed to run. Your site still works, but this may indicate that scheduling posts or automated updates may not work as intended."), &[hook])),
        );
    } else if let Some((hook, _)) = crons.iter().find(|(_, t)| t - now >= missed && t - now < late) {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "A scheduled event is late"));
        set(
            &mut r,
            "description",
            p(&sprintf(&__(ctx, "The scheduled event, %s, is late to run. Your site still works, but this may indicate that scheduling posts or automated updates may not work as intended."), &[hook])),
        );
    }
    r
}

/// `detect_plugin_theme_auto_update_issues()`: `(status, message)`.
fn detect_plugin_theme_auto_update_issues(ctx: &Ctx) -> (&'static str, String) {
    let mock_plugin = json!({
        "id": "w.org/plugins/a-fake-plugin", "slug": "a-fake-plugin", "plugin": "a-fake-plugin/a-fake-plugin.php", "new_version": "9.9",
        "url": "https://wordpress.org/plugins/a-fake-plugin/", "package": "https://downloads.wordpress.org/plugin/a-fake-plugin.9.9.zip",
        "icons": {"2x": "https://ps.w.org/a-fake-plugin/assets/icon-256x256.png", "1x": "https://ps.w.org/a-fake-plugin/assets/icon-128x128.png"},
        "banners": {"2x": "https://ps.w.org/a-fake-plugin/assets/banner-1544x500.png", "1x": "https://ps.w.org/a-fake-plugin/assets/banner-772x250.png"},
        "banners_rtl": [], "tested": "5.5.0", "requires_php": "5.6.20", "compatibility": {},
    });
    let mock_theme = json!({
        "theme": "a-fake-theme", "new_version": "9.9", "url": "https://wordpress.org/themes/a-fake-theme/",
        "package": "https://downloads.wordpress.org/theme/a-fake-theme.9.9.zip", "requires": "5.0.0", "requires_php": "5.6.20",
    });
    let forced = |ty: &str, item: Value| rf_core::php::truthy(&crate::themes_screen::wp_is_auto_update_forced_for_item(ctx, ty, json!(true), item));
    let test_plugins = forced("plugin", mock_plugin);
    let test_themes = forced("theme", mock_theme);
    let ui_plugins = crate::plugins_screen::wp_is_auto_update_enabled_for_type(ctx, "plugin");
    let ui_themes = crate::plugins_screen::wp_is_auto_update_enabled_for_type(ctx, "theme");
    let plugin_filter = rf_core::hooks::has_filter(ctx, "auto_update_plugin");
    let theme_filter = rf_core::hooks::has_filter(ctx, "auto_update_theme");
    if (!test_plugins && ui_plugins) || (!test_themes && ui_themes) {
        return (
            "critical",
            __(ctx, "Auto-updates for plugins and/or themes appear to be disabled, but settings are still set to be displayed. This could cause auto-updates to not work as expected."),
        );
    }
    if (!test_plugins && plugin_filter) && (!test_themes && theme_filter) {
        return ("recommended", __(ctx, "Auto-updates for plugins and themes appear to be disabled. This will prevent your site from receiving new versions automatically when available."));
    } else if !test_plugins && plugin_filter {
        return ("recommended", __(ctx, "Auto-updates for plugins appear to be disabled. This will prevent your site from receiving new versions automatically when available."));
    } else if !test_themes && theme_filter {
        return ("recommended", __(ctx, "Auto-updates for themes appear to be disabled. This will prevent your site from receiving new versions automatically when available."));
    }
    ("good", __(ctx, "There appear to be no issues with plugin and theme auto-updates."))
}

/// `WP_Site_Health::get_test_plugin_theme_auto_updates()`.
pub fn get_test_plugin_theme_auto_updates(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Plugin and theme auto-updates appear to be configured correctly"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&__(ctx, "Plugin and theme auto-updates ensure that the latest versions are always installed.")),
        "actions": "",
        "test": "plugin_theme_auto_updates",
    });
    let (status, message) = detect_plugin_theme_auto_update_issues(ctx);
    set(&mut r, "status", status);
    if status != "good" {
        set(&mut r, "label", __(ctx, "Your site may have problems auto-updating plugins and themes"));
        append(&mut r, "description", &p(&message));
    }
    r
}

/// `WP_Site_Health::get_test_available_updates_disk_space()`.
pub fn get_test_available_updates_disk_space(ctx: &Ctx) -> Value {
    let space = php_env::disk_free_space(&crate::plugin_api::content_dir(ctx));
    let mut r = json!({
        "label": __(ctx, "Disk space available to safely perform updates"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&sprintf(&__(ctx, "%s available disk space was detected, update routines can be performed safely."), &[&space.and_then(|s| size_format(ctx, s, 0)).unwrap_or_default()])),
        "actions": "",
        "test": "available_updates_disk_space",
    });
    match space {
        None => {
            set(&mut r, "description", __(ctx, "Could not determine available disk space for updates."));
            set(&mut r, "status", "recommended");
        }
        Some(s) if s < 20.0 * MB_IN_BYTES => {
            set(
                &mut r,
                "description",
                sprintf(&__(ctx, "Available disk space is critically low, less than %s available. Proceed with caution, updates may fail."), &[&size_format(ctx, 20.0 * MB_IN_BYTES, 0).unwrap_or_default()]),
            );
            set(&mut r, "status", "critical");
        }
        Some(s) if s < 100.0 * MB_IN_BYTES => {
            set(&mut r, "description", sprintf(&__(ctx, "Available disk space is low, less than %s available."), &[&size_format(ctx, 100.0 * MB_IN_BYTES, 0).unwrap_or_default()]));
            set(&mut r, "status", "recommended");
        }
        _ => {}
    }
    r
}

/// `WP_Site_Health::get_test_insecure_registration()`.
pub fn get_test_insecure_registration(ctx: &Ctx) -> Value {
    let can_register = rf_core::php::truthy(&rf_core::options::get_option(ctx, "users_can_register"));
    let role = vs(&rf_core::options::get_option(ctx, "default_role"));
    let mut r = json!({
        "label": __(ctx, "Open Registration with privileged default role"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&__(ctx, "The combination of open registration setting and the default user role may lead to security issues.")),
        "actions": "",
        "test": "insecure_registration",
    });
    if can_register && (role == "editor" || role == "administrator") {
        set(&mut r, "description", __(ctx, "Registration is open to anyone, and the default role is set to a privileged role."));
        set(&mut r, "status", "critical");
        set(&mut r, "actions", format!("<p><a href=\"{}\">{}</a></p>", esc_url(ctx, &admin_url(ctx, "options-general.php")), __(ctx, "Change these settings")));
    }
    r
}

/// `WP_Site_Health::get_test_update_temp_backup_writable()` (direct filesystem).
pub fn get_test_update_temp_backup_writable(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Plugin and theme temporary backup directory is writable"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&sprintf(&__(ctx, "The %s directory used to improve the stability of plugin and theme updates is writable."), &["<code>wp-content/upgrade-temp-backup</code>"])),
        "actions": "",
        "test": "update_temp_backup_writable",
    });
    let wc = crate::plugin_api::content_dir(ctx);
    let is_dir = |p: &str| std::path::Path::new(p).is_dir();
    let w = |p: &str| php_env::is_writable(p);
    let (up, bk, pl, th) = (format!("{wc}/upgrade"), format!("{wc}/upgrade-temp-backup"), format!("{wc}/upgrade-temp-backup/plugins"), format!("{wc}/upgrade-temp-backup/themes"));
    let fail = |r: &mut Value, label: &str, desc: String| {
        set(r, "status", "critical");
        set(r, "label", __(ctx, label));
        set(r, "description", desc);
    };
    if is_dir(&pl) && !w(&pl) && is_dir(&th) && !w(&th) {
        fail(
            &mut r,
            "Plugin and theme temporary backup directories exist but are not writable",
            p(&sprintf(
                &__(ctx, "The %1$s and %2$s directories exist but are not writable. These directories are used to improve the stability of plugin updates. Please make sure the server has write permissions to these directories."),
                &["<code>wp-content/upgrade-temp-backup/plugins</code>", "<code>wp-content/upgrade-temp-backup/themes</code>"],
            )),
        );
    } else if is_dir(&pl) && !w(&pl) {
        fail(
            &mut r,
            "Plugin temporary backup directory exists but is not writable",
            p(&sprintf(
                &__(ctx, "The %s directory exists but is not writable. This directory is used to improve the stability of plugin updates. Please make sure the server has write permissions to this directory."),
                &["<code>wp-content/upgrade-temp-backup/plugins</code>"],
            )),
        );
    } else if is_dir(&th) && !w(&th) {
        fail(
            &mut r,
            "Theme temporary backup directory exists but is not writable",
            p(&sprintf(
                &__(ctx, "The %s directory exists but is not writable. This directory is used to improve the stability of theme updates. Please make sure the server has write permissions to this directory."),
                &["<code>wp-content/upgrade-temp-backup/themes</code>"],
            )),
        );
    } else if (!is_dir(&pl) || !is_dir(&th)) && is_dir(&bk) && !w(&bk) {
        fail(
            &mut r,
            "The temporary backup directory exists but is not writable",
            p(&sprintf(
                &__(ctx, "The %s directory exists but is not writable. This directory is used to improve the stability of plugin and theme updates. Please make sure the server has write permissions to this directory."),
                &["<code>wp-content/upgrade-temp-backup</code>"],
            )),
        );
    } else if !is_dir(&bk) && is_dir(&up) && !w(&up) {
        fail(
            &mut r,
            "The upgrade directory exists but is not writable",
            p(&sprintf(
                &__(ctx, "The %s directory exists but is not writable. This directory is used for plugin and theme updates. Please make sure the server has write permissions to this directory."),
                &["<code>wp-content/upgrade</code>"],
            )),
        );
    } else if !is_dir(&up) && !w(&wc) {
        fail(
            &mut r,
            "The upgrade directory cannot be created",
            p(&sprintf(
                &__(ctx, "The %1$s directory does not exist, and the server does not have write permissions in %2$s to create it. This directory is used for plugin and theme updates. Please make sure the server has write permissions in %2$s."),
                &["<code>wp-content/upgrade</code>", "<code>wp-content</code>"],
            )),
        );
    }
    r
}

/// `WP_Site_Health::get_test_http_requests()`.
pub fn get_test_http_requests(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "HTTP requests seem to be working as expected"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&__(ctx, "It is possible for site maintainers to block all, or some, communication to other sites and services. If set up incorrectly, this may prevent plugins and themes from working as intended.")),
        "actions": "",
        "test": "http_requests",
    });
    let blocked = ctx.constant_bool("WP_HTTP_BLOCK_EXTERNAL", false);
    let hosts: Vec<String> = ctx.constant("WP_ACCESSIBLE_HOSTS").map(|v| vs(&v).split(',').map(str::to_string).collect()).unwrap_or_default();
    if blocked && hosts.is_empty() {
        set(&mut r, "status", "critical");
        set(&mut r, "label", __(ctx, "HTTP requests are blocked"));
        append(&mut r, "description", &p(&sprintf(&__(ctx, "HTTP requests have been blocked by the %s constant, with no allowed hosts."), &["<code>WP_HTTP_BLOCK_EXTERNAL</code>"])));
    }
    if blocked && !hosts.is_empty() {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "HTTP requests are partially blocked"));
        append(
            &mut r,
            "description",
            &p(&sprintf(&__(ctx, "HTTP requests have been blocked by the %1$s constant, with some allowed hosts: %2$s."), &["<code>WP_HTTP_BLOCK_EXTERNAL</code>", &hosts.join(",")])),
        );
    }
    r
}

/// `WP_Site_Health::get_test_rest_availability()` (a loopback request, as in PHP).
pub fn get_test_rest_availability(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "The REST API is available"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&__(ctx, "The REST API is one way that WordPress and other applications communicate with the server. For example, the block editor screen relies on the REST API to display and save your posts and pages.")),
        "actions": "",
        "test": "rest_availability",
    });
    let url = rf_core::util::add_query_arg(&[("context", Some("edit"))], &rf_core::links::rest_url(ctx, "wp/v2/types/post"));
    let sslverify = rf_core::php::truthy(&apply_filters(ctx, "https_local_ssl_verify", json!(false), &[json!(url)]));
    let args = rf_core::http_api::HttpArgs {
        timeout: Some(10.0),
        headers: vec![("Cache-Control".into(), "no-cache".into()), ("X-WP-Nonce".into(), create_nonce(ctx, "wp_rest"))],
        cookies: ctx.req.cookies.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        sslverify,
        ..Default::default()
    };
    match rf_core::http_api::wp_remote_get(ctx, &url, args) {
        Err(e) => {
            set(&mut r, "status", "critical");
            set(&mut r, "label", __(ctx, "The REST API encountered an error"));
            append(
                &mut r,
                "description",
                &format!(
                    "<p>{}</p><p>{}<br>{}</p>",
                    __(ctx, "When testing the REST API, an error was encountered:"),
                    sprintf(&__(ctx, "REST API Endpoint: %s"), &[&url]),
                    sprintf(&__(ctx, "REST API Response: (%1$s) %2$s"), &[e.get_error_code(), e.get_error_message()])
                ),
            );
        }
        Ok(resp) if resp.code != 200 => {
            set(&mut r, "status", "recommended");
            set(&mut r, "label", __(ctx, "The REST API encountered an unexpected result"));
            append(
                &mut r,
                "description",
                &format!(
                    "<p>{}</p><p>{}<br>{}</p>",
                    __(ctx, "When testing the REST API, an unexpected result was returned:"),
                    sprintf(&__(ctx, "REST API Endpoint: %s"), &[&url]),
                    sprintf(&__(ctx, "REST API Response: (%1$s) %2$s"), &[&resp.code.to_string(), &resp.message])
                ),
            );
        }
        Ok(resp) => {
            let json: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
            if json.get("capabilities").is_none() {
                set(&mut r, "status", "recommended");
                set(&mut r, "label", __(ctx, "The REST API did not behave correctly"));
                append(&mut r, "description", &p(&sprintf(&__(ctx, "The REST API did not process the %s query parameter correctly."), &["<code>context</code>"])));
            }
        }
    }
    r
}

/// `WP_Site_Health::get_test_file_uploads()`.
pub fn get_test_file_uploads(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Files can be uploaded"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&sprintf(&__(ctx, "The %1$s directive in %2$s determines if uploading files is allowed on your site."), &["<code>file_uploads</code>", "<code>php.ini</code>"])),
        "actions": "",
        "test": "file_uploads",
    });
    if php_env::ini_get("file_uploads").is_none_or(|v| v.is_empty() || v == "0") {
        set(&mut r, "status", "critical");
        append(&mut r, "description", &p(&sprintf(&__(ctx, "%1$s is set to %2$s. You won't be able to upload files on your site."), &["<code>file_uploads</code>", "<code>0</code>"])));
        return r;
    }
    let post_max = rf_media::upload::wp_convert_hr_to_bytes(php_env::ini_get("post_max_size").unwrap_or(""));
    let upload_max = rf_media::upload::wp_convert_hr_to_bytes(php_env::ini_get("upload_max_filesize").unwrap_or(""));
    if post_max < upload_max {
        set(&mut r, "label", sprintf(&__(ctx, "The \"%1$s\" value is smaller than \"%2$s\""), &["post_max_size", "upload_max_filesize"]));
        set(&mut r, "status", "recommended");
        let d = if post_max == 0 {
            sprintf(
                &__(ctx, "The setting for %1$s is currently configured as 0, this could cause some problems when trying to upload files through plugin or theme features that rely on various upload methods. It is recommended to configure this setting to a fixed value, ideally matching the value of %2$s, as some upload methods read the value 0 as either unlimited, or disabled."),
                &["<code>post_max_size</code>", "<code>upload_max_filesize</code>"],
            )
        } else {
            sprintf(&__(ctx, "The setting for %1$s is smaller than %2$s, this could cause some problems when trying to upload files."), &["<code>post_max_size</code>", "<code>upload_max_filesize</code>"])
        };
        set(&mut r, "description", p(&d));
    }
    r
}

/// The `alloptions` sizes: `(count, bytes)` and the serialized length.
fn alloptions_stats(ctx: &Ctx) -> (usize, usize, usize) {
    let all = rf_core::options::wp_load_alloptions(ctx).unwrap_or_default();
    let mut total = 0usize;
    for v in all.values() {
        total += match v {
            Value::Array(_) | Value::Object(_) => rf_core::php::maybe_serialize(v).len(),
            other => vs(other).len(),
        };
    }
    let serialized = rf_core::php::serialize(&Value::Object(all.clone())).len();
    (all.len(), total, serialized)
}

/// `WP_Site_Health::get_test_autoloaded_options()`.
pub fn get_test_autoloaded_options(ctx: &Ctx) -> Value {
    let (count, size, _) = alloptions_stats(ctx);
    let base = __(ctx, "Autoloaded options are configuration settings for plugins and themes that are automatically loaded with every page load in WordPress. Having too many autoloaded options can slow down your site.");
    let size_s = size_format(ctx, size as f64, 0).unwrap_or_default();
    let mut r = json!({
        "label": __(ctx, "Autoloaded options are acceptable"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": sprintf(
            &format!("<p>{} {}</p>", esc_html(ctx, &base), __(ctx, "Your site has %1$s autoloaded options (size: %2$s) in the options table, which is acceptable.")),
            &[&count.to_string(), &size_s]
        ),
        "actions": "",
        "test": "autoloaded_options",
    });
    let limit = rf_core::php::value_intval(&apply_filters(ctx, "site_status_autoloaded_options_size_limit", json!(800000), &[]));
    if (size as i64) < limit {
        return r;
    }
    set(&mut r, "status", "critical");
    set(&mut r, "label", __(ctx, "Autoloaded options could affect performance"));
    let d = sprintf(
        &format!(
            "<p>{} {}</p>",
            esc_html(ctx, &base),
            __(ctx, "Your site has %1$s autoloaded options (size: %2$s) in the options table, which could cause your site to be slow. You can review the options being autoloaded in your database and remove any options that are no longer needed by your site.")
        ),
        &[&count.to_string(), &size_s],
    );
    set(&mut r, "description", apply_filters(ctx, "site_status_autoloaded_options_limit_description", json!(d), &[]));
    let a = format!(
        "<p><a target=\"_blank\" href=\"{}\">{}</a></p>",
        esc_url(ctx, &__(ctx, "https://developer.wordpress.org/advanced-administration/performance/optimization/#autoloaded-options")),
        __(ctx, "More info about optimizing autoloaded options")
    );
    set(&mut r, "actions", apply_filters(ctx, "site_status_autoloaded_options_action_to_perform", json!(a), &[]));
    r
}

/// `WP_Site_Health::get_test_search_engine_visibility()`.
pub fn get_test_search_engine_visibility(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Search engine indexing is enabled."),
        "status": "good",
        "badge": badge(ctx, "Privacy"),
        "description": p(&__(ctx, "Search engines can crawl and index your site. No action needed.")),
        "actions": format!("<p><a href=\"{}\">{}</a></p>", esc_url(ctx, &admin_url(ctx, "options-reading.php#blog_public")), __(ctx, "Review your visibility settings")),
        "test": "search_engine_visibility",
    });
    if !rf_core::php::truthy(&rf_core::options::get_option(ctx, "blog_public")) {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "Search engines are discouraged from indexing this site."));
        r["badge"]["color"] = json!("blue");
        set(&mut r, "description", p(&__(ctx, "Your site is hidden from search engines. Consider enabling indexing if this is a public site.")));
    }
    r
}

/// `WP_Site_Health::get_test_opcode_cache()`.
pub fn get_test_opcode_cache(ctx: &Ctx) -> Value {
    let enabled = php_env::opcache_enabled() == Some(true);
    let mut r = json!({
        "label": __(ctx, "Opcode cache is enabled"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&__(ctx, "Opcode cache improves PHP performance by storing precompiled script bytecode in memory, reducing the need for PHP to load and parse scripts on each request.")),
        "actions": external_action(ctx, "https://www.php.net/manual/en/book.opcache.php", "Learn more about OPcache."),
        "test": "opcode_cache",
    });
    if !enabled {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", __(ctx, "Opcode cache is not enabled"));
        append(&mut r, "description", &p(&__(ctx, "Enabling this cache can significantly improve the performance of your site.")));
    }
    r
}

fn should_suggest_persistent_object_cache(ctx: &Ctx) -> bool {
    let short = apply_filters(ctx, "site_status_should_suggest_persistent_object_cache", Value::Null, &[]);
    if let Value::Bool(b) = short {
        return b;
    }
    let thresholds = apply_filters(
        ctx,
        "site_status_persistent_object_cache_thresholds",
        json!({"alloptions_count": 500, "alloptions_bytes": 100000, "comments_count": 1000, "options_count": 1000, "posts_count": 1000, "terms_count": 1000, "users_count": 1000}),
        &[],
    );
    let th = |k: &str| thresholds.get(k).map(rf_core::php::value_intval).unwrap_or(0);
    let (count, _, serialized) = alloptions_stats(ctx);
    if th("alloptions_count") < count as i64 {
        return true;
    }
    if th("alloptions_bytes") < serialized as i64 {
        return true;
    }
    let prefix = ctx.cfg().table_prefix.clone();
    let db_name = ctx.cfg().db_name.clone();
    let tables = ["comments", "options", "posts", "terms", "users"];
    let names: Vec<String> = tables.iter().map(|t| format!("{prefix}{t}")).collect();
    let sql = format!(
        "SELECT TABLE_NAME, TABLE_ROWS FROM information_schema.TABLES WHERE TABLE_SCHEMA = '{}' AND TABLE_NAME IN ('{}') GROUP BY TABLE_NAME",
        db_name.replace('\'', "''"),
        names.join("','")
    );
    let rows = ctx.db().get_results(&sql, ()).unwrap_or_default();
    tables
        .iter()
        .zip(names.iter())
        .any(|(t, n)| rows.iter().find(|r| r.s("TABLE_NAME") == n).is_some_and(|r| th(&format!("{t}_count")) <= r.s("TABLE_ROWS").parse::<i64>().unwrap_or(0)))
}

/// `WP_Site_Health::get_test_persistent_object_cache()`.
pub fn get_test_persistent_object_cache(ctx: &Ctx) -> Value {
    let action_url = vs(&apply_filters(
        ctx,
        "site_status_persistent_object_cache_url",
        json!(__(ctx, "https://developer.wordpress.org/advanced-administration/performance/optimization/#object-caching")),
        &[],
    ));
    let mut r = json!({
        "test": "persistent_object_cache",
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "label": __(ctx, "A persistent object cache is being used"),
        "description": p(&__(ctx, "A persistent object cache makes your site&#8217;s database more efficient, resulting in faster load times because WordPress can retrieve your site&#8217;s content and settings much more quickly.")),
        "actions": external_action(ctx, &action_url, "Learn more about persistent object caching."),
    });
    if !should_suggest_persistent_object_cache(ctx) {
        set(&mut r, "label", __(ctx, "A persistent object cache is not required"));
        return r;
    }
    let services: Vec<&str> = [("APCu", "apcu"), ("Redis", "redis"), ("Relay", "relay"), ("Memcache", "memcache"), ("Memcached", "memcached")]
        .iter()
        .filter(|(_, e)| php_env::extension_loaded(e))
        .map(|(n, _)| *n)
        .collect();
    let services = apply_filters(ctx, "site_status_available_object_cache_services", json!(services), &[]);
    let list: Vec<String> = services.as_array().map(|a| a.iter().map(vs).collect()).unwrap_or_default();
    let mut notes = __(ctx, "Your hosting provider can tell you if a persistent object cache can be enabled on your site.");
    if !list.is_empty() {
        notes.push(' ');
        notes.push_str(&sprintf(&__(ctx, "Your host appears to support the following object caching services: %s."), &[&list.join(", ")]));
    }
    let notes = vs(&apply_filters(ctx, "site_status_persistent_object_cache_notes", json!(notes), &[services]));
    set(&mut r, "status", "recommended");
    set(&mut r, "label", __(ctx, "You should use a persistent object cache"));
    let allowed = json!({"a": {"href": true}, "code": true, "em": true, "strong": true});
    append(&mut r, "description", &p(&rf_formatting::kses::wp_kses(ctx, &notes, rf_formatting::kses::AllowedHtml::Html(&allowed), &[])));
    r
}

/// `WP_Site_Health::get_tests()`: `(direct, async)` as `(key, test)` entries.
pub fn get_tests(ctx: &Ctx) -> Value {
    let d = |label: &str, test: &str| json!({"label": __(ctx, label), "test": test});
    let mut direct = json!({
        "wordpress_version": d("WordPress Version", "wordpress_version"),
        "plugin_version": d("Plugin Versions", "plugin_version"),
        "theme_version": d("Theme Versions", "theme_version"),
        "php_version": d("PHP Version", "php_version"),
        "php_extensions": d("PHP Extensions", "php_extensions"),
        "php_default_timezone": d("PHP Default Timezone", "php_default_timezone"),
        "php_sessions": d("PHP Sessions", "php_sessions"),
        "sql_server": d("Database Server version", "sql_server"),
        "ssl_support": d("Secure communication", "ssl_support"),
        "scheduled_events": d("Scheduled events", "scheduled_events"),
        "http_requests": d("HTTP Requests", "http_requests"),
        "rest_availability": {"label": __(ctx, "REST API availability"), "test": "rest_availability", "skip_cron": true},
        "debug_enabled": d("Debugging enabled", "is_in_debug_mode"),
        "file_uploads": d("File uploads", "file_uploads"),
        "plugin_theme_auto_updates": d("Plugin and theme auto-updates", "plugin_theme_auto_updates"),
        "update_temp_backup_writable": d("Plugin and theme temporary backup directory access", "update_temp_backup_writable"),
        "available_updates_disk_space": d("Available disk space", "available_updates_disk_space"),
        "autoloaded_options": d("Autoloaded options", "autoloaded_options"),
        "insecure_registration": d("Open Registration with privileged default role", "insecure_registration"),
        "search_engine_visibility": d("Search Engine Visibility", "search_engine_visibility"),
        "opcode_cache": d("Opcode cache", "opcode_cache"),
    });
    let a = |label: &str, path: &str| json!({"label": __(ctx, label), "test": rf_core::links::rest_url(ctx, path), "has_rest": true});
    let mut asynct = json!({
        "dotorg_communication": a("Communication with WordPress.org", "wp-site-health/v1/tests/dotorg-communication"),
        "background_updates": a("Background updates", "wp-site-health/v1/tests/background-updates"),
        "loopback_requests": a("Loopback request", "wp-site-health/v1/tests/loopback-requests"),
        "https_status": a("HTTPS status", "wp-site-health/v1/tests/https-status"),
    });
    if !rf_admin::app_passwords::wp_is_site_protected_by_basic_auth(ctx, "") {
        asynct["authorization_header"] = json!({
            "label": __(ctx, "Authorization header"),
            "test": rf_core::links::rest_url(ctx, "wp-site-health/v1/tests/authorization-header"),
            "has_rest": true,
            "headers": {"Authorization": "Basic dXNlcjpwd2Q="},
            "skip_cron": true,
        });
    }
    if rf_auth::request::wp_get_environment_type(ctx) == "production" {
        asynct["page_cache"] = a("Page cache", "wp-site-health/v1/tests/page-cache");
        direct["persistent_object_cache"] = d("Persistent object cache", "persistent_object_cache");
    }
    let tests = apply_filters(ctx, "site_status_tests", json!({"direct": direct, "async": asynct}), &[]);
    let mut out = json!({"direct": {}, "async": {}});
    if let Some(o) = tests.as_object() {
        for (k, v) in o {
            out[k] = v.clone();
        }
    }
    out
}

/// `WP_Site_Health::get_test_{$test}()` for the tests ported here (direct tests).
pub fn site_health_test(ctx: &Ctx, test: &str) -> Option<Value> {
    Some(match test {
        "wordpress_version" => get_test_wordpress_version(ctx),
        "plugin_version" => get_test_plugin_version(ctx),
        "theme_version" => get_test_theme_version(ctx),
        "php_version" => get_test_php_version(ctx),
        "php_extensions" => get_test_php_extensions(ctx),
        "php_default_timezone" => get_test_php_default_timezone(ctx),
        "php_sessions" => get_test_php_sessions(ctx),
        "sql_server" => get_test_sql_server(ctx),
        "ssl_support" => get_test_ssl_support(ctx),
        "scheduled_events" => get_test_scheduled_events(ctx),
        "http_requests" => get_test_http_requests(ctx),
        "rest_availability" => get_test_rest_availability(ctx),
        "is_in_debug_mode" => get_test_is_in_debug_mode(ctx),
        "file_uploads" => get_test_file_uploads(ctx),
        "plugin_theme_auto_updates" => get_test_plugin_theme_auto_updates(ctx),
        "update_temp_backup_writable" => get_test_update_temp_backup_writable(ctx),
        "available_updates_disk_space" => get_test_available_updates_disk_space(ctx),
        "autoloaded_options" => get_test_autoloaded_options(ctx),
        "insecure_registration" => get_test_insecure_registration(ctx),
        "search_engine_visibility" => get_test_search_engine_visibility(ctx),
        "opcode_cache" => get_test_opcode_cache(ctx),
        "persistent_object_cache" => get_test_persistent_object_cache(ctx),
        "dotorg_communication" => get_test_dotorg_communication(ctx),
        "background_updates" => get_test_background_updates(ctx),
        "loopback_requests" => get_test_loopback_requests(ctx),
        "page_cache" => get_test_page_cache(ctx),
        _ => return None,
    })
}

/// `WP_Site_Health::enqueue_scripts()`.
pub fn enqueue_scripts(ctx: &Ctx) {
    let screen_id = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
    if screen_id != "site-health" && screen_id != "dashboard" {
        return;
    }
    let mut vars = json!({
        "screen": screen_id,
        "nonce": {
            "site_status": create_nonce(ctx, "health-check-site-status"),
            "site_status_result": create_nonce(ctx, "health-check-site-status-result"),
        },
        "site_status": {"direct": [], "async": [], "issues": {"good": 0, "recommended": 0, "critical": 0}},
    });
    let counts = rf_core::options::get_transient(ctx, "health-check-site-status-result");
    if counts != Value::Bool(false) {
        vars["site_status"]["issues"] = serde_json::from_str(&vs(&counts)).unwrap_or(Value::Null);
    }
    if screen_id == "site-health" && get(ctx, "tab").is_none_or(|t| t.is_empty() || t == "0") {
        let mut tests = get_tests(ctx);
        if is_development_environment(ctx)
            && let Some(o) = tests["async"].as_object_mut()
        {
            o.shift_remove("https_status");
        }
        let mut direct = Vec::new();
        for (_, t) in tests["direct"].as_object().cloned().unwrap_or_default() {
            if let Some(name) = t.get("test").and_then(Value::as_str)
                && let Some(res) = site_health_test(ctx, name)
            {
                direct.push(apply_filters(ctx, "site_status_test_result", res, &[]));
            }
        }
        vars["site_status"]["direct"] = Value::Array(direct);
        let mut asyncs = Vec::new();
        for (_, t) in tests["async"].as_object().cloned().unwrap_or_default() {
            if let Some(url) = t.get("test").filter(|v| v.is_string()) {
                asyncs.push(json!({
                    "test": url,
                    "has_rest": t.get("has_rest").cloned().unwrap_or(json!(false)),
                    "completed": false,
                    "headers": t.get("headers").cloned().unwrap_or(json!([])),
                }));
            }
        }
        vars["site_status"]["async"] = Value::Array(asyncs);
    }
    rf_assets::scripts::wp_localize_script(ctx, "site-health", "SiteHealth", vars);
}

/// `wp_ajax_health_check_site_status_result()`.
pub fn wp_ajax_health_check_site_status_result(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "health-check-site-status-result", None, true)?;
    if !can(ctx, "view_site_health_checks") {
        return Err(rf_admin::ajax::wp_send_json_error(ctx, None, None));
    }
    let counts = ctx.req.post.get("counts").cloned().unwrap_or(Value::Null);
    rf_core::options::set_transient(ctx, "health-check-site-status-result", json!(rf_core::util::wp_json_encode(&counts)), 0)?;
    Err(rf_admin::ajax::wp_send_json_success(ctx, None, None))
}

/// `wp-admin/site-health.php`.
pub fn site_health_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let action = req(ctx, "action").filter(|v| !v.is_empty() && v != "0").map(|v| sanitize_text_field(ctx, &v)).unwrap_or_default();
    let tabs = apply_filters(ctx, "site_health_navigation_tabs", json!({"": _x(ctx, "Status", "Site Health"), "debug": _x(ctx, "Info", "Site Health")}), &[]);
    let tabs: Map<String, Value> = tabs.as_object().cloned().unwrap_or_default();
    let wrapper_classes = ["health-check-tabs-wrapper".to_string(), "hide-if-no-js".to_string(), format!("tab-count-{}", tabs.len())];
    let current_tab = get(ctx, "tab").unwrap_or_default();
    let tab_label = tabs.get(&current_tab).or_else(|| tabs.values().next()).map(vs).unwrap_or_default();
    rf_admin::state::set_title(ctx, &sprintf(&__(ctx, "Site Health - %s"), &[&esc_html(ctx, &tab_label)]));
    if !can(ctx, "view_site_health_checks") {
        return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to access site health information."), 403));
    }
    rf_assets::styles::wp_enqueue_style_handle(ctx, "site-health");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "site-health");
    if action == "update_https" {
        check_admin_referer(ctx, "wp_update_https", "_wpnonce")?;
        if !can(ctx, "update_https") {
            return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to update this site to HTTPS."), 403));
        }
        if !wp_is_https_supported(ctx) {
            return Err(die(ctx, &__(ctx, "It looks like HTTPS is not supported for your website at this point.")));
        }
        let result = wp_update_urls_to_https(ctx)?;
        let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default();
        let to = rf_core::util::add_query_arg(&[("https_updated", Some(if result { "1" } else { "0" }))], &referer);
        return Err(redirect_exit(ctx, &to));
    }
    get_instance(ctx)?;
    if let Some(screen) = get_current_screen(ctx) {
        let mut sc = screen.borrow_mut();
        let content = format!(
            "<p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "This screen allows you to obtain a health diagnosis of your site, and displays an overall rating of the status of your installation."),
            __(ctx, "In the Status tab, you can see critical information about your WordPress configuration, along with anything else that requires your attention."),
            __(ctx, "In the Info tab, you will find all the details about the configuration of your WordPress site, server, and database. There is also an export feature that allows you to copy all of the information about your site to the clipboard, to help solve problems on your site when obtaining support.")
        );
        sc.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &content));
        sc.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/site-health-screen/\">Documentation on Site Health tool</a>")
        ));
    }
    // `check_wp_version_check_exists()`.
    if ctx.current_user_id() > 0 && can(ctx, "update_core") && get_isset(ctx, "health-check-test-wp_version_check") {
        let attached = rf_core::hooks::has_filter_id(ctx, "wp_version_check", "wp_version_check").is_some() && crate::update_api::update_hooks_attached(ctx);
        e(ctx, if attached { "yes" } else { "no" });
        return Err(rf_admin::bootstrap::exit_with_output(ctx));
    }
    admin_header(ctx)?;
    e(ctx, "<div class=\"health-check-header\">\n\t<div class=\"health-check-title-section\">\n\t\t<h1>\n\t\t\t");
    e(ctx, &__(ctx, "Site Health"));
    e(ctx, "\t\t</h1>\n\t</div>\n\n\t");
    if let Some(v) = get(ctx, "https_updated") {
        let ok = !(v.is_empty() || v == "0");
        let (msg, kind) = if ok { (__(ctx, "Site URLs switched to HTTPS."), "success") } else { (__(ctx, "Site URLs could not be switched to HTTPS."), "error") };
        wp_admin_notice(ctx, &msg, &NoticeArgs { kind: kind.into(), id: "message".into(), dismissible: true, ..Default::default() });
    }
    e(ctx, "\n\t<div class=\"health-check-title-section site-health-progress-wrapper loading hide-if-no-js\">\n\t\t<div class=\"site-health-progress\">\n\t\t\t<svg aria-hidden=\"true\" focusable=\"false\" width=\"100%\" height=\"100%\" viewBox=\"0 0 200 200\" version=\"1.1\" xmlns=\"http://www.w3.org/2000/svg\">\n\t\t\t\t<circle r=\"90\" cx=\"100\" cy=\"100\" fill=\"transparent\" stroke-dasharray=\"565.48\" stroke-dashoffset=\"0\"></circle>\n\t\t\t\t<circle id=\"bar\" r=\"90\" cx=\"100\" cy=\"100\" fill=\"transparent\" stroke-dasharray=\"565.48\" stroke-dashoffset=\"0\"></circle>\n\t\t\t</svg>\n\t\t</div>\n\t\t<div class=\"site-health-progress-label\">\n\t\t\t");
    e(ctx, &__(ctx, "Results are still loading&hellip;"));
    e(ctx, "\t\t</div>\n\t</div>\n\n\t<nav class=\"");
    e(ctx, &wrapper_classes.join(" "));
    e(ctx, "\" aria-label=\"");
    e(ctx, &esc_attr__(ctx, "Secondary menu"));
    e(ctx, "\">\n\t\t");
    let tab_link = |slug: &str, label: &Value, active: bool| {
        format!(
            "<a href=\"{}\" class=\"health-check-tab {}\">{}</a>",
            esc_url(ctx, &rf_core::util::add_query_arg(&[("tab", Some(slug))], &admin_url(ctx, "site-health.php"))),
            if active { "active" } else { "" },
            esc_html(ctx, &vs(label))
        )
    };
    let take = if tabs.len() > 4 { 3 } else { tabs.len() };
    for (slug, label) in tabs.iter().take(take) {
        e(ctx, &tab_link(slug, label, current_tab == *slug));
    }
    e(ctx, "\n\t\t");
    if tabs.len() > 4 {
        e(ctx, "\t\t\t<button type=\"button\" class=\"health-check-tab health-check-offscreen-nav-wrapper\" aria-haspopup=\"true\">\n\t\t\t\t<span class=\"dashicons dashicons-ellipsis\"></span>\n\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t");
        e(ctx, &__(ctx, "Show or hide extra menu items"));
        e(ctx, "\t\t\t\t</span>\n\n\t\t\t\t<div class=\"health-check-offscreen-nav\">\n\t\t\t\t\t");
        let raw_tab = get(ctx, "tab");
        for (slug, label) in tabs.iter().skip(3) {
            e(ctx, &tab_link(slug, label, raw_tab.as_deref() == Some(slug.as_str())));
        }
        e(ctx, "\t\t\t\t</div>\n\t\t\t</button>\n\t\t");
    }
    e(ctx, "\t</nav>\n</div>\n\n<hr class=\"wp-header-end\">\n\n");
    if let Some(tab) = get(ctx, "tab").filter(|t| !t.is_empty() && t != "0") {
        do_action(ctx, "site_health_tab_content", &[json!(tab)]);
        admin_footer(ctx);
        return Ok(finish(ctx));
    }
    wp_admin_notice(ctx, &__(ctx, "The Site Health check requires JavaScript."), &NoticeArgs { kind: "error".into(), additional_classes: vec!["hide-if-js".into()], ..Default::default() });
    e(ctx, "\n<div class=\"health-check-body health-check-status-tab hide-if-no-js\">\n\t<div class=\"site-status-all-clear hide\">\n\t\t<p class=\"icon\">\n\t\t\t<span class=\"dashicons dashicons-smiley\" aria-hidden=\"true\"></span>\n\t\t</p>\n\n\t\t<p class=\"encouragement\">\n\t\t\t");
    e(ctx, &__(ctx, "Great job!"));
    e(ctx, "\t\t</p>\n\n\t\t<p>\n\t\t\t");
    e(ctx, &__(ctx, "Everything is running smoothly here."));
    e(ctx, "\t\t</p>\n\t</div>\n\n\t<div class=\"site-status-has-issues\">\n\t\t<h2>\n\t\t\t");
    e(ctx, &__(ctx, "Site Health Status"));
    e(ctx, "\t\t</h2>\n\n\t\t<p>");
    e(ctx, &__(ctx, "The site health check shows information about your WordPress configuration and items that may need your attention."));
    e(ctx, "</p>\n\n\t\t<div class=\"site-health-issues-wrapper hidden\" id=\"health-check-issues-critical\">\n\t\t\t<h3 class=\"site-health-issue-count-title\">\n\t\t\t\t");
    let zero = "<span class=\"issue-count\">0</span>";
    printf(ctx, &ntr(ctx, "%s critical issue", "%s critical issues", 0), &[zero]);
    e(ctx, "\t\t\t</h3>\n\n\t\t\t<p>");
    e(ctx, &__(ctx, "Critical issues are items that may have a high impact on your site&#8217;s performance or security. Resolving these issues should be prioritized."));
    e(ctx, "</p>\n\n\t\t\t<div id=\"health-check-site-status-critical\" class=\"health-check-accordion issues\"></div>\n\t\t</div>\n\n\t\t<div class=\"site-health-issues-wrapper hidden\" id=\"health-check-issues-recommended\">\n\t\t\t<h3 class=\"site-health-issue-count-title\">\n\t\t\t\t");
    printf(ctx, &ntr(ctx, "%s recommended improvement", "%s recommended improvements", 0), &[zero]);
    e(ctx, "\t\t\t</h3>\n\n\t\t\t<p>");
    e(ctx, &__(ctx, "Recommended items are considered beneficial to your site, although not as important to prioritize as a critical issue. They may include improvements in areas such as security, performance, and user experience."));
    e(ctx, "</p>\n\n\t\t\t<div id=\"health-check-site-status-recommended\" class=\"health-check-accordion issues\"></div>\n\t\t</div>\n\t</div>\n\n\t<div class=\"site-health-view-more\">\n\t\t<button type=\"button\" class=\"button site-health-view-passed\" aria-expanded=\"false\" aria-controls=\"health-check-issues-good\">\n\t\t\t");
    e(ctx, &__(ctx, "Passed tests"));
    e(ctx, "\t\t\t<span class=\"icon\"></span>\n\t\t</button>\n\t</div>\n\n\t<div class=\"site-health-issues-wrapper hidden\" id=\"health-check-issues-good\">\n\t\t<h3 class=\"site-health-issue-count-title\">\n\t\t\t");
    printf(ctx, &ntr(ctx, "%s item with no issues detected", "%s items with no issues detected", 0), &[zero]);
    e(ctx, "\t\t</h3>\n\n\t\t<div id=\"health-check-site-status-good\" class=\"health-check-accordion issues\"></div>\n\t</div>\n</div>\n\n<script id=\"tmpl-health-check-issue\" type=\"text/template\">\n\t<h4 class=\"health-check-accordion-heading\">\n\t\t<button aria-expanded=\"false\" class=\"health-check-accordion-trigger\" aria-controls=\"health-check-accordion-block-{{ data.test }}\" type=\"button\">\n\t\t\t<span class=\"title\">{{ data.label }}</span>\n\t\t\t<# if ( data.badge ) { #>\n\t\t\t\t<span class=\"badge {{ data.badge.color }}\">{{ data.badge.label }}</span>\n\t\t\t<# } #>\n\t\t\t<span class=\"icon\"></span>\n\t\t</button>\n\t</h4>\n\t<div id=\"health-check-accordion-block-{{ data.test }}\" class=\"health-check-accordion-panel\" hidden=\"hidden\">\n\t\t{{{ data.description }}}\n\t\t<# if ( data.actions ) { #>\n\t\t\t<div class=\"actions\">\n\t\t\t\t{{{ data.actions }}}\n\t\t\t</div>\n\t\t<# } #>\n\t</div>\n</script>\n\n\t");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `WP_Site_Health::get_test_dotorg_communication()`.
pub fn get_test_dotorg_communication(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Can communicate with WordPress.org"),
        "status": "",
        "badge": badge(ctx, "Security"),
        "description": p(&__(ctx, "Communicating with the WordPress servers is used to check for new versions, and to both install and update WordPress core, themes or plugins.")),
        "actions": "",
        "test": "dotorg_communication",
    });
    match rf_core::http_api::wp_remote_get(ctx, "https://api.wordpress.org", rf_core::http_api::HttpArgs { timeout: Some(10.0), ..Default::default() }) {
        Ok(_) => set(&mut r, "status", "good"),
        Err(err) => {
            set(&mut r, "status", "critical");
            set(&mut r, "label", __(ctx, "Could not reach WordPress.org"));
            append(
                &mut r,
                "description",
                &p(&format!(
                    "<span class=\"dashicons error\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">{}</span> {}",
                    __(ctx, "Error"),
                    sprintf(
                        &__(ctx, "Your site is unable to reach WordPress.org at %1$s, and returned the error: %2$s"),
                        &[&php_env::gethostbyname("api.wordpress.org"), err.get_error_message()]
                    )
                )),
            );
            set(&mut r, "actions", external_action(ctx, &__(ctx, "https://wordpress.org/support/forums/"), "Get help resolving this issue."));
        }
    }
    r
}

/// A `WP_Site_Health_Auto_Updates` test result: `(description, severity)`.
type AutoUpdateTest = Option<(String, &'static str)>;

/// `var_export( constant( $name ), true )` for a wp-config constant (`true`/`false` are kept
/// as `"1"`/`""` by the config parser).
fn var_export_constant(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::String(s) if s == "1" => "true".into(),
        Value::String(s) if s.is_empty() => "false".into(),
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        other => vs(other),
    }
}

/// `WP_AUTO_UPDATE_CORE` as PHP sees it: `Some(Bool)` for true/false, `Some(String)` else.
fn auto_update_core_constant(ctx: &Ctx) -> Option<Value> {
    ctx.constant("WP_AUTO_UPDATE_CORE").map(|v| match v {
        Value::String(s) if s == "1" => Value::Bool(true),
        Value::String(s) if s.is_empty() => Value::Bool(false),
        other => other,
    })
}

/// `WP_Site_Health_Auto_Updates::run_tests()`.
pub fn auto_updates_run_tests(ctx: &Ctx) -> Vec<(String, &'static str)> {
    let mut tests: Vec<AutoUpdateTest> = Vec::new();
    // test_constants( 'WP_AUTO_UPDATE_CORE', … ).
    tests.push(auto_update_core_constant(ctx).and_then(|v| {
        let ok = match &v {
            Value::Bool(true) => true,
            Value::String(s) => ["beta", "rc", "development", "branch-development", "minor"].contains(&s.as_str()),
            _ => false,
        };
        (!ok).then(|| {
            let raw = ctx.constant("WP_AUTO_UPDATE_CORE").unwrap_or(Value::Null);
            (
                sprintf(
                    &__(ctx, "The %1$s constant is defined as %2$s"),
                    &["<code>WP_AUTO_UPDATE_CORE</code>", &format!("<code>{}</code>", esc_html(ctx, &var_export_constant(&raw)))],
                ),
                "fail",
            )
        })
    }));
    // test_wp_version_check_attached().
    tests.push(
        (rf_core::hooks::has_filter_id(ctx, "wp_version_check", "wp_version_check").is_none() || !crate::update_api::update_hooks_attached(ctx))
            .then(|| (sprintf(&__(ctx, "A plugin has prevented updates by disabling %s."), &["<code>wp_version_check()</code>"]), "fail")),
    );
    // test_filters_automatic_updater_disabled().
    tests.push(
        rf_core::php::truthy(&apply_filters(ctx, "automatic_updater_disabled", json!(false), &[]))
            .then(|| (sprintf(&__(ctx, "The %s filter is enabled."), &["<code>automatic_updater_disabled</code>"]), "fail")),
    );
    // test_wp_automatic_updates_disabled().
    tests.push(crate::update_api::automatic_updater_is_disabled(ctx).then(|| (__(ctx, "All automatic updates are disabled."), "fail")));
    // test_if_failed_update().
    let failed = rf_core::options::get_site_option(ctx, "auto_core_update_failed", Value::Bool(false));
    tests.push(rf_core::php::truthy(&failed).then(|| {
        let code = failed.get("error_code").map(vs).unwrap_or_default();
        let nonempty = |k: &str| failed.get(k).is_some_and(rf_core::php::truthy);
        let mut d;
        if nonempty("critical") {
            d = __(ctx, "A previous automatic background update ended with a critical failure, so updates are now disabled.");
            d.push_str(&format!(" {}", __(ctx, "You would have received an email because of this.")));
            d.push_str(&format!(" {}", __(ctx, "When you've been able to update using the \"Update now\" button on Dashboard > Updates, this error will be cleared for future update attempts.")));
        } else {
            d = __(ctx, "A previous automatic background update could not occur.");
            if !nonempty("retry") {
                d.push_str(&format!(" {}", __(ctx, "You would have received an email because of this.")));
            }
            d.push_str(&format!(" {}", __(ctx, "Another attempt will be made with the next release.")));
        }
        d.push_str(&format!(" {}", sprintf(&__(ctx, "The error code was %s."), &[&format!("<code>{code}</code>")])));
        (d, "warning")
    }));
    // test_vcs_abspath().
    let abspath = ctx.cfg().web_root.to_string_lossy().trim_end_matches('/').to_string() + "/";
    let mut dirs = vec![abspath.clone()];
    let mut cur = abspath.clone();
    loop {
        let parent = crate::plugin_api::dirname(&cur);
        if parent == cur || parent.is_empty() {
            break;
        }
        dirs.push(parent.clone());
        cur = parent;
    }
    let mut found: Option<(String, &str)> = None;
    'outer: for vcs in [".svn", ".git", ".hg", ".bzr"] {
        for d in &dirs {
            if std::path::Path::new(&format!("{}/{vcs}", d.trim_end_matches(['/', '\\']))).is_dir() {
                found = Some((d.clone(), vcs));
                break 'outer;
            }
        }
    }
    tests.push(Some(match found {
        Some((dir, vcs)) if !rf_core::php::truthy(&apply_filters(ctx, "automatic_updates_is_vcs_checkout", json!(true), &[json!(abspath)])) => (
            sprintf(
                &__(ctx, "The folder %1$s was detected as being under version control (%2$s), but the %3$s filter is allowing updates."),
                &[&format!("<code>{dir}</code>"), &format!("<code>{vcs}</code>"), "<code>automatic_updates_is_vcs_checkout</code>"],
            ),
            "info",
        ),
        Some((dir, vcs)) => (
            sprintf(&__(ctx, "The folder %1$s was detected as being under version control (%2$s)."), &[&format!("<code>{dir}</code>"), &format!("<code>{vcs}</code>")]),
            "warning",
        ),
        None => (__(ctx, "No version control systems were detected."), "pass"),
    }));
    // test_check_wp_filesystem_method(): the filesystem method is always `direct`.
    tests.push(Some((__(ctx, "Your installation of WordPress does not require FTP credentials to perform updates."), "pass")));
    // test_all_files_writable().
    tests.push(all_files_writable(ctx, &abspath));
    // test_accepts_dev_updates(): only for development versions.
    if wp_version().contains('-') {
        let c = auto_update_core_constant(ctx);
        let blocked_const = matches!(&c, Some(Value::Bool(false))) || matches!(&c, Some(Value::String(s)) if s == "minor");
        tests.push(if blocked_const {
            Some((sprintf(&__(ctx, "WordPress development updates are blocked by the %s constant."), &["<code>WP_AUTO_UPDATE_CORE</code>"]), "fail"))
        } else if !rf_core::php::truthy(&apply_filters(ctx, "allow_dev_auto_core_updates", json!(wp_version()), &[])) {
            Some((sprintf(&__(ctx, "WordPress development updates are blocked by the %s filter."), &["<code>allow_dev_auto_core_updates</code>"]), "fail"))
        } else {
            None
        });
    }
    // test_accepts_minor_updates().
    tests.push(if matches!(auto_update_core_constant(ctx), Some(Value::Bool(false))) {
        Some((sprintf(&__(ctx, "WordPress security and maintenance releases are blocked by %s."), &["<code>define( 'WP_AUTO_UPDATE_CORE', false );</code>"]), "fail"))
    } else if !rf_core::php::truthy(&apply_filters(ctx, "allow_minor_auto_core_updates", json!(true), &[])) {
        Some((sprintf(&__(ctx, "WordPress security and maintenance releases are blocked by the %s filter."), &["<code>allow_minor_auto_core_updates</code>"]), "fail"))
    } else {
        None
    });
    tests.into_iter().flatten().collect()
}

/// `get_core_checksums( $version, $locale )` (false offline).
fn get_core_checksums(ctx: &Ctx, version: &str, locale: &str) -> Option<Map<String, Value>> {
    // `wp_http_supports( array( 'ssl' ) )` holds: the https URL.
    let url = format!("https://api.wordpress.org/core/checksums/1.0/?version={}&locale={}", rf_core::util::urlencode(version), rf_core::util::urlencode(locale));
    let timeout = if ctx.constant_bool("DOING_CRON", false) { 30.0 } else { 3.0 };
    let r = rf_core::http_api::wp_remote_get(ctx, &url, rf_core::http_api::HttpArgs { timeout: Some(timeout), ..Default::default() }).ok()?;
    if r.code != 200 {
        return None;
    }
    let body: Value = serde_json::from_slice(&r.body).ok()?;
    body.get("checksums").and_then(Value::as_object).cloned()
}

fn all_files_writable(ctx: &Ctx, abspath: &str) -> AutoUpdateTest {
    let version = wp_version();
    let dev = version.contains('-');
    let mut checksums = get_core_checksums(ctx, version, "en_US");
    if checksums.is_none() && dev {
        let v: f64 = version.split('-').next().unwrap_or("").parse().unwrap_or(0.0);
        checksums = get_core_checksums(ctx, &rf_core::php::float_to_string(v - 0.1), "en_US");
    }
    if checksums.is_none() && dev {
        return None;
    }
    let Some(checksums) = checksums else {
        let mut d = sprintf(&__(ctx, "Couldn't retrieve a list of the checksums for WordPress %s."), &[version]);
        d.push_str(&format!(" {}", __(ctx, "This could mean that connections are failing to WordPress.org.")));
        return Some((d, "warning"));
    };
    let mut unwritable: Vec<String> = checksums
        .keys()
        .filter(|f| !f.starts_with("wp-content"))
        .filter(|f| std::path::Path::new(&format!("{abspath}{f}")).exists())
        .filter(|f| !php_env::is_writable(&format!("{abspath}{f}")))
        .cloned()
        .collect();
    if unwritable.is_empty() {
        return Some((__(ctx, "All of your WordPress files are writable."), "pass"));
    }
    if unwritable.len() > 20 {
        unwritable.truncate(20);
        unwritable.push("...".into());
    }
    Some((format!("{} <ul><li>{}</li></ul>", __(ctx, "Some files are not writable by WordPress:"), unwritable.join("</li><li>")), "fail"))
}

/// `WP_Site_Health::get_test_background_updates()`.
pub fn get_test_background_updates(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Background updates are working"),
        "status": "good",
        "badge": badge(ctx, "Security"),
        "description": p(&__(ctx, "Background updates ensure that WordPress can auto-update if a security update is released for the version you are currently using.")),
        "actions": "",
        "test": "background_updates",
    });
    let mut out = String::from("<ul>");
    for (description, severity) in auto_updates_run_tests(ctx) {
        let mut sev = __(ctx, "Passed");
        if severity == "fail" {
            set(&mut r, "label", __(ctx, "Background updates are not working as expected"));
            set(&mut r, "status", "critical");
            sev = __(ctx, "Error");
        }
        if severity == "warning" && r["status"] == "good" {
            set(&mut r, "label", __(ctx, "Background updates may not be working properly"));
            set(&mut r, "status", "recommended");
            sev = __(ctx, "Warning");
        }
        out.push_str(&format!(
            "<li><span class=\"dashicons {}\"><span class=\"screen-reader-text\">{sev}</span></span> {description}</li>",
            esc_attr(ctx, severity)
        ));
    }
    out.push_str("</ul>");
    if r["status"] != "good" {
        append(&mut r, "description", &out);
    }
    r
}

/// The `Authorization: Basic …` header of `$_SERVER['PHP_AUTH_USER']` / `PHP_AUTH_PW`.
fn basic_auth_header(ctx: &Ctx) -> Option<(String, String)> {
    let auth = ctx.req.headers.get("authorization")?;
    let encoded = auth.strip_prefix("Basic ").or_else(|| auth.strip_prefix("basic "))?;
    // PHP sets `PHP_AUTH_USER` / `PHP_AUTH_PW` from a `user:password` pair; the header is
    // rebuilt from the same bytes.
    String::from_utf8_lossy(&rf_auth::crypto::php_base64_decode(encoded.trim())).contains(':').then(|| ("Authorization".into(), format!("Basic {}", encoded.trim())))
}

/// `WP_Site_Health::can_perform_loopback()`: `(status, message)`.
pub fn can_perform_loopback(ctx: &Ctx) -> (&'static str, String) {
    let url = rf_core::links::site_url(ctx, "wp-cron.php");
    let sslverify = rf_core::php::truthy(&apply_filters(ctx, "https_local_ssl_verify", json!(false), &[json!(url)]));
    let mut headers = vec![("Cache-Control".to_string(), "no-cache".to_string())];
    headers.extend(basic_auth_header(ctx));
    let args = rf_core::http_api::HttpArgs {
        timeout: Some(10.0),
        headers,
        cookies: ctx.req.cookies.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        body: Some(b"site-health=loopback-test".to_vec()),
        form_body: true,
        sslverify,
        ..Default::default()
    };
    match rf_core::http_api::wp_remote_post(ctx, &url, args) {
        Err(err) => (
            "critical",
            format!(
                "{}<br>{}",
                __(ctx, "The loopback request to your site failed, this means features relying on them are not currently working as expected."),
                sprintf(&__(ctx, "Error: %1$s (%2$s)"), &[err.get_error_message(), err.get_error_code()])
            ),
        ),
        Ok(resp) if resp.code != 200 => (
            "recommended",
            sprintf(
                &__(ctx, "The loopback request returned an unexpected http status code, %d, it was not possible to determine if this will prevent features from working as expected."),
                &[&resp.code.to_string()],
            ),
        ),
        Ok(_) => ("good", __(ctx, "The loopback request to your site completed successfully.")),
    }
}

/// `WP_Site_Health::get_test_loopback_requests()`.
pub fn get_test_loopback_requests(ctx: &Ctx) -> Value {
    let mut r = json!({
        "label": __(ctx, "Your site can perform loopback requests"),
        "status": "good",
        "badge": badge(ctx, "Performance"),
        "description": p(&__(ctx, "Loopback requests are used to run scheduled events, and are also used by the built-in editors for themes and plugins to verify code stability.")),
        "actions": "",
        "test": "loopback_requests",
    });
    let (status, message) = can_perform_loopback(ctx);
    set(&mut r, "status", status);
    if status != "good" {
        set(&mut r, "label", __(ctx, "Your site could not complete a loopback request"));
        append(&mut r, "description", &p(&message));
    }
    r
}

type CacheHeaderCheck = Option<fn(&str) -> bool>;

fn cache_hit(v: &str) -> bool {
    regex::Regex::new(r"(?i)(^| |,)HIT(,| |$)").expect("regex").is_match(v)
}

/// `WP_Site_Health::get_page_cache_headers()`: the header names (after the
/// `site_status_page_cache_supported_cache_headers` filter) with their checks. Headers added
/// by the filter count when present (PHP closures cannot cross the filter here).
pub fn get_page_cache_headers(ctx: &Ctx) -> Vec<(String, CacheHeaderCheck)> {
    let core: Vec<(&str, CacheHeaderCheck)> = vec![
        ("cache-control", Some(|v| regex::Regex::new(r"max-age=[1-9]").expect("regex").is_match(v))),
        ("expires", Some(|v| chrono::DateTime::parse_from_rfc2822(v).is_ok_and(|t| t.timestamp() > chrono::Utc::now().timestamp()))),
        ("age", Some(|v| v.trim().parse::<f64>().is_ok_and(|n| n > 0.0))),
        ("last-modified", None),
        ("etag", None),
        ("via", None),
        ("x-cache-enabled", Some(|v| v.eq_ignore_ascii_case("true"))),
        ("x-cache-disabled", Some(|v| !v.eq_ignore_ascii_case("on"))),
        ("cf-cache-status", Some(cache_hit)),
        ("x-cache", Some(cache_hit)),
        ("x-litespeed-cache", Some(cache_hit)),
        ("x-srcache-store-status", Some(|v| v.eq_ignore_ascii_case("store"))),
        ("x-srcache-fetch-status", Some(cache_hit)),
        ("x-cache-status", Some(cache_hit)),
        ("x-proxy-cache", Some(cache_hit)),
        ("x-varnish", Some(|v| regex::Regex::new(r"^\d+ \d+").expect("regex").is_match(v))),
    ];
    let as_value: Map<String, Value> = core.iter().map(|(k, c)| ((*k).to_string(), if c.is_some() { json!(true) } else { Value::Null })).collect();
    let filtered = apply_filters(ctx, "site_status_page_cache_supported_cache_headers", Value::Object(as_value), &[]);
    crate::plugin_api::php_entries(&filtered)
        .into_iter()
        .map(|(k, v)| {
            let check = core.iter().find(|(name, _)| *name == k).and_then(|(_, c)| *c).filter(|_| !v.is_null());
            (k, check)
        })
        .collect()
}

fn good_response_time_threshold(ctx: &Ctx) -> i64 {
    rf_core::php::value_intval(&apply_filters(ctx, "site_status_good_response_time_threshold", json!(600), &[]))
}

/// `WP_Site_Health::get_page_cache_detail()`: `(status, advanced_cache_present, headers,
/// response_time)`.
fn get_page_cache_detail(ctx: &Ctx) -> Result<(&'static str, bool, Vec<String>, f64), rf_core::WpError> {
    let home = rf_core::links::home_url(ctx, "/");
    let sslverify = rf_core::php::truthy(&apply_filters(ctx, "https_local_ssl_verify", json!(false), &[json!(home)]));
    let caching_headers = get_page_cache_headers(ctx);
    let mut headers: Vec<String> = Vec::new();
    let mut timings: Vec<f64> = Vec::new();
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let args = rf_core::http_api::HttpArgs { sslverify, headers: basic_auth_header(ctx).into_iter().collect(), ..Default::default() };
        let resp = rf_core::http_api::wp_remote_get(ctx, &home, args)?;
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        if resp.code != 200 {
            return Err(rf_core::WpError::new(format!("http_{}", resp.code), &resp.message));
        }
        for (name, check) in &caching_headers {
            let values: Vec<&str> = resp.headers.iter().filter(|(k, _)| k == name).map(|(_, v)| v.as_str()).collect();
            if values.iter().all(|v| v.is_empty() || *v == "0") {
                continue;
            }
            if check.is_none_or(|c| values.iter().any(|v| c(v))) && !headers.contains(name) {
                headers.push(name.clone());
            }
        }
        timings.push(elapsed);
    }
    let advanced = std::path::Path::new(&format!("{}/advanced-cache.php", crate::plugin_api::content_dir(ctx))).exists()
        && ctx.constant_bool("WP_CACHE", false)
        && rf_core::php::truthy(&apply_filters(ctx, "enable_loading_advanced_cache_dropin", json!(true), &[]));
    timings.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let speed = timings[timings.len() / 2];
    let has_caching = !headers.is_empty() || advanced;
    let status = if speed != 0.0 && speed < good_response_time_threshold(ctx) as f64 {
        if has_caching { "good" } else { "recommended" }
    } else {
        "critical"
    };
    Ok((status, advanced, headers, speed))
}

/// `WP_Site_Health::get_test_page_cache()`.
pub fn get_test_page_cache(ctx: &Ctx) -> Value {
    let names: Vec<String> = get_page_cache_headers(ctx).into_iter().map(|(k, _)| k).collect();
    let description = format!(
        "<p>{}</p><p>{}</p><code>{}.</code>",
        __(ctx, "Page cache enhances the speed and performance of your site by saving and serving static pages instead of calling for a page every time a user visits."),
        __(ctx, "Page cache is detected by looking for an active page cache plugin as well as making three requests to the homepage and looking for one or more of the following HTTP client caching response headers:"),
        names.join("</code>, <code>")
    );
    let description = rf_formatting::kses::wp_kses(ctx, &description, rf_formatting::kses::AllowedHtml::Context("post"), &[]);
    let mut r = json!({
        "badge": badge(ctx, "Performance"),
        "description": description,
        "test": "page_cache",
        "status": "good",
        "label": "",
        "actions": format!(
            "<p><a href=\"{}\" target=\"_blank\" rel=\"noreferrer\">{}<span class=\"screen-reader-text\"> {}</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a></p>",
            __(ctx, "https://developer.wordpress.org/advanced-administration/performance/optimization/#caching"),
            __(ctx, "Learn more about page cache"),
            __(ctx, "(opens in a new tab)")
        ),
    });
    let (status, advanced, headers, speed) = match get_page_cache_detail(ctx) {
        Err(err) => {
            set(&mut r, "label", __(ctx, "Unable to detect the presence of page cache"));
            set(&mut r, "status", "recommended");
            let info = sprintf(
                &__(ctx, "Unable to detect page cache due to possible loopback request problem. Please verify that the loopback request test is passing. Error: %1$s (Code: %2$s)"),
                &[err.get_error_message(), err.get_error_code()],
            );
            let d = rf_formatting::kses::wp_kses(ctx, &format!("<p>{info}</p>"), rf_formatting::kses::AllowedHtml::Context("post"), &[]) + &vs(&r["description"]);
            set(&mut r, "description", d);
            return r;
        }
        Ok(d) => d,
    };
    set(&mut r, "status", status);
    let label = match status {
        "recommended" => __(ctx, "Page cache is not detected but the server response time is OK"),
        "good" => __(ctx, "Page cache is detected and the server response time is good"),
        _ if headers.is_empty() && !advanced => __(ctx, "Page cache is not detected and the server response time is slow"),
        _ => __(ctx, "Page cache is detected but the server response time is still slow"),
    };
    set(&mut r, "label", label);
    let mut summary: Vec<String> = Vec::new();
    if speed == 0.0 {
        summary.push(format!(
            "<span class=\"dashicons dashicons-dismiss\" aria-hidden=\"true\"></span> {}",
            __(ctx, "Server response time could not be determined. Verify that loopback requests are working.")
        ));
    } else {
        let threshold = good_response_time_threshold(ctx);
        let ms = rf_l10n::number::number_format_i18n(ctx, speed, 0);
        let th = number_format_i18n(ctx, threshold);
        if speed < threshold as f64 {
            summary.push(format!(
                "<span class=\"dashicons dashicons-yes-alt\" aria-hidden=\"true\"></span> {}",
                sprintf(&__(ctx, "Median server response time was %1$s milliseconds. This is less than the recommended %2$s milliseconds threshold."), &[&ms, &th])
            ));
        } else {
            summary.push(format!(
                "<span class=\"dashicons dashicons-warning\" aria-hidden=\"true\"></span> {}",
                sprintf(&__(ctx, "Median server response time was %1$s milliseconds. It should be less than the recommended %2$s milliseconds threshold."), &[&ms, &th])
            ));
        }
        if headers.is_empty() {
            summary.push(format!("<span class=\"dashicons dashicons-warning\" aria-hidden=\"true\"></span> {}", __(ctx, "No client caching response headers were detected.")));
        } else {
            let n = headers.len() as i64;
            summary.push(format!(
                "<span class=\"dashicons dashicons-yes-alt\" aria-hidden=\"true\"></span> {} <code>{}</code>.",
                sprintf(&ntr(ctx, "There was %d client caching response header detected:", "There were %d client caching response headers detected:", n), &[&n.to_string()]),
                headers.join("</code>, <code>")
            ));
        }
    }
    if advanced {
        summary.push(format!("<span class=\"dashicons dashicons-yes-alt\" aria-hidden=\"true\"></span> {}", __(ctx, "A page cache plugin was detected.")));
    } else if headers.is_empty() {
        summary.push(format!("<span class=\"dashicons dashicons-warning\" aria-hidden=\"true\"></span> {}", __(ctx, "A page cache plugin was not detected.")));
    }
    append(&mut r, "description", &format!("<ul><li>{}</li></ul>", summary.join("</li><li>")));
    r
}

/// The deprecated `health-check-*` Ajax actions that run one test
/// (`wp_ajax_health_check_dotorg_communication()` …).
fn deprecated_test_ajax(ctx: &Ctx, test: &str) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "health-check-site-status", None, true)?;
    if !can(ctx, "view_site_health_checks") {
        return Err(rf_admin::ajax::wp_send_json_error(ctx, None, None));
    }
    let v = site_health_test(ctx, test).unwrap_or(Value::Null);
    Err(rf_admin::ajax::wp_send_json_success(ctx, Some(v), None))
}

/// `wp_ajax_health_check_dotorg_communication()`.
pub fn wp_ajax_health_check_dotorg_communication(ctx: &Ctx) -> RfResult<()> {
    deprecated_test_ajax(ctx, "dotorg_communication")
}

/// `wp_ajax_health_check_background_updates()`.
pub fn wp_ajax_health_check_background_updates(ctx: &Ctx) -> RfResult<()> {
    deprecated_test_ajax(ctx, "background_updates")
}

/// `wp_ajax_health_check_loopback_requests()`.
pub fn wp_ajax_health_check_loopback_requests(ctx: &Ctx) -> RfResult<()> {
    deprecated_test_ajax(ctx, "loopback_requests")
}

/// `wp_ajax_health_check_get_sizes()`.
pub fn wp_ajax_health_check_get_sizes(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "health-check-site-status-result", None, true)?;
    if !can(ctx, "view_site_health_checks") {
        return Err(rf_admin::ajax::wp_send_json_error(ctx, None, None));
    }
    let mut all = Map::new();
    all.insert("raw".into(), json!(0));
    for (name, value) in crate::debug_data::get_sizes(ctx) {
        let mut data = Map::new();
        for key in ["size", "debug"] {
            if let Some(v) = value.get(key).filter(|v| !v.is_null()) {
                data.insert(key.into(), if let Value::String(s) = v { json!(sanitize_text_field(ctx, s)) } else { json!(rf_core::php::value_intval(v)) });
            }
        }
        if let Some(raw) = value.get("raw").filter(|v| rf_core::php::truthy(v)) {
            data.insert("raw".into(), json!(rf_core::php::value_intval(raw)));
        }
        all.insert(sanitize_text_field(ctx, &name), Value::Object(data));
    }
    let v = Value::Object(all);
    if v.get("total_size").and_then(|t| t.get("debug")).and_then(Value::as_str) == Some("not available") {
        return Err(rf_admin::ajax::wp_send_json_error(ctx, Some(v), None));
    }
    Err(rf_admin::ajax::wp_send_json_success(ctx, Some(v), None))
}

/// [`site_health_test`] and [`crate::debug_data::get_sizes`] for rf-rest-site's
/// `SiteHealthSlot` (see the crate docs, "Wiring").
pub struct SiteHealthTests;

impl SiteHealthTests {
    /// `WP_Site_Health::get_test_{$test}()`.
    pub fn test(&self, ctx: &Ctx, test: &str) -> Option<Value> {
        site_health_test(ctx, test)
    }
    /// `WP_Debug_Data::get_sizes()`.
    pub fn get_sizes(&self, ctx: &Ctx) -> Option<Map<String, Value>> {
        Some(crate::debug_data::get_sizes(ctx))
    }
}

/// `wp_is_local_html_output( $html )`: `None` when it cannot be determined.
fn wp_is_local_html_output(ctx: &Ctx, html: &str) -> Option<bool> {
    let strip = |u: String| regex::Regex::new(r"^https?:(//)").expect("regex").replace(&u, "$1").into_owned();
    if rf_core::hooks::has_filter_id(ctx, "wp_head", "rsd_link").is_some() {
        let pattern = strip(esc_url(ctx, &rf_core::links::site_url_scheme(ctx, "xmlrpc.php?rsd", Some("rpc"))));
        return Some(html.contains(&pattern));
    }
    if rf_core::hooks::has_filter_id(ctx, "wp_head", "rest_output_link_wp_head").is_some() {
        let pattern = strip(esc_url(ctx, &rf_core::links::rest_url(ctx, "")));
        return Some(html.contains(&pattern));
    }
    None
}

/// `wp_is_https_supported()` (`wp_get_https_detection_errors()` is empty).
pub fn wp_is_https_supported(ctx: &Ctx) -> bool {
    let pre = apply_filters(ctx, "pre_wp_get_https_detection_errors", Value::Null, &[]);
    if !pre.is_null() {
        // A `WP_Error` short-circuit: its errors decide.
        return !rf_core::php::truthy(&pre.get("errors").cloned().unwrap_or(pre));
    }
    let url = rf_core::links::home_url_scheme(ctx, "/", Some("https"));
    let request = |verify: bool| {
        let args = rf_core::http_api::HttpArgs { headers: vec![("Cache-Control".into(), "no-cache".into())], sslverify: verify, ..Default::default() };
        rf_core::http_api::wp_remote_request(ctx, &url, args)
    };
    let response = match request(true) {
        Ok(r) => r,
        Err(_) => return false,
    };
    response.code == 200 && wp_is_local_html_output(ctx, &String::from_utf8_lossy(&response.body)) != Some(false)
}

/// `wp_update_urls_to_https()`.
pub fn wp_update_urls_to_https(ctx: &Ctx) -> RfResult<bool> {
    let orig_home = rf_core::options::get_option(ctx, "home");
    let orig_siteurl = rf_core::options::get_option(ctx, "siteurl");
    let home = vs(&orig_home).replace("http://", "https://");
    let siteurl = vs(&orig_siteurl).replace("http://", "https://");
    rf_core::options::update_option(ctx, "home", json!(home), None)?;
    rf_core::options::update_option(ctx, "siteurl", json!(siteurl), None)?;
    let https = |u: String| u.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"));
    if !(https(rf_core::links::home_url(ctx, "")) && https(rf_core::links::site_url(ctx, ""))) {
        rf_core::options::update_option(ctx, "home", orig_home, None)?;
        rf_core::options::update_option(ctx, "siteurl", orig_siteurl, None)?;
        return Ok(false);
    }
    Ok(true)
}
