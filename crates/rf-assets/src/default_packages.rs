//! `wp_default_packages()` — vendor scripts, the `@wordpress/*` package scripts from
//! `wp-includes/assets/script-loader-packages.php`, TinyMCE, and their inline scripts.

use crate::env::{self, __, _x};
use crate::esc;
use crate::registry::{CoreData, PackageAsset};
use crate::scripts::WpScripts;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Value, json};

/// Vendor scripts with their versions (`wp_default_packages_vendor()`).
pub const VENDOR_SCRIPTS: &[(&str, &[&str], &str)] = &[
    ("react", &[], "18.3.1.1"),
    ("react-dom", &["react"], "18.3.1.1"),
    ("react-jsx-runtime", &["react"], "18.3.1"),
    ("regenerator-runtime", &[], "0.14.1"),
    ("moment", &[], "2.30.1"),
    ("lodash", &[], "4.18.1"),
    ("wp-polyfill-fetch", &[], "3.6.20"),
    ("wp-polyfill-formdata", &[], "4.0.10"),
    ("wp-polyfill-node-contains", &[], "4.8.0"),
    ("wp-polyfill-url", &[], "3.6.4"),
    ("wp-polyfill-dom-rect", &[], "4.8.0"),
    ("wp-polyfill-element-closest", &[], "3.0.2"),
    ("wp-polyfill-object-fit", &[], "2.3.5"),
    ("wp-polyfill-inert", &[], "3.1.3"),
    ("wp-polyfill", &[], "3.15.0"),
];

/// `$tinymce_version` from wp-includes/version.php.
pub const TINYMCE_VERSION: &str = "49110-20250317";

/// Static part of `wp_default_packages_vendor()`.
pub fn wp_default_packages_vendor_static(s: &mut WpScripts, sfx: &str) {
    for (handle, deps, ver) in VENDOR_SCRIPTS {
        s.add(
            handle,
            json!(format!("/wp-includes/js/dist/vendor/{handle}{sfx}.js")),
            deps,
            json!(ver),
            Value::from(1),
        );
    }
    s.add_inline_script("lodash", "window.lodash = _.noConflict();", "after");
}

/// Request part of `wp_default_packages_vendor()` (the moment.js locale).
pub fn wp_default_packages_vendor_request(ctx: &Ctx, s: &mut WpScripts) {
    let loc = env::wp_locale(ctx);
    let data = json!({
        "months": loc.month,
        "monthsShort": loc.month_abbrev,
        "weekdays": loc.weekday,
        "weekdaysShort": loc.weekday_abbrev,
        "week": { "dow": rf_core::php::value_intval(&rf_core::options::get_option_or(ctx, "start_of_week", json!(0))) },
        "longDateFormat": {
            "LT": rf_core::options::get_option_or(ctx, "time_format", json!(__(ctx, "g:i a"))),
            "LTS": null,
            "L": null,
            "LL": rf_core::options::get_option_or(ctx, "date_format", json!(__(ctx, "F j, Y"))),
            "LLL": __(ctx, "F j, Y g:i a"),
            "LLLL": null,
        },
    });
    s.add_inline_script(
        "moment",
        &format!(
            "moment.updateLocale( '{}', {} );",
            esc::esc_js(&env::get_user_locale(ctx)),
            env::json_hex_tag_unescaped_slashes(&data)
        ),
        "after",
    );
}

/// `wp_register_development_scripts()` (only with `SCRIPT_DEBUG`).
pub fn wp_register_development_scripts(s: &mut WpScripts, script_debug: bool, core_tests: bool) {
    if !script_debug || !s.deps.is_registered("react") || core_tests {
        return;
    }
    s.add_simple(
        "wp-react-refresh-runtime",
        "/wp-includes/js/dist/development/react-refresh-runtime.js",
        &[],
        Some("0.14.0"),
        false,
    );
    s.add_simple(
        "wp-react-refresh-entry",
        "/wp-includes/js/dist/development/react-refresh-entry.js",
        &["wp-react-refresh-runtime"],
        Some("0.14.0"),
        false,
    );
    if let Some(r) = s.deps.get_mut("react") {
        r.deps.push("wp-react-refresh-entry".into());
    }
}

/// Template placeholders keeping the PHP registration order of the TinyMCE handles
/// (between the vendor and the package scripts); completed per request by
/// [`wp_register_tinymce_scripts`].
pub fn wp_register_tinymce_placeholders(s: &mut WpScripts) {
    s.add(
        "wp-tinymce-root",
        Value::Bool(false),
        &[],
        json!(TINYMCE_VERSION),
        Value::Null,
    );
    s.add(
        "wp-tinymce",
        Value::Bool(false),
        &["wp-tinymce-root"],
        json!(TINYMCE_VERSION),
        Value::Null,
    );
    s.add(
        "wp-tinymce-lists",
        Value::Bool(false),
        &["wp-tinymce"],
        json!(TINYMCE_VERSION),
        Value::Null,
    );
}

