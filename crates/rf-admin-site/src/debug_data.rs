//! `WP_Debug_Data` (wp-admin/includes/class-wp-debug-data.php) and the Site Health Info tab
//! (wp-admin/site-health-info.php).
//!
//! Sections and fields are `serde_json` objects shaped exactly like PHP's arrays, so the
//! `debug_information` filter sees the same data. PHP runtime facts come from
//! [`crate::php_env`]; the directory sizes are filled in by the REST `directory-sizes`
//! endpoint (rf-rest-site), see [`get_sizes`].

use crate::php_env;
use crate::util::*;
use rf_admin::template::{NoticeArgs, wp_admin_notice};
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, Map, Value};
use serde_json::json;

fn field(label: &str, value: impl Into<Value>) -> Value {
    json!({"label": label, "value": value.into()})
}

fn fieldd(label: &str, value: impl Into<Value>, debug: impl Into<Value>) -> Value {
    json!({"label": label, "value": value.into(), "debug": debug.into()})
}

fn private(label: &str, value: impl Into<Value>) -> Value {
    json!({"label": label, "value": value.into(), "private": true})
}

fn yes_no(ctx: &Ctx, b: bool) -> String {
    if b { __(ctx, "Yes") } else { __(ctx, "No") }
}

fn enabled(ctx: &Ctx, b: bool) -> String {
    if b { __(ctx, "Enabled") } else { __(ctx, "Disabled") }
}

fn abspath(ctx: &Ctx) -> String {
    ctx.cfg().web_root.to_string_lossy().trim_end_matches('/').to_string() + "/"
}

/// `WP_Debug_Data::check_for_updates()`.
pub fn check_for_updates(ctx: &Ctx) {
    let _ = crate::update_api::wp_version_check(ctx, false);
    let _ = crate::update_api::wp_update_plugins(ctx, "");
    let _ = crate::update_api::wp_update_themes(ctx, "");
}

