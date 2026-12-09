//! Port of `wp-admin/includes/translation-install.php` for the installer screens.
//!
//! RustFolio has no network access to the WordPress.org translations API: `translations_api()`
//! only returns what a `translations_api` filter supplies (the API's pre-filter in PHP) and
//! otherwise fails exactly like PHP does when api.wordpress.org is unreachable — so the
//! language chooser of setup-config.php / install.php is skipped ("Deliberately fall
//! through if we can't reach the translations API") unless a plugin or the integrator hooks
//! `translations_api` with a list of translations. Language packs are never downloaded:
//! [`wp_download_language_pack`] succeeds only for languages already installed in
//! `WP_LANG_DIR`.

use crate::common::{__, esc_attr, esc_html, wp_is_file_mod_allowed};
use rf_core::hooks::apply_filters;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value, json};

/// `translations_api( $type, $args )`: the `translations_api` pre-filter result, else the
/// "unexpected error" `WP_Error` PHP returns when the HTTP request fails; then the
/// `translations_api_result` filter. `Err` = `WP_Error` (its message).
pub fn translations_api(ctx: &Ctx, type_: &str, args: Value) -> Result<Value, String> {
    let res = apply_filters(
        ctx,
        "translations_api",
        Value::Bool(false),
        &[json!(type_), args.clone()],
    );
    let res = if res == Value::Bool(false) {
        // The HTTP request is never made (no network access): PHP's error for a failed request.
        let msg = crate::common::sprintf(
            &__(
                ctx,
                "An unexpected error occurred. Something may be wrong with WordPress.org or this server&#8217;s configuration. If you continue to have problems, please try the <a href=\"%s\">support forums</a>.",
            ),
            &[&__(ctx, "https://wordpress.org/support/forums/")],
        );
        json!({ "rf_wp_error": { "code": "translations_api_failed", "message": msg } })
    } else {
        res
    };
    let res = apply_filters(ctx, "translations_api_result", res, &[json!(type_), args]);
    match res.get("rf_wp_error") {
        Some(e) => Err(to_php_string(e.get("message").unwrap_or(&Value::Null))),
        None => Ok(res),
    }
}

/// `wp_get_available_translations()`: translations keyed by language code (empty when the
/// API is unavailable). The `available_translations` site transient is only read outside of
/// `WP_INSTALLING`, so the installer screens always ask the API (filter).
pub fn wp_get_available_translations(ctx: &Ctx) -> Map<String, Value> {
    if !ctx.installing() && ctx.app.has_db() {
        let cached = rf_core::options::get_site_transient(ctx, "available_translations");
        if let Value::Object(m) = cached {
            return m;
        }
    }
    let api = translations_api(ctx, "core", json!({ "version": rf_core::WP_VERSION }));
    let Ok(api) = api else { return Map::new() };
    let list = match api.get("translations") {
        Some(Value::Array(a)) if !a.is_empty() => a.clone(),
        Some(Value::Object(o)) if !o.is_empty() => o.values().cloned().collect(),
        _ => return Map::new(),
    };
    let mut out = Map::new();
    for t in list {
        let lang = to_php_string(t.get("language").unwrap_or(&Value::Null));
        out.insert(lang, t);
    }
    if !ctx.installing() && ctx.app.has_db() {
        let _ = rf_core::options::set_site_transient(
            ctx,
            "available_translations",
            Value::Object(out.clone()),
            3 * 3600,
        );
    }
    out
}

/// `get_available_languages()` (installed core translations in `WP_LANG_DIR`).
pub fn get_available_languages(ctx: &Ctx) -> Vec<String> {
    rf_l10n::get_available_languages(ctx, None)
}

fn first_iso(language: &Value) -> String {
    match language.get("iso") {
        Some(Value::Array(a)) => a.first().map(to_php_string).unwrap_or_default(),
        Some(Value::Object(o)) => o.values().next().map(to_php_string).unwrap_or_default(),
        _ => String::new(),
    }
}

fn option_html(ctx: &Ctx, language: &Value, installed: &[String]) -> String {
    let code = to_php_string(language.get("language").unwrap_or(&Value::Null));
    let cont = language
        .get("strings")
        .and_then(|s| s.get("continue"))
        .map(to_php_string)
        .filter(|s| !s.is_empty() && s != "0")
        .unwrap_or_else(|| "Continue".to_string());
    format!(
        "<option value=\"{}\" lang=\"{}\" data-continue=\"{}\"{}>{}</option>\n",
        esc_attr(ctx, &code),
        esc_attr(ctx, &first_iso(language)),
        esc_attr(ctx, &cont),
        if installed.contains(&code) {
            " data-installed=\"1\""
        } else {
            ""
        },
        esc_html(
            ctx,
            &to_php_string(language.get("native_name").unwrap_or(&Value::Null))
        ),
    )
}