fn set_tinymce(s: &mut WpScripts, handle: &str, src: String, deps: &[&str]) {
    match s.deps.get_mut(handle) {
        Some(d) => {
            d.src = json!(src);
            d.deps = deps.iter().map(|d| d.to_string()).collect();
        }
        None => {
            s.add(
                handle,
                json!(src),
                deps,
                json!(TINYMCE_VERSION),
                Value::Null,
            );
        }
    }
}

/// `wp_register_tinymce_scripts( $scripts, $force_uncompressed )`.
pub fn wp_register_tinymce_scripts(ctx: &Ctx, s: &mut WpScripts, force_uncompressed: bool) {
    let suffix = env::wp_scripts_get_suffix(ctx, "");
    let dev_suffix = env::wp_scripts_get_suffix(ctx, "dev");
    let settings = crate::loader::script_concat_settings(ctx);
    let compressed =
        settings.compress_scripts && settings.concatenate_scripts && !force_uncompressed;
    let base = crate::default_scripts::includes_url_scheme(ctx, "js/tinymce/", None);
    if compressed {
        // Only `wp-tinymce` (the compressed bundle) is registered in this case.
        if s.registered("wp-tinymce-root")
            .is_some_and(|d| !d.has_src())
        {
            s.remove(&["wp-tinymce-root"]);
        }
        set_tinymce(s, "wp-tinymce", format!("{base}wp-tinymce.js"), &[]);
    } else {
        set_tinymce(
            s,
            "wp-tinymce-root",
            format!("{base}tinymce{dev_suffix}.js"),
            &[],
        );
        set_tinymce(
            s,
            "wp-tinymce",
            format!("{base}plugins/compat3x/plugin{dev_suffix}.js"),
            &["wp-tinymce-root"],
        );
    }
    let lists = crate::default_scripts::includes_url_scheme(
        ctx,
        &format!("js/tinymce/plugins/lists/plugin{suffix}.js"),
        None,
    );
    set_tinymce(s, "wp-tinymce-lists", lists, &["wp-tinymce"]);
}

/// Static part of `wp_default_packages_scripts()`.
pub fn wp_default_packages_scripts_static(s: &mut WpScripts, data: &CoreData, sfx: &str) {
    for PackageAsset {
        file,
        dependencies,
        version,
        module_dependencies,
    } in &data.packages
    {
        let basename = file.rsplit('/').next().unwrap_or(file).replace(".js", "");
        let handle = format!("wp-{basename}");
        let path = format!("/wp-includes/js/dist/{basename}{sfx}.js");
        let mut deps: Vec<String> = dependencies.clone();
        match handle.as_str() {
            "wp-block-library" => deps.push("editor".into()),
            "wp-edit-post" => deps.extend(
                ["media-models", "media-views", "postbox", "wp-dom-ready"].map(String::from),
            ),
            "wp-preferences" => deps.push("wp-preferences-persistence".into()),
            _ => {}
        }
        let dep_refs: Vec<&str> = deps.iter().map(String::as_str).collect();
        s.add(
            &handle,
            json!(path),
            &dep_refs,
            json!(version),
            Value::from(1),
        );
        if let Some(md) = module_dependencies
            && rf_core::php::truthy(md)
        {
            s.add_data(&handle, "module_dependencies", md.clone());
        }
        if deps.iter().any(|d| d == "wp-i18n") {
            s.set_translations(&handle, "default", "");
        }
    }
}

/// Request part of `wp_default_packages_scripts()` (the `wp-i18n` text direction).
pub fn wp_default_packages_scripts_request(ctx: &Ctx, s: &mut WpScripts) {
    if s.deps.is_registered("wp-i18n") {
        let ltr = _x(ctx, "ltr", "text direction");
        s.add_inline_script(
            "wp-i18n",
            &format!("wp.i18n.setLocaleData( {{ 'text direction\\u0004ltr': [ '{ltr}' ] }} );"),
            "after",
        );
    }
}

/// PHP `(string) $float` for the gmt offset.
fn php_float_str(f: f64) -> String {
    rf_core::php::float_to_string(f)
}