/// `WP_Debug_Data::debug_data()`.
pub fn debug_data(ctx: &Ctx) -> Map<String, Value> {
    let raw = plugins_raw_data(ctx);
    let mut info = Map::new();
    info.insert("wp-core".into(), get_wp_core(ctx));
    info.insert("wp-paths-sizes".into(), get_wp_paths_sizes(ctx));
    info.insert("wp-dropins".into(), get_wp_dropins(ctx));
    info.insert("wp-active-theme".into(), get_wp_active_theme(ctx));
    info.insert("wp-parent-theme".into(), get_wp_parent_theme(ctx));
    info.insert("wp-themes-inactive".into(), get_wp_themes_inactive(ctx));
    info.insert("wp-mu-plugins".into(), get_wp_mu_plugins(ctx));
    info.insert("wp-plugins-active".into(), json!({"label": __(ctx, "Active Plugins"), "show_count": true, "fields": raw.0}));
    info.insert("wp-plugins-inactive".into(), json!({"label": __(ctx, "Inactive Plugins"), "show_count": true, "fields": raw.1}));
    info.insert("wp-media".into(), get_wp_media(ctx));
    info.insert("wp-server".into(), get_wp_server(ctx));
    info.insert("wp-database".into(), get_wp_database(ctx));
    info.insert("wp-constants".into(), get_wp_constants(ctx));
    info.insert("wp-filesystem".into(), get_wp_filesystem(ctx));
    match apply_filters(ctx, "debug_information", Value::Object(info), &[]) {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn get_wp_core(ctx: &Ctx) -> Value {
    let opt = |k: &str| rf_core::options::get_option(ctx, k);
    let permalink = opt("permalink_structure");
    let is_ssl = rf_core::links::is_ssl(ctx);
    let users_can_register = opt("users_can_register");
    let blog_public = opt("blog_public");
    let comment_status = opt("default_comment_status");
    let env = rf_auth::request::wp_get_environment_type(ctx);
    let core = wp_version();
    let mut needed = String::new();
    if let Some(updates) = rf_admin::menu::get_core_updates(ctx, true, false) {
        for u in updates {
            needed = if u.get("response").map(vs).as_deref() == Some("upgrade") {
                format!(" {}", sprintf(&__(ctx, "(Latest version: %s)"), &[&u.get("version").map(vs).unwrap_or_default()]))
            } else {
                String::new()
            };
        }
    }
    let truthy = rf_core::php::truthy;
    let mut f = Map::new();
    f.insert("version".into(), fieldd(&__(ctx, "Version"), format!("{core}{needed}"), core));
    f.insert("site_language".into(), field(&__(ctx, "Site Language"), rf_l10n::l10n::get_locale(ctx)));
    f.insert("user_language".into(), field(&__(ctx, "User Language"), rf_l10n::l10n::get_user_locale(ctx, 0)));
    f.insert("timezone".into(), field(&__(ctx, "Timezone"), rf_l10n::date::wp_timezone_string(ctx)));
    f.insert("home_url".into(), private(&__(ctx, "Home URL"), rf_core::bloginfo::get_bloginfo(ctx, "url", "raw")));
    f.insert("site_url".into(), private(&__(ctx, "Site URL"), rf_core::bloginfo::get_bloginfo(ctx, "wpurl", "raw")));
    f.insert(
        "permalink".into(),
        fieldd(&__(ctx, "Permalink structure"), if truthy(&permalink) { vs(&permalink) } else { __(ctx, "No permalink structure set") }, permalink.clone()),
    );
    f.insert("https_status".into(), fieldd(&__(ctx, "Is this site using HTTPS?"), yes_no(ctx, is_ssl), is_ssl));
    f.insert("multisite".into(), fieldd(&__(ctx, "Is this a multisite?"), yes_no(ctx, false), false));
    f.insert("user_registration".into(), fieldd(&__(ctx, "Can anyone register on this site?"), yes_no(ctx, truthy(&users_can_register)), users_can_register.clone()));
    f.insert("blog_public".into(), fieldd(&__(ctx, "Is this site discouraging search engines?"), yes_no(ctx, !truthy(&blog_public)), blog_public.clone()));
    f.insert(
        "default_comment_status".into(),
        fieldd(
            &__(ctx, "Default comment status"),
            if vs(&comment_status) == "open" { _x(ctx, "Open", "comment status") } else { _x(ctx, "Closed", "comment status") },
            comment_status.clone(),
        ),
    );
    f.insert("environment_type".into(), fieldd(&__(ctx, "Environment type"), env.clone(), env));
    let uc = rf_core::options::get_option(ctx, "user_count");
    let user_count = if uc == Value::Bool(false) { -1 } else { rf_core::php::value_intval(&uc) };
    f.insert("user_count".into(), field(&__(ctx, "User count"), user_count));
    let dotorg = match rf_core::http_api::wp_remote_get(ctx, "https://wordpress.org", rf_core::http_api::HttpArgs { timeout: Some(10.0), ..Default::default() }) {
        Ok(_) => fieldd(&__(ctx, "Communication with WordPress.org"), __(ctx, "WordPress.org is reachable"), "true"),
        Err(e) => fieldd(
            &__(ctx, "Communication with WordPress.org"),
            sprintf(&__(ctx, "Unable to reach WordPress.org at %1$s: %2$s"), &[&php_env::gethostbyname("wordpress.org"), e.get_error_message()]),
            e.get_error_message(),
        ),
    };
    f.insert("dotorg_communication".into(), dotorg);
    json!({"label": __(ctx, "WordPress"), "fields": f})
}

fn get_wp_dropins(ctx: &Ctx) -> Value {
    let descriptions = crate::plugin_api::_get_dropins(ctx);
    let mut f = Map::new();
    for key in crate::plugin_api::get_dropins(ctx).keys() {
        let desc = descriptions.get(key.as_str()).map(|d| d.0.clone()).unwrap_or_default();
        f.insert(sanitize_text_field(ctx, key), fieldd(key, desc, "true"));
    }
    let content = crate::plugin_api::content_dir(ctx).replace(&abspath(ctx), "");
    json!({
        "label": __(ctx, "Drop-ins"),
        "show_count": true,
        "description": sprintf(
            &__(ctx, "Drop-ins are single files, found in the %s directory, that replace or enhance WordPress features in ways that are not possible for traditional plugins."),
            &[&format!("<code>{content}</code>")]
        ),
        "fields": f,
    })
}

fn get_wp_server(ctx: &Ctx) -> Value {
    let arch = php_env::server_architecture();
    let php64 = php_env::PHP_INT_SIZE * 8 == 64;
    let v = rf_theme::util::PHP_VERSION;
    let php_version = format!("{v} {}", if php64 { __(ctx, "(Supports 64bit values)") } else { __(ctx, "(Does not support 64bit values)") });
    let php_debug = if php64 { format!("{v} 64bit") } else { v.to_string() };
    let ini = |k: &str| php_env::ini_get(k).map(|s| json!(s)).unwrap_or(json!(false));
    let mut f = Map::new();
    f.insert(
        "server_architecture".into(),
        fieldd(&__(ctx, "Server architecture"), if arch != "unknown" { arch.clone() } else { __(ctx, "Unable to determine server architecture") }, arch.clone()),
    );
    let software = php_env::SERVER_SOFTWARE.map(str::to_string);
    f.insert(
        "httpd_software".into(),
        fieldd(
            &__(ctx, "Web server"),
            software.clone().unwrap_or_else(|| __(ctx, "Unable to determine what web server software is used")),
            software.unwrap_or_else(|| "unknown".into()),
        ),
    );
    f.insert("php_version".into(), fieldd(&__(ctx, "PHP version"), php_version, php_debug));
    f.insert("php_sapi".into(), fieldd(&__(ctx, "PHP SAPI"), php_env::PHP_SAPI, php_env::PHP_SAPI));
    f.insert("max_input_variables".into(), field(&__(ctx, "PHP max input variables"), ini("max_input_vars")));
    f.insert("time_limit".into(), field(&__(ctx, "PHP time limit"), ini("max_execution_time")));
    // `WP_Site_Health::$php_memory_limit` equals `ini_get( 'memory_limit' )` (no raise: -1).
    f.insert("memory_limit".into(), field(&__(ctx, "PHP memory limit"), ini("memory_limit")));
    f.insert("max_input_time".into(), field(&__(ctx, "Max input time"), ini("max_input_time")));
    f.insert("upload_max_filesize".into(), field(&__(ctx, "Upload max filesize"), ini("upload_max_filesize")));
    f.insert("php_post_max_size".into(), field(&__(ctx, "PHP post max size"), ini("post_max_size")));
    if php_env::function_exists("curl_version") {
        f.insert("curl_version".into(), field(&__(ctx, "cURL version"), format!("{} {}", php_env::CURL_VERSION.0, php_env::CURL_VERSION.1)));
    } else {
        f.insert("curl_version".into(), fieldd(&__(ctx, "cURL version"), __(ctx, "Not available"), "not available"));
    }
    let suhosin = php_env::extension_loaded("suhosin");
    f.insert("suhosin".into(), fieldd(&__(ctx, "Is SUHOSIN installed?"), yes_no(ctx, suhosin), suhosin));
    let imagick = php_env::extension_loaded("imagick");
    f.insert("imagick_availability".into(), fieldd(&__(ctx, "Is the Imagick library available?"), yes_no(ctx, imagick), imagick));
    if php_env::function_exists("opcache_get_status") {
        match php_env::opcache_enabled() {
            None => {
                f.insert("opcode_cache".into(), fieldd(&__(ctx, "Opcode cache"), __(ctx, "Disabled by configuration"), "not available"));
            }
            Some(on) => {
                f.insert("opcode_cache".into(), fieldd(&__(ctx, "Opcode cache"), enabled(ctx, on), on));
            }
        }
    } else {
        f.insert("opcode_cache".into(), fieldd(&__(ctx, "Opcode cache"), __(ctx, "Disabled"), "not available"));
    }
    let pretty = rf_admin::options_screens::got_url_rewrite(ctx);
    f.insert("pretty_permalinks".into(), fieldd(&__(ctx, "Are pretty permalinks supported?"), yes_no(ctx, pretty), pretty));
    let abs = abspath(ctx);
    let htaccess = format!("{abs}.htaccess");
    if std::path::Path::new(&htaccess).is_file() {
        let content = std::fs::read_to_string(&htaccess).unwrap_or_default();
        let re = regex::Regex::new(r"(?is)# BEGIN WordPress[\s\S]+?# END WordPress").expect("regex");
        let custom = !re.replace_all(&content, "").trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']).is_empty();
        let s = if custom {
            sprintf(&__(ctx, "Custom rules have been added to your %s file."), &[".htaccess"])
        } else {
            sprintf(&__(ctx, "Your %s file contains only core WordPress features."), &[".htaccess"])
        };
        f.insert("htaccess_extra_rules".into(), fieldd(&__(ctx, ".htaccess rules"), s, custom));
    }
    let (robots_debug, robots) = if std::path::Path::new(&format!("{abs}robots.txt")).is_file() {
        (true, sprintf(&__(ctx, "Your site is using a static %s file. WordPress cannot dynamically serve one."), &["robots.txt"]))
    } else if pretty {
        (false, sprintf(&__(ctx, "Your site is using the dynamic %s file which is generated by WordPress."), &["robots.txt"]))
    } else {
        (true, sprintf(&__(ctx, "WordPress cannot dynamically serve a %s file due to a lack of rewrite rule support."), &["robots.txt"]))
    };
    f.insert("static_robotstxt_file".into(), fieldd(&__(ctx, "robots.txt"), robots, robots_debug));
    let now = chrono::Utc::now();
    f.insert("current".into(), field(&__(ctx, "Current time"), now.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()));
    f.insert("utc-time".into(), field(&__(ctx, "Current UTC time"), now.format("%A, %d-%b-%y %H:%M:%S UTC").to_string()));
    f.insert("server-time".into(), field(&__(ctx, "Current Server time"), rf_l10n::date::wp_date(ctx, "c", Some(ctx.time()), None)));
    json!({
        "label": __(ctx, "Server"),
        "description": __(ctx, "The options shown below relate to your server setup. If changes are required, you may need your web host&#8217;s assistance."),
        "fields": f,
    })
}

fn get_wp_media(ctx: &Ctx) -> Value {
    let na = __(ctx, "Not available");
    let mut f = Map::new();
    let editor = rf_media::editor::_wp_image_editor_choose(ctx, &Map::new()).map(Value::String).unwrap_or(Value::Bool(false));
    f.insert("image_editor".into(), field(&__(ctx, "Active editor"), editor));
    // `class_exists( 'Imagick' )` and `phpversion( 'imagick' )` are false without the extension.
    f.insert("imagick_module_version".into(), field(&__(ctx, "ImageMagick version number"), na.clone()));
    f.insert("imagemagick_version".into(), field(&__(ctx, "ImageMagick version string"), na.clone()));
    f.insert("imagick_version".into(), field(&__(ctx, "Imagick version"), na.clone()));
    let ini = |k: &str| php_env::ini_get(k).unwrap_or("");
    let file_uploads = ini("file_uploads");
    let effective = rf_media::upload::wp_convert_hr_to_bytes(ini("post_max_size")).min(rf_media::upload::wp_convert_hr_to_bytes(ini("upload_max_filesize")));
    f.insert("file_uploads".into(), fieldd(&__(ctx, "File uploads"), enabled(ctx, !file_uploads.is_empty() && file_uploads != "0"), file_uploads));
    f.insert("post_max_size".into(), field(&__(ctx, "Max size of post data allowed"), ini("post_max_size")));
    f.insert("upload_max_filesize".into(), field(&__(ctx, "Max size of an uploaded file"), ini("upload_max_filesize")));
    f.insert("max_effective_size".into(), field(&__(ctx, "Max effective file size"), size_format(ctx, effective as f64, 0).map(Value::String).unwrap_or(Value::Bool(false))));
    f.insert("max_file_uploads".into(), field(&__(ctx, "Max simultaneous file uploads"), ini("max_file_uploads")));
    let mappings = rf_media::editor::wp_get_image_editor_output_format(ctx, "", "");
    let display = if mappings.is_empty() {
        __(ctx, "No format transforms defined")
    } else {
        mappings.iter().map(|(k, v)| format!("{k} &rarr; {v}")).collect::<Vec<_>>().join(", ")
    };
    let debug = if mappings.is_empty() { "No format transforms defined".to_string() } else { display.clone() };
    f.insert("image_format_transforms".into(), fieldd(&__(ctx, "Image format transforms"), display, debug));
    let gd = php_env::function_exists("gd_info");
    f.insert(
        "gd_version".into(),
        fieldd(&__(ctx, "GD version"), if gd { php_env::GD_VERSION.to_string() } else { na.clone() }, if gd { php_env::GD_VERSION } else { "not available" }),
    );
    if gd {
        let formats: Vec<&str> = [("GIF Create", "GIF"), ("JPEG", "JPEG"), ("PNG", "PNG"), ("WebP", "WebP"), ("BMP", "BMP"), ("AVIF", "AVIF"), ("HEIF", "HEIF"), ("TIFF", "TIFF"), ("XPM", "XPM")]
            .iter()
            .filter(|(k, _)| php_env::GD_SUPPORT.iter().any(|(n, on)| *on && *n == format!("{k} Support")))
            .map(|(_, v)| *v)
            .collect();
        if !formats.is_empty() {
            f.insert("gd_formats".into(), field(&__(ctx, "GD supported file formats"), formats.join(", ")));
        }
    }
    let gs = php_env::ghostscript_version();
    let (gs, gs_debug) = if gs.is_empty() || gs == "0" { (na.clone(), "not available".to_string()) } else { (gs.clone(), gs) };
    f.insert("ghostscript_version".into(), fieldd(&__(ctx, "Ghostscript version"), gs, gs_debug));
    json!({"label": __(ctx, "Media Handling"), "fields": f})
}

/// `(version string, debug string)` for a plugin/theme version + author pair.
fn version_strings(ctx: &Ctx, version: &str, author: &str, undefined_debug: &str) -> (String, String) {
    let empty = |s: &str| s.is_empty() || s == "0";
    let mut s = __(ctx, "No version or author information is available.");
    let mut d = undefined_debug.to_string();
    if !empty(version) && !empty(author) {
        s = sprintf(&__(ctx, "Version %1$s by %2$s"), &[version, author]);
        d = format!("version: {version}, author: {author}");
    } else {
        if !empty(author) {
            s = sprintf(&__(ctx, "By %s"), &[author]);
            d = format!("author: {author}, version: (undefined)");
        }
        if !empty(version) {
            s = sprintf(&__(ctx, "Version %s"), &[version]);
            d = format!("author: (undefined), version: {version}");
        }
    }
    (s, d)
}

fn get_wp_mu_plugins(ctx: &Ctx) -> Value {
    let mut f = Map::new();
    for (_, p) in crate::plugin_api::get_mu_plugins(ctx) {
        let ds = |k: &str| crate::plugin_api::ds(&p, k);
        let (s, d) = version_strings(ctx, &ds("Version"), &ds("Author"), "author: (undefined), version: (undefined)");
        f.insert(sanitize_text_field(ctx, &ds("Name")), fieldd(&ds("Name"), s, d));
    }
    json!({"label": __(ctx, "Must Use Plugins"), "show_count": true, "fields": f})
}

fn get_wp_paths_sizes(ctx: &Ctx) -> Value {
    let loading = __(ctx, "Loading&hellip;");
    let sz = |label: &str| fieldd(label, loading.clone(), "loading...");
    let mut f = Map::new();
    f.insert("wordpress_path".into(), field(&__(ctx, "WordPress directory location"), abspath(ctx).trim_end_matches(['/', '\\']).to_string()));
    f.insert("wordpress_size".into(), sz(&__(ctx, "WordPress directory size")));
    f.insert("uploads_path".into(), field(&__(ctx, "Uploads directory location"), rf_models::attachments::wp_upload_dir(ctx, None, true).basedir));
    f.insert("uploads_size".into(), sz(&__(ctx, "Uploads directory size")));
    f.insert("themes_path".into(), field(&__(ctx, "Themes directory location"), rf_theme::dirs::get_theme_root(ctx, "")));
    f.insert("themes_size".into(), sz(&__(ctx, "Themes directory size")));
    f.insert("plugins_path".into(), field(&__(ctx, "Plugins directory location"), crate::plugin_api::plugin_dir(ctx)));
    f.insert("plugins_size".into(), sz(&__(ctx, "Plugins directory size")));
    f.insert("fonts_path".into(), field(&__(ctx, "Fonts directory location"), rf_models::posts::site_editor::wp_get_font_dir(ctx).basedir));
    f.insert("fonts_size".into(), sz(&__(ctx, "Fonts directory size")));
    f.insert("database_size".into(), sz(&__(ctx, "Database size")));
    f.insert("total_size".into(), sz(&__(ctx, "Total installation size")));
    json!({"label": __(ctx, "Directories and Sizes"), "fields": f})
}

/// The auto-update item for an update transient entry (or the PHP fallback array).
fn transient_item(transient: &Value, key: &str, fallback: Value) -> Value {
    for bucket in ["response", "no_update"] {
        if let Some(v) = transient.get(bucket).and_then(|b| b.get(key)) {
            return v.clone();
        }
    }
    fallback
}

fn auto_update_enabled(ctx: &Ctx, ty: &str, key: &str, item: Value, auto_updates: &[String]) -> bool {
    let forced = crate::themes_screen::wp_is_auto_update_forced_for_item(ctx, ty, Value::Null, item);
    if forced.is_null() { auto_updates.iter().any(|a| a == key) } else { rf_core::php::truthy(&forced) }
}

fn site_option_list(ctx: &Ctx, name: &str) -> Vec<String> {
    match rf_core::options::get_site_option(ctx, name, json!([])) {
        Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Value::Object(o) => o.values().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    }
}

fn plugins_raw_data(ctx: &Ctx) -> (Map<String, Value>, Map<String, Value>) {
    let plugins = crate::plugin_api::get_plugins(ctx, "");
    let updates = crate::update_core_screen::get_plugin_updates(ctx);
    let transient = rf_core::options::get_site_transient(ctx, "update_plugins");
    let auto_enabled = crate::plugins_screen::wp_is_auto_update_enabled_for_type(ctx, "plugin");
    let auto_updates = if auto_enabled { site_option_list(ctx, "auto_update_plugins") } else { Vec::new() };
    let (mut active, mut inactive) = (Map::new(), Map::new());
    for (path, plugin) in &plugins {
        let ds = |k: &str| crate::plugin_api::ds(plugin, k);
        let (mut s, mut d) = version_strings(ctx, &ds("Version"), &ds("Author"), "author: (undefined), version: (undefined)");
        if let Some((_, _, u)) = updates.iter().find(|(k, _, _)| k == path) {
            let nv = u.get("new_version").map(vs).unwrap_or_default();
            s.push_str(&format!(" {}", sprintf(&__(ctx, "(Latest version: %s)"), &[&nv])));
            d.push_str(&format!(" (latest version: {nv})"));
        }
        if auto_enabled {
            let mut fallback = json!({
                "id": path, "slug": "", "plugin": path, "new_version": "", "url": "", "package": "",
                "icons": [], "banners": [], "banners_rtl": [], "tested": "", "requires_php": "", "compatibility": {},
            });
            for (k, v) in plugin {
                fallback[k] = v.clone();
            }
            let item = transient_item(&transient, path, fallback);
            let on = auto_update_enabled(ctx, "plugin", path, item, &auto_updates);
            let label = if on { __(ctx, "Auto-updates enabled") } else { __(ctx, "Auto-updates disabled") };
            let label = vs(&apply_filters(ctx, "plugin_auto_update_debug_string", json!(label), &[json!(path), Value::Object(plugin.clone()), json!(on)]));
            s.push_str(&format!(" | {label}"));
            d.push_str(&format!(", {label}"));
        }
        let target = if crate::plugin_api::is_plugin_active(ctx, path) { &mut active } else { &mut inactive };
        target.insert(sanitize_text_field(ctx, &ds("Name")), fieldd(&ds("Name"), s, d));
    }
    (active, inactive)
}

fn theme_author(ctx: &Ctx, t: &rf_theme::theme::WpTheme) -> String {
    let author = vs(&t.display(ctx, "Author", true, true));
    rf_formatting::kses::wp_kses(ctx, &author, rf_formatting::kses::AllowedHtml::Html(&json!({})), &[])
}

fn theme_auto_update(ctx: &Ctx, t: &rf_theme::theme::WpTheme, transient: &Value, auto_updates: &[String], on_label: &str, off_label: &str) -> String {
    let slug = t.get_stylesheet();
    let fallback = json!({"theme": slug, "new_version": t.get_str(ctx, "Version"), "url": "", "package": "", "requires": "", "requires_php": ""});
    let item = transient_item(transient, slug, fallback);
    let on = auto_update_enabled(ctx, "theme", slug, item, auto_updates);
    let label = if on { __(ctx, on_label) } else { __(ctx, off_label) };
    vs(&apply_filters(ctx, "theme_auto_update_debug_string", json!(label), &[json!(slug), json!(on)]))
}

fn theme_update_version(updates: &[(String, std::rc::Rc<rf_theme::theme::WpTheme>, Value)], slug: &str) -> Option<String> {
    updates.iter().find(|(k, _, _)| k == slug).map(|(_, _, u)| u.get("new_version").map(vs).unwrap_or_default())
}

fn get_wp_active_theme(ctx: &Ctx) -> Value {
    let features: Vec<String> = rf_theme::supports::theme_features(ctx).keys().cloned().collect();
    let theme = rf_theme::themes::wp_get_theme(ctx, "", "");
    let updates = crate::update_core_screen::get_theme_updates(ctx);
    let transient = rf_core::options::get_site_transient(ctx, "update_themes");
    let auto_enabled = crate::plugins_screen::wp_is_auto_update_enabled_for_type(ctx, "theme");
    let auto_updates = if auto_enabled { site_option_list(ctx, "auto_update_themes") } else { Vec::new() };
    let mut version = theme.get_str(ctx, "Version");
    let mut version_debug = version.clone();
    if let Some(nv) = theme_update_version(&updates, theme.get_stylesheet()) {
        version.push_str(&format!(" {}", sprintf(&__(ctx, "(Latest version: %s)"), &[&nv])));
        version_debug.push_str(&format!(" (latest version: {nv})"));
    }
    let author_uri = vs(&theme.display(ctx, "AuthorURI", true, true));
    let parent_name = theme.parent().map(|p| p.get_str(ctx, "Name")).unwrap_or_default();
    let (parent, parent_debug) = if !parent_name.is_empty() && parent_name != "0" {
        (sprintf(&__(ctx, "%1$s (%2$s)"), &[&parent_name, theme.get_template()]), format!("{parent_name} ({})", theme.get_template()))
    } else {
        (__(ctx, "None"), "none".to_string())
    };
    let mut f = Map::new();
    f.insert("name".into(), field(&__(ctx, "Name"), sprintf(&__(ctx, "%1$s (%2$s)"), &[&theme.get_str(ctx, "Name"), theme.get_stylesheet()])));
    f.insert("version".into(), fieldd(&__(ctx, "Version"), version, version_debug));
    f.insert("author".into(), field(&__(ctx, "Author"), theme_author(ctx, &theme)));
    let has_uri = !author_uri.is_empty() && author_uri != "0";
    f.insert(
        "author_website".into(),
        fieldd(&__(ctx, "Author website"), if has_uri { author_uri.clone() } else { __(ctx, "Undefined") }, if has_uri { author_uri } else { "(undefined)".into() }),
    );
    f.insert("parent_theme".into(), fieldd(&__(ctx, "Parent theme"), parent, parent_debug));
    f.insert("theme_features".into(), field(&__(ctx, "Theme features"), features.join(", ")));
    f.insert("theme_path".into(), field(&__(ctx, "Theme directory location"), theme.get_stylesheet_directory()));
    if auto_enabled {
        let s = theme_auto_update(ctx, &theme, &transient, &auto_updates, "Enabled", "Disabled");
        f.insert("auto_update".into(), fieldd(&__(ctx, "Auto-updates"), s.clone(), s));
    }
    json!({"label": __(ctx, "Active Theme"), "fields": f})
}

fn get_wp_parent_theme(ctx: &Ctx) -> Value {
    let updates = crate::update_core_screen::get_theme_updates(ctx);
    let transient = rf_core::options::get_site_transient(ctx, "update_themes");
    let auto_enabled = crate::plugins_screen::wp_is_auto_update_enabled_for_type(ctx, "theme");
    let auto_updates = if auto_enabled { site_option_list(ctx, "auto_update_themes") } else { Vec::new() };
    let mut f = Map::new();
    if let Some(parent) = rf_theme::themes::wp_get_theme(ctx, "", "").parent() {
        let mut version = parent.get_str(ctx, "Version");
        let mut version_debug = version.clone();
        if let Some(nv) = theme_update_version(&updates, parent.get_stylesheet()) {
            version.push_str(&format!(" {}", sprintf(&__(ctx, "(Latest version: %s)"), &[&nv])));
            version_debug.push_str(&format!(" (latest version: {nv})"));
        }
        let author_uri = vs(&parent.display(ctx, "AuthorURI", true, true));
        let has_uri = !author_uri.is_empty() && author_uri != "0";
        f.insert("name".into(), field(&__(ctx, "Name"), sprintf(&__(ctx, "%1$s (%2$s)"), &[&parent.get_str(ctx, "Name"), parent.get_stylesheet()])));
        f.insert("version".into(), fieldd(&__(ctx, "Version"), version, version_debug));
        f.insert("author".into(), field(&__(ctx, "Author"), theme_author(ctx, &parent)));
        f.insert(
            "author_website".into(),
            fieldd(&__(ctx, "Author website"), if has_uri { author_uri.clone() } else { __(ctx, "Undefined") }, if has_uri { author_uri } else { "(undefined)".into() }),
        );
        f.insert("theme_path".into(), field(&__(ctx, "Theme directory location"), parent.get_template_directory()));
        if auto_enabled {
            let s = theme_auto_update(ctx, &parent, &transient, &auto_updates, "Enabled", "Disabled");
            f.insert("auto_update".into(), fieldd(&__(ctx, "Auto-update"), s.clone(), s));
        }
    }
    json!({"label": __(ctx, "Parent Theme"), "fields": f})
}

fn get_wp_themes_inactive(ctx: &Ctx) -> Value {
    let active = rf_theme::themes::wp_get_theme(ctx, "", "");
    let parent = active.parent();
    let updates = crate::update_core_screen::get_theme_updates(ctx);
    let transient = rf_core::options::get_site_transient(ctx, "update_themes");
    let auto_enabled = crate::plugins_screen::wp_is_auto_update_enabled_for_type(ctx, "theme");
    let auto_updates = if auto_enabled { site_option_list(ctx, "auto_update_themes") } else { Vec::new() };
    let mut f = Map::new();
    for (slug, theme) in rf_theme::themes::wp_get_themes(ctx, &Default::default()) {
        if active.get_stylesheet() == slug || parent.as_ref().is_some_and(|p| p.get_stylesheet() == slug) {
            continue;
        }
        let version = theme.get_str(ctx, "Version");
        let author = theme_author(ctx, &theme);
        let (mut s, mut d) = version_strings(ctx, &version, &author, "undefined");
        if let Some(nv) = theme_update_version(&updates, &slug) {
            s.push_str(&format!(" {}", sprintf(&__(ctx, "(Latest version: %s)"), &[&nv])));
            d.push_str(&format!(" (latest version: {nv})"));
        }
        if auto_enabled {
            let label = theme_auto_update(ctx, &theme, &transient, &auto_updates, "Auto-updates enabled", "Auto-updates disabled");
            s.push_str(&format!(" | {label}"));
            d.push_str(&format!(", {label}"));
        }
        let name = theme.get_str(ctx, "Name");
        f.insert(sanitize_text_field(ctx, &name), json!({"label": sprintf(&__(ctx, "%1$s (%2$s)"), &[&name, &slug]), "value": s, "debug": d}));
    }
    json!({"label": __(ctx, "Inactive Themes"), "show_count": true, "fields": f})
}

/// A boolean wp-config constant as PHP's `bool` (defaults from `wp_initial_constants()`).
fn const_bool(ctx: &Ctx, name: &str, default: bool) -> bool {
    ctx.constant_bool(name, default)
}

fn get_wp_constants(ctx: &Ctx) -> Value {
    let undefined = __(ctx, "Undefined");
    let tri = |name: &str| -> (String, String) {
        match ctx.constant(name) {
            Some(v) => {
                let on = rf_core::php::truthy(&v);
                (enabled(ctx, on), if on { "true".into() } else { "false".into() })
            }
            None => (undefined.clone(), "undefined".into()),
        }
    };
    let debug_log = ctx.constant("WP_DEBUG_LOG");
    // wp-config strings keep their value; `true`/`false` are stored as "1"/"".
    let debug_log_bool = debug_log.as_ref().is_some_and(rf_core::php::truthy);
    let wp_debug_log_value = if debug_log_bool { __(ctx, "Enabled") } else { __(ctx, "Disabled") };
    let (concat, concat_d) = tri("CONCATENATE_SCRIPTS");
    let (cs, cs_d) = tri("COMPRESS_SCRIPTS");
    let (ccss, ccss_d) = tri("COMPRESS_CSS");
    let (env, env_d) = match ctx.constant("WP_ENVIRONMENT_TYPE") {
        Some(v) => {
            let s = vs(&v);
            (if s.is_empty() || s == "0" { __(ctx, "Empty value") } else { s.clone() }, Value::String(s))
        }
        None => (undefined.clone(), json!("undefined")),
    };
    let (collate, collate_d) = match ctx.constant("DB_COLLATE") {
        Some(v) => {
            let s = vs(&v);
            (if s.is_empty() || s == "0" { __(ctx, "Empty value") } else { s.clone() }, Value::String(s))
        }
        None => (undefined.clone(), json!("undefined")),
    };
    let opt_const = |name: &str| ctx.constant(name).map(|v| vs(&v));
    let mem = opt_const("WP_MEMORY_LIMIT").unwrap_or_else(|| "40M".into());
    let max_mem = opt_const("WP_MAX_MEMORY_LIMIT").unwrap_or_else(|| {
        let cur = php_env::ini_get("memory_limit").unwrap_or("");
        let n = rf_media::upload::wp_convert_hr_to_bytes(cur);
        if n == -1 || n > 268_435_456 { cur.to_string() } else { "256M".into() }
    });
    let dev_mode = opt_const("WP_DEVELOPMENT_MODE").unwrap_or_default();
    let trash = ctx.constant("EMPTY_TRASH_DAYS").map(|v| rf_core::php::value_intval(&v)).unwrap_or(30);
    let mut f = Map::new();
    f.insert("ABSPATH".into(), private("ABSPATH", abspath(ctx)));
    for name in ["WP_HOME", "WP_SITEURL"] {
        let v = opt_const(name);
        f.insert(name.into(), fieldd(name, v.clone().unwrap_or_else(|| undefined.clone()), v.unwrap_or_else(|| "undefined".into())));
    }
    f.insert("WP_CONTENT_DIR".into(), field("WP_CONTENT_DIR", crate::plugin_api::content_dir(ctx)));
    f.insert("WP_PLUGIN_DIR".into(), field("WP_PLUGIN_DIR", crate::plugin_api::plugin_dir(ctx)));
    f.insert("WP_MEMORY_LIMIT".into(), field("WP_MEMORY_LIMIT", mem));
    f.insert("WP_MAX_MEMORY_LIMIT".into(), field("WP_MAX_MEMORY_LIMIT", max_mem));
    for (name, default) in [("WP_DEBUG", false), ("WP_DEBUG_DISPLAY", true)] {
        let b = const_bool(ctx, name, default);
        f.insert(name.into(), fieldd(name, enabled(ctx, b), b));
    }
    f.insert("WP_DEBUG_LOG".into(), fieldd("WP_DEBUG_LOG", wp_debug_log_value, debug_log_bool));
    for (name, default) in [("SCRIPT_DEBUG", false), ("WP_CACHE", false)] {
        let b = const_bool(ctx, name, default);
        f.insert(name.into(), fieldd(name, enabled(ctx, b), b));
    }
    f.insert("CONCATENATE_SCRIPTS".into(), fieldd("CONCATENATE_SCRIPTS", concat, concat_d));
    f.insert("COMPRESS_SCRIPTS".into(), fieldd("COMPRESS_SCRIPTS", cs, cs_d));
    f.insert("COMPRESS_CSS".into(), fieldd("COMPRESS_CSS", ccss, ccss_d));
    f.insert("WP_ENVIRONMENT_TYPE".into(), fieldd("WP_ENVIRONMENT_TYPE", env, env_d));
    f.insert(
        "WP_DEVELOPMENT_MODE".into(),
        fieldd("WP_DEVELOPMENT_MODE", if dev_mode.is_empty() || dev_mode == "0" { __(ctx, "Disabled") } else { dev_mode.clone() }, dev_mode),
    );
    let charset = opt_const("DB_CHARSET");
    f.insert("DB_CHARSET".into(), fieldd("DB_CHARSET", charset.clone().unwrap_or_else(|| undefined.clone()), charset.unwrap_or_else(|| "undefined".into())));
    f.insert("DB_COLLATE".into(), fieldd("DB_COLLATE", collate, collate_d));
    f.insert("EMPTY_TRASH_DAYS".into(), fieldd("EMPTY_TRASH_DAYS", if trash != 0 { json!(trash) } else { json!(__(ctx, "Empty value")) }, trash));
    json!({
        "label": __(ctx, "WordPress Constants"),
        "description": __(ctx, "These settings alter where and how parts of WordPress are loaded."),
        "fields": f,
    })
}

/// `WP_Debug_Data::get_mysql_var()`.
pub fn get_mysql_var(ctx: &Ctx, var: &str) -> Value {
    // `$wpdb->prepare( 'SHOW VARIABLES LIKE %s', $mysql_var )` (SHOW is not preparable).
    let sql = format!("SHOW VARIABLES LIKE '{}'", var.replace('\\', "\\\\").replace('\'', "\\'"));
    match ctx.db().get_row(&sql, ()) {
        Ok(Some(row)) if row.0.contains_key("Value") => row.0.get("Value").cloned().flatten().map(Value::String).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn get_wp_database(ctx: &Ctx) -> Value {
    let cfg = ctx.cfg();
    let server = ctx.db().get_var("SELECT VERSION()", ()).ok().flatten().map(Value::String).unwrap_or(Value::Null);
    let charset = cfg.db_charset.clone();
    let collate = if cfg.db_collate.is_empty() && charset == "utf8mb4" { "utf8mb4_unicode_520_ci".to_string() } else { cfg.db_collate.clone() };
    let host = ctx.constant("DB_HOST").map(|v| vs(&v)).unwrap_or_else(|| cfg.db_host.clone());
    let mut f = Map::new();
    f.insert("extension".into(), field(&__(ctx, "Database Extension"), "mysqli"));
    f.insert("server_version".into(), field(&__(ctx, "Server version"), server));
    f.insert("client_version".into(), field(&__(ctx, "Client version"), php_env::mysql_client_info()));
    f.insert("database_user".into(), private(&__(ctx, "Database username"), cfg.db_user.clone()));
    f.insert("database_host".into(), private(&__(ctx, "Database host"), host));
    f.insert("database_name".into(), private(&__(ctx, "Database name"), cfg.db_name.clone()));
    f.insert("database_prefix".into(), private(&__(ctx, "Table prefix"), cfg.table_prefix.clone()));
    f.insert("database_charset".into(), private(&__(ctx, "Database charset"), charset));
    f.insert("database_collate".into(), private(&__(ctx, "Database collation"), collate));
    f.insert("max_allowed_packet".into(), field(&__(ctx, "Max allowed packet size"), get_mysql_var(ctx, "max_allowed_packet")));
    f.insert("max_connections".into(), field(&__(ctx, "Max connections number"), get_mysql_var(ctx, "max_connections")));
    json!({"label": __(ctx, "Database"), "fields": f})
}

fn get_wp_filesystem(ctx: &Ctx) -> Value {
    let w = |p: &str| php_env::is_writable(p);
    let font_dir = rf_models::posts::site_editor::wp_get_font_dir(ctx).basedir;
    let fonts_exist = std::path::Path::new(&font_dir).exists();
    let upload = rf_models::attachments::wp_upload_dir(ctx, None, true).basedir;
    let row = |label: &str, ok: bool| fieldd(label, if ok { __(ctx, "Writable") } else { __(ctx, "Not writable") }, if ok { "writable" } else { "not writable" });
    let mut f = Map::new();
    f.insert("wordpress".into(), row(&__(ctx, "The main WordPress directory"), w(&abspath(ctx))));
    f.insert("wp-content".into(), row(&__(ctx, "The wp-content directory"), w(&crate::plugin_api::content_dir(ctx))));
    f.insert("uploads".into(), row(&__(ctx, "The uploads directory"), w(&upload)));
    f.insert("plugins".into(), row(&__(ctx, "The plugins directory"), w(&crate::plugin_api::plugin_dir(ctx))));
    let template = rf_theme::dirs::get_template(ctx);
    f.insert("themes".into(), row(&__(ctx, "The themes directory"), w(&rf_theme::dirs::get_theme_root(ctx, &template))));
    f.insert(
        "fonts".into(),
        if fonts_exist {
            row(&__(ctx, "The fonts directory"), w(&font_dir))
        } else {
            fieldd(&__(ctx, "The fonts directory"), __(ctx, "Does not exist"), "does not exist")
        },
    );
    let mu = crate::plugin_api::mu_plugin_dir(ctx);
    if std::path::Path::new(&mu).is_dir() {
        f.insert("mu-plugins".into(), row(&__(ctx, "The must use plugins directory"), w(&mu)));
    }
    json!({
        "label": __(ctx, "Filesystem Permissions"),
        "description": __(ctx, "Shows whether WordPress is able to write to the directories it needs access to."),
        "fields": f,
    })
}

fn is_empty_php(v: &Value) -> bool {
    !rf_core::php::truthy(v)
}

/// PHP's string conversion of a scalar field value (`esc_html()` / `sprintf( '%s' )`).
fn scalar(v: &Value) -> String {
    match v {
        Value::Bool(true) => "1".into(),
        Value::Bool(false) | Value::Null => String::new(),
        other => vs(other),
    }
}

/// `WP_Debug_Data::format( $info_array, $data_type )`.
pub fn format(info: &Map<String, Value>, data_type: &str) -> String {
    let mut out = String::from("`\n");
    for (section, details) in info {
        let fields = details.get("fields").cloned().unwrap_or(Value::Null);
        if is_empty_php(&fields) || details.get("private").is_some_and(rf_core::php::truthy) {
            continue;
        }
        let label = if data_type == "debug" { section.clone() } else { details.get("label").map(scalar).unwrap_or_default() };
        let entries = crate::plugin_api::php_entries(&fields);
        let count = if details.get("show_count").is_some_and(rf_core::php::truthy) { format!(" ({})", entries.len()) } else { String::new() };
        out.push_str(&format!("### {label}{count} ###\n\n"));
        for (name, field) in entries {
            if field.get("private") == Some(&Value::Bool(true)) {
                continue;
            }
            let data = match field.get("debug") {
                Some(d) if data_type == "debug" && !d.is_null() => d.clone(),
                _ => field.get("value").cloned().unwrap_or(Value::Null),
            };
            let value = match &data {
                Value::Array(_) | Value::Object(_) => {
                    let mut s = String::new();
                    for (k, v) in crate::plugin_api::php_entries(&data) {
                        s.push_str(&format!("\n\t{k}: {}", scalar(&v)));
                    }
                    s
                }
                Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
                v if is_empty_php(v) && scalar(v) != "0" => "undefined".into(),
                v => scalar(v),
            };
            let label = if data_type == "debug" { name } else { field.get("label").map(scalar).unwrap_or_default() };
            out.push_str(&format!("{label}: {value}\n"));
        }
        out.push('\n');
    }
    out.push('`');
    out
}

/// The Info tab (`wp-admin/site-health-info.php`).
pub fn site_health_info_tab(ctx: &Ctx) {
    wp_admin_notice(ctx, &__(ctx, "The Site Health check requires JavaScript."), &NoticeArgs { kind: "error".into(), additional_classes: vec!["hide-if-js".into()], ..Default::default() });
    e(ctx, "\n<div class=\"health-check-body health-check-debug-tab hide-if-no-js\">\n\t");
    check_for_updates(ctx);
    let info = debug_data(ctx);
    e(ctx, "\n\t<h2>\n\t\t");
    e(ctx, &__(ctx, "Site Health Info"));
    e(ctx, "\t</h2>\n\n\t<p>\n\t\t");
    printf(
        ctx,
        &__(ctx, "This page can show you every detail about the configuration of your WordPress website. For any improvements that could be made, see the <a href=\"%s\">Site Health Status</a> page."),
        &[&esc_url(ctx, &admin_url(ctx, "site-health.php"))],
    );
    e(ctx, "\t</p>\n\t<p>\n\t\t");
    e(ctx, &__(ctx, "If you want to export a handy list of all the information on this page, you can use the button below to copy it to the clipboard. You can then paste it in a text file and save it to your device, or paste it in an email exchange with a support engineer or theme/plugin developer for example."));
    e(ctx, "\t</p>\n\n\t<div class=\"site-health-copy-buttons\">\n\t\t<div class=\"copy-button-wrapper\">\n\t\t\t<button type=\"button\" class=\"button copy-button\" data-clipboard-text=\"");
    e(ctx, &esc_attr(ctx, &format(&info, "debug")));
    e(ctx, "\">\n\t\t\t\t");
    e(ctx, &__(ctx, "Copy site info to clipboard"));
    e(ctx, "\t\t\t</button>\n\t\t\t<span class=\"success hidden\" aria-hidden=\"true\">");
    e(ctx, &__(ctx, "Copied!"));
    e(ctx, "</span>\n\t\t</div>\n\t</div>\n\n\t<div id=\"health-check-debug\" class=\"health-check-accordion\">\n\n\t\t");
    let sizes = ["uploads_size", "themes_size", "plugins_size", "fonts_size", "wordpress_size", "database_size", "total_size"];
    for (section, details) in &info {
        let fields = details.get("fields").cloned().unwrap_or(Value::Null);
        if is_empty_php(&fields) {
            continue;
        }
        let entries = crate::plugin_api::php_entries(&fields);
        let sec = esc_attr(ctx, section);
        e(ctx, "\t\t\t<h3 class=\"health-check-accordion-heading\">\n\t\t\t\t<button id=\"health-check-section-");
        e(ctx, &sec);
        e(ctx, "\" aria-expanded=\"false\" class=\"health-check-accordion-trigger\" aria-controls=\"health-check-accordion-block-");
        e(ctx, &sec);
        e(ctx, "\" type=\"button\">\n\t\t\t\t\t<span class=\"title\">\n\t\t\t\t\t\t");
        e(ctx, &esc_html(ctx, &details.get("label").map(scalar).unwrap_or_default()));
        e(ctx, "\t\t\t\t\t\t");
        if details.get("show_count").is_some_and(rf_core::php::truthy) {
            e(ctx, &format!("({})", number_format_i18n(ctx, entries.len() as i64)));
        }
        e(ctx, "\t\t\t\t\t</span>\n\t\t\t\t\t");
        if section == "wp-paths-sizes" {
            e(ctx, "\t\t\t\t\t\t<span class=\"health-check-wp-paths-sizes spinner\"></span>\n\t\t\t\t\t\t");
        }
        e(ctx, "\t\t\t\t\t<span class=\"icon\"></span>\n\t\t\t\t</button>\n\t\t\t</h3>\n\n\t\t\t<div id=\"health-check-accordion-block-");
        e(ctx, &sec);
        e(ctx, "\" class=\"health-check-accordion-panel\" hidden=\"hidden\">\n\t\t\t\t");
        if let Some(desc) = details.get("description").filter(|d| !is_empty_php(d)) {
            e(ctx, &format!("<p>{}</p>", scalar(desc)));
        }
        e(ctx, "\t\t\t\t<table class=\"widefat striped health-check-table\">\n\t\t\t\t\t<tbody>\n\t\t\t\t\t");
        for (name, field) in entries {
            let value = field.get("value").cloned().unwrap_or(Value::Null);
            let values = match &value {
                Value::Array(_) | Value::Object(_) => {
                    let mut s = String::from("<ul>");
                    for (k, v) in crate::plugin_api::php_entries(&value) {
                        s.push_str(&format!("<li>{}: {}</li>", esc_html(ctx, &k), esc_html(ctx, &scalar(&v))));
                    }
                    s + "</ul>"
                }
                v => esc_html(ctx, &scalar(v)),
            };
            let label = esc_html(ctx, &field.get("label").map(scalar).unwrap_or_default());
            if sizes.contains(&name.as_str()) {
                e(ctx, &format!("<tr><th scope=\"row\">{label}</th><td class=\"{}\">{values}</td></tr>", esc_attr(ctx, &name)));
            } else {
                e(ctx, &format!("<tr><th scope=\"row\">{label}</th><td>{values}</td></tr>"));
            }
        }
        e(ctx, "\t\t\t\t\t</tbody>\n\t\t\t\t</table>\n\t\t\t</div>\n\t\t");
    }
    e(ctx, "\t</div>\n</div>\n");
}

/// The directory and database sizes of `WP_REST_Site_Health_Controller::get_directory_sizes()`
/// (`WP_Debug_Data::get_sizes()` without the deprecation notice), for rf-rest-site's
/// `SiteHealthBackend::get_sizes`.
pub fn get_sizes(ctx: &Ctx) -> Map<String, Value> {
    let size_db: i64 = ctx
        .db()
        .get_results("SHOW TABLE STATUS", ())
        .map(|rows| rows.iter().map(|r| r.s("Data_length").parse::<i64>().unwrap_or(0) + r.s("Index_length").parse::<i64>().unwrap_or(0)).sum())
        .unwrap_or(0);
    let abs = abspath(ctx);
    let paths: Vec<(&str, String)> = vec![
        ("wordpress_size", abs.trim_end_matches(['/', '\\']).to_string()),
        ("themes_size", rf_theme::dirs::get_theme_root(ctx, "")),
        ("plugins_size", crate::plugin_api::plugin_dir(ctx)),
        ("uploads_size", rf_models::attachments::wp_upload_dir(ctx, None, false).basedir),
        ("fonts_size", rf_models::posts::site_editor::wp_get_font_dir(ctx).basedir),
    ];
    let exclude: Vec<String> = paths.iter().skip(1).map(|(_, p)| p.clone()).collect();
    let mut total: Option<i64> = Some(0);
    let mut all = Map::new();
    for (name, path) in &paths {
        if !std::path::Path::new(path).is_dir() {
            all.insert((*name).into(), json!({"path": path, "raw": 0, "size": __(ctx, "The directory does not exist."), "debug": "directory not found"}));
            continue;
        }
        let ex: &[String] = if *name == "wordpress_size" { &exclude } else { &[] };
        match recurse_dirsize(path, ex) {
            Some(size) => {
                total = total.map(|t| t + size);
                let s = size_format(ctx, size as f64, 2).unwrap_or_default();
                all.insert((*name).into(), json!({"path": path, "raw": size, "size": s, "debug": format!("{s} ({size} bytes)")}));
            }
            None => {
                total = None;
                all.insert(
                    (*name).into(),
                    json!({"path": path, "raw": 0, "size": __(ctx, "The size cannot be calculated. The directory is not accessible. Usually caused by invalid permissions."), "debug": "not accessible"}),
                );
            }
        }
    }
    if size_db > 0 {
        let s = size_format(ctx, size_db as f64, 2).unwrap_or_default();
        all.insert("database_size".into(), json!({"raw": size_db, "size": s, "debug": format!("{s} ({size_db} bytes)")}));
    } else {
        all.insert("database_size".into(), json!({"size": __(ctx, "Not available"), "debug": "not available"}));
    }
    match total {
        Some(t) if size_db > 0 => {
            let t = t + size_db;
            let s = size_format(ctx, t as f64, 2).unwrap_or_default();
            all.insert("total_size".into(), json!({"raw": t, "size": s, "debug": format!("{s} ({t} bytes)")}));
        }
        _ => {
            all.insert(
                "total_size".into(),
                json!({"size": __(ctx, "Total size is not available. Some errors were encountered when determining the size of your installation."), "debug": "not available"}),
            );
        }
    }
    all
}

/// `recurse_dirsize()` (no transient cache): `None` when a directory cannot be read.
pub fn recurse_dirsize(dir: &str, exclude: &[String]) -> Option<i64> {
    let dir = dir.trim_end_matches('/');
    if exclude.iter().any(|e| e.trim_end_matches('/') == dir) {
        return Some(0);
    }
    let rd = std::fs::read_dir(dir).ok()?;
    let mut size = 0i64;
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "." || name == ".." {
            continue;
        }
        let path = format!("{dir}/{name}");
        let meta = std::fs::metadata(&path).ok();
        if meta.as_ref().is_some_and(|m| m.is_file()) {
            size += meta.map(|m| m.len() as i64).unwrap_or(0);
        } else if meta.as_ref().is_some_and(|m| m.is_dir()) {
            size += recurse_dirsize(&path, exclude)?;
        }
    }
    Some(size)
}