/// `wp_install_language_form( $languages )` — returns the markup (PHP echoes it).
/// `local_package` is `$wp_local_package` (RustFolio ships no localized package: `None`).
pub fn wp_install_language_form(
    ctx: &Ctx,
    languages: &Map<String, Value>,
    local_package: Option<&str>,
) -> String {
    let installed = get_available_languages(ctx);
    let mut out = String::new();
    out.push_str("<label for='language'>Select a default language</label>\n");
    out.push_str("<select size='14' name='language' id='language'>\n");
    out.push_str("<option value=\"\" lang=\"en\" selected=\"selected\" data-continue=\"Continue\" data-installed=\"1\">English (United States)</option>");
    out.push('\n');
    let mut languages = languages.clone();
    if let Some(pkg) = local_package.filter(|p| !p.is_empty())
        && let Some(language) = languages.get(pkg).cloned()
    {
        out.push_str(&option_html(ctx, &language, &installed));
        languages.shift_remove(pkg);
    }
    for language in languages.values() {
        out.push_str(&option_html(ctx, language, &installed));
    }
    out.push_str("</select>\n");
    out.push_str("<p class=\"step\"><span class=\"spinner\"></span><input id=\"language-continue\" type=\"submit\" class=\"button button-primary button-large\" value=\"Continue\" /></p>");
    out
}

/// `wp_download_language_pack( $download )`: the language code when the translation is
/// installed. RustFolio cannot download language packs (no network access / no
/// `Language_Pack_Upgrader`), so a translation that is merely *available* fails (`None`),
/// like PHP when the download fails.
pub fn wp_download_language_pack(ctx: &Ctx, download: &str) -> Option<String> {
    if get_available_languages(ctx).iter().any(|l| l == download) {
        return Some(download.to_string());
    }
    if !wp_is_file_mod_allowed(ctx, "download_language_pack") {
        return None;
    }
    let translations = wp_get_available_translations(ctx);
    if !translations
        .values()
        .any(|t| t.get("language").and_then(Value::as_str) == Some(download))
    {
        return None;
    }
    tracing::info!(
        "language pack {download} is available but RustFolio cannot download language packs"
    );
    None
}

/// `wp_can_install_language_pack()`: file modifications are allowed and the
/// `Language_Pack_Upgrader` could connect to the filesystem (`WP_CONTENT_DIR`,
/// `WP_LANG_DIR`) without asking for credentials, i.e. [`get_filesystem_method`] is
/// `direct` (with the direct method `find_folder()` accepts any folder, even a missing
/// `WP_LANG_DIR`). RustFolio has no FTP/SSH filesystem: any other method fails like a
/// credentials request would.
pub fn wp_can_install_language_pack(ctx: &Ctx) -> bool {
    if !wp_is_file_mod_allowed(ctx, "can_install_language_pack") {
        return false;
    }
    get_filesystem_method(ctx, &ctx.cfg().content_dir()) == "direct"
}

/// `get_filesystem_method( array(), $context )`: `FS_METHOD` when defined, else `direct`
/// when a file created in `$context` gets the owner of WordPress' own files
/// (`fileowner( wp-admin/includes/file.php )`), else `''` (PHP would try `ftpext` /
/// `ftpsockets`, which RustFolio does not have); filtered by `filesystem_method`.
pub fn get_filesystem_method(ctx: &Ctx, context: &std::path::Path) -> String {
    let mut method = ctx.cfg().constant("FS_METHOD").unwrap_or("").to_string();
    let lang = std::path::PathBuf::from(rf_l10n::wp_lang_dir(ctx));
    let context = if context == lang && !context.is_dir() {
        context
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default()
    } else {
        context.to_path_buf()
    };
    if method.is_empty() || method == "0" {
        method = String::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let wp_file = ctx.cfg().web_root.join("wp-admin/includes/file.php");
            let temp = context.join(format!(
                "temp-write-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            if std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
                .is_ok()
            {
                let wp_owner = std::fs::metadata(&wp_file).ok().map(|m| m.uid());
                let temp_owner = std::fs::metadata(&temp).ok().map(|m| m.uid());
                if wp_owner.is_some() && wp_owner == temp_owner {
                    method = "direct".into();
                }
                let _ = std::fs::remove_file(&temp);
            }
        }
    }
    let ctx_str = format!("{}/", context.to_string_lossy().trim_end_matches('/'));
    to_php_string(&apply_filters(
        ctx,
        "filesystem_method",
        json!(method),
        &[json!([]), json!(ctx_str), json!(false)],
    ))
}