/// The effective `gmt_offset` option (with `wp_timezone_override_offset()` semantics) as
/// `(float, string)` — the string is PHP's `(string)` of the option value.
pub fn gmt_offset(ctx: &Ctx, timezone_string: &str) -> (f64, String) {
    if !timezone_string.is_empty()
        && !has_filter(ctx, "pre_option_gmt_offset")
        && let Ok(tz) = timezone_string.parse::<chrono_tz::Tz>()
    {
        use chrono::Offset;
        let now = chrono::Utc::now().with_timezone(&tz);
        let secs = now.offset().fix().local_minus_utc();
        let f = secs as f64 / 3600.0;
        return (f, php_float_str(f));
    }
    let raw = rf_core::options::get_option_or(ctx, "gmt_offset", json!(0));
    let s = rf_core::php::to_php_string(&raw);
    let f = match &raw {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        _ => rf_core::php::floatval(&s),
    };
    (f, s)
}

/// Timezone abbreviation like PHP `DateTime::format( 'T' )`.
pub fn timezone_abbr(timezone_string: &str) -> String {
    if timezone_string.is_empty() {
        return String::new();
    }
    match timezone_string.parse::<chrono_tz::Tz>() {
        Ok(tz) => {
            use chrono_tz::OffsetName;
            let now = chrono::Utc::now().with_timezone(&tz);
            let off = chrono::TimeZone::offset_from_utc_datetime(&tz, &now.naive_utc());
            match off.abbreviation() {
                Some(a) => a.to_string(),
                None => {
                    use chrono::Offset;
                    let secs = off.fix().local_minus_utc();
                    let sign = if secs < 0 { '-' } else { '+' };
                    let a = secs.abs();
                    if a % 3600 == 0 {
                        format!("{sign}{:02}", a / 3600)
                    } else {
                        format!("{sign}{:02}{:02}", a / 3600, (a % 3600) / 60)
                    }
                }
            }
        }
        Err(_) => {
            if timezone_string.eq_ignore_ascii_case("UTC") {
                "UTC".into()
            } else {
                String::new()
            }
        }
    }
}

/// `wp_default_packages_inline_scripts()`.
pub fn wp_default_packages_inline_scripts(ctx: &Ctx, s: &mut WpScripts) {
    if let Some(d) = s.deps.get_mut("wp-api-fetch") {
        d.deps.push("wp-hooks".into());
    }
    let rest = esc::esc_url_raw(ctx, &rf_core::links::rest_url(ctx, ""));
    s.add_inline_script(
        "wp-api-fetch",
        &format!("wp.apiFetch.use( wp.apiFetch.createRootURLMiddleware( \"{rest}\" ) );"),
        "after",
    );
    let nonce = if env::wp_installing(ctx) {
        String::new()
    } else {
        env::wp_create_nonce(ctx, "wp_rest")
    };
    let lines = [
        format!("wp.apiFetch.nonceMiddleware = wp.apiFetch.createNonceMiddleware( \"{nonce}\" );"),
        "wp.apiFetch.use( wp.apiFetch.nonceMiddleware );".to_string(),
        "wp.apiFetch.use( wp.apiFetch.mediaUploadMiddleware );".to_string(),
        format!(
            "wp.apiFetch.nonceEndpoint = \"{}\";",
            rf_core::links::admin_url(ctx, "admin-ajax.php?action=rest-nonce")
        ),
    ];
    s.add_inline_script("wp-api-fetch", &lines.join("\n"), "after");

    let prefix = &ctx.cfg().table_prefix;
    let meta_key = format!("{prefix}persisted_preferences");
    let user_id = ctx.current_user_id();
    let preload = if user_id == 0 {
        Value::Bool(false)
    } else {
        env::get_user_meta(ctx, user_id, &meta_key).unwrap_or_else(|| json!(""))
    };
    s.add_inline_script(
        "wp-preferences",
        &format!(
            "( function() {{\n\t\t\t\tvar serverData = {};\n\t\t\t\tvar userId = \"{user_id}\";\n\t\t\t\tvar persistenceLayer = wp.preferencesPersistence.__unstableCreatePersistenceLayer( serverData, userId );\n\t\t\t\tvar preferencesStore = wp.preferences.store;\n\t\t\t\twp.data.dispatch( preferencesStore ).setPersistenceLayer( persistenceLayer );\n\t\t\t}} ) ();",
            env::json_hex_tag_unescaped_slashes(&preload)
        ),
        "after",
    );

    s.add_inline_script(
        "wp-data",
        &[
            "( function() {".to_string(),
            format!("\tvar userId = {user_id};"),
            "\tvar storageKey = \"WP_DATA_USER_\" + userId;".to_string(),
            "\twp.data".to_string(),
            "\t\t.use( wp.data.plugins.persistence, { storageKey: storageKey } );".to_string(),
            "} )();".to_string(),
        ]
        .join("\n"),
        "after",
    );

    let timezone_string = rf_core::php::to_php_string(&rf_core::options::get_option_or(
        ctx,
        "timezone_string",
        json!("UTC"),
    ));
    let timezone_abbr = timezone_abbr(&timezone_string);
    let (offset, offset_str) = gmt_offset(ctx, &timezone_string);
    let loc = env::wp_locale(ctx);
    let meridiem: rf_core::Map<String, Value> = loc
        .meridiem
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    let settings = json!({
        "l10n": {
            "locale": env::get_user_locale(ctx),
            "months": loc.month,
            "monthsShort": loc.month_abbrev,
            "weekdays": loc.weekday,
            "weekdaysShort": loc.weekday_abbrev,
            "meridiem": meridiem,
            "relative": {
                "future": __(ctx, "%s from now"),
                "past": __(ctx, "%s ago"),
                "s": __(ctx, "a second"),
                "ss": __(ctx, "%d seconds"),
                "m": __(ctx, "a minute"),
                "mm": __(ctx, "%d minutes"),
                "h": __(ctx, "an hour"),
                "hh": __(ctx, "%d hours"),
                "d": __(ctx, "a day"),
                "dd": __(ctx, "%d days"),
                "M": __(ctx, "a month"),
                "MM": __(ctx, "%d months"),
                "y": __(ctx, "a year"),
                "yy": __(ctx, "%d years"),
            },
            "startOfWeek": rf_core::php::value_intval(&rf_core::options::get_option_or(ctx, "start_of_week", json!(0))),
        },
        "formats": {
            "time": rf_core::options::get_option_or(ctx, "time_format", json!(__(ctx, "g:i a"))),
            "date": rf_core::options::get_option_or(ctx, "date_format", json!(__(ctx, "F j, Y"))),
            "datetime": __(ctx, "F j, Y g:i a"),
            "datetimeAbbreviated": __(ctx, "M j, Y g:i a"),
        },
        "timezone": {
            "offset": offset,
            "offsetFormatted": offset_str.replace(".25", ":15").replace(".5", ":30").replace(".75", ":45"),
            "string": timezone_string,
            "abbr": timezone_abbr,
        },
    });
    s.add_inline_script(
        "wp-date",
        &format!(
            "wp.date.setSettings( {} );",
            env::json_hex_tag_unescaped_slashes(&settings)
        ),
        "after",
    );

    s.add_inline_script("editor", "window.wp.oldEditor = window.wp.editor;", "after");
    s.add_inline_script(
        "wp-editor",
        "Object.assign( window.wp.editor, window.wp.oldEditor );",
        "after",
    );
}

/// `wp_get_script_polyfill( $scripts, $tests )`.
pub fn wp_get_script_polyfill(ctx: &Ctx, s: &WpScripts, tests: &[(&str, &str)]) -> String {
    let mut polyfill = String::new();
    for (test, handle) in tests {
        let Some(d) = s.registered(handle) else {
            continue;
        };
        let mut src = crate::dependencies::absolutize(&d.src_str(), &s.base_url, &s.content_url);
        if rf_core::php::truthy(&d.ver) {
            src = rf_core::util::add_query_arg(
                &[("ver", Some(&rf_core::php::to_php_string(&d.ver)))],
                &src,
            );
        }
        let src = if has_filter(ctx, "script_loader_src") {
            rf_core::php::to_php_string(&apply_filters(
                ctx,
                "script_loader_src",
                json!(src),
                &[json!(handle)],
            ))
        } else {
            src
        };
        let src = esc::esc_url(ctx, &src);
        if src.is_empty() {
            continue;
        }
        polyfill.push_str(&format!(
            "( {test} ) || document.write( '<script src=\"{src}\"></scr' + 'ipt>' );"
        ));
    }
    polyfill
}

/// `wp_tinymce_inline_scripts()` — the classic block's TinyMCE settings
/// (`window.wpEditorL10n`) added before `wp-block-library`.
pub fn wp_tinymce_inline_scripts(ctx: &Ctx) {
    let editor_settings = apply_filters(
        ctx,
        "wp_editor_settings",
        json!({"tinymce": true}),
        &[json!("classic-block")],
    );
    let list = |v: Value| -> Vec<String> {
        match v {
            Value::Array(a) => a.iter().map(rf_core::php::to_php_string).collect(),
            Value::Object(m) => m.values().map(rf_core::php::to_php_string).collect(),
            _ => Vec::new(),
        }
    };
    let plugins = json!([
        "charmap",
        "colorpicker",
        "hr",
        "lists",
        "media",
        "paste",
        "tabfocus",
        "textcolor",
        "fullscreen",
        "wordpress",
        "wpautoresize",
        "wpeditimage",
        "wpemoji",
        "wpgallery",
        "wplink",
        "wpdialogs",
        "wptextpattern",
        "wpview"
    ]);
    let mut plugins = list(apply_filters(
        ctx,
        "tiny_mce_plugins",
        plugins,
        &[json!("classic-block")],
    ));
    let mut seen = std::collections::HashSet::new();
    plugins.retain(|p| seen.insert(p.clone()));
    let disable_captions =
        rf_core::php::truthy(&apply_filters(ctx, "disable_captions", json!(""), &[]));
    let toolbar1 = json!([
        "formatselect",
        "bold",
        "italic",
        "bullist",
        "numlist",
        "blockquote",
        "alignleft",
        "aligncenter",
        "alignright",
        "link",
        "unlink",
        "wp_more",
        "spellchecker",
        "wp_add_media",
        "wp_adv"
    ]);
    let toolbar1 = list(apply_filters(
        ctx,
        "mce_buttons",
        toolbar1,
        &[json!("classic-block")],
    ));
    let toolbar2 = json!([
        "strikethrough",
        "hr",
        "forecolor",
        "pastetext",
        "removeformat",
        "charmap",
        "outdent",
        "indent",
        "undo",
        "redo",
        "wp_help"
    ]);
    let toolbar2 = list(apply_filters(
        ctx,
        "mce_buttons_2",
        toolbar2,
        &[json!("classic-block")],
    ));
    let toolbar3 = list(apply_filters(
        ctx,
        "mce_buttons_3",
        json!([]),
        &[json!("classic-block")],
    ));
    let toolbar4 = list(apply_filters(
        ctx,
        "mce_buttons_4",
        json!([]),
        &[json!("classic-block")],
    ));
    let external = apply_filters(
        ctx,
        "mce_external_plugins",
        json!([]),
        &[json!("classic-block")],
    );
    let mut settings = rf_core::Map::new();
    settings.insert("plugins".into(), json!(plugins.join(",")));
    settings.insert("toolbar1".into(), json!(toolbar1.join(",")));
    settings.insert("toolbar2".into(), json!(toolbar2.join(",")));
    settings.insert("toolbar3".into(), json!(toolbar3.join(",")));
    settings.insert("toolbar4".into(), json!(toolbar4.join(",")));
    settings.insert(
        "external_plugins".into(),
        json!(env::json_default(&external)),
    );
    settings.insert("classic_block_editor".into(), json!(true));
    if disable_captions {
        settings.insert("wpeditimage_disable_captions".into(), json!(true));
    }
    if let Some(Value::Object(m)) = editor_settings.get("tinymce") {
        for (k, v) in m {
            settings.insert(k.clone(), v.clone());
        }
    }
    let settings = match apply_filters(
        ctx,
        "tiny_mce_before_init",
        Value::Object(settings),
        &[json!("classic-block")],
    ) {
        Value::Object(m) => m,
        _ => rf_core::Map::new(),
    };
    static FUNC_RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"^\(?function ?\(").unwrap());
    let mut init_obj = String::new();
    for (key, value) in &settings {
        match value {
            Value::Bool(b) => {
                init_obj.push_str(&format!("{key}:{},", if *b { "true" } else { "false" }));
                continue;
            }
            Value::String(v)
                if !v.is_empty()
                    && v != "0"
                    && ((v.starts_with('{') && v.ends_with('}'))
                        || (v.starts_with('[') && v.ends_with(']'))
                        || FUNC_RE.is_match(v)) =>
            {
                init_obj.push_str(&format!("{key}:{v},"));
                continue;
            }
            _ => {}
        }
        init_obj.push_str(&format!(
            "{key}:\"{}\",",
            rf_core::php::to_php_string(value)
        ));
    }
    let init_obj = format!("{{{}}}", init_obj.trim_matches([' ', ',']));
    let script = format!(
        "window.wpEditorL10n = {{\n\t\ttinymce: {{\n\t\t\tbaseURL: {},\n\t\t\tsuffix: {},\n\t\t\tsettings: {init_obj},\n\t\t}}\n\t}}",
        env::json_hex_tag_unescaped_slashes(&json!(crate::default_scripts::includes_url_scheme(
            ctx,
            "js/tinymce",
            None
        ))),
        if env::script_debug(ctx) {
            "\"\""
        } else {
            "\".min\""
        }
    );
    crate::scripts::with_scripts(ctx, false, |s| {
        s.add_inline_script("wp-block-library", &script, "before")
    });
}
