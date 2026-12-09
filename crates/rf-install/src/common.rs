//! Helpers shared by the installer screens: request flags, `wp_guess_url()`, the asset
//! printing calls of the install templates (`wp_admin_css( 'install', true )`,
//! `wp_print_scripts()`), small template functions (`checked()`, `submit_button()`) and PHP
//! string functions (`htmlentities()`, `htmlspecialchars()`).

use rf_core::hooks::{add_filter, apply_filters};
use rf_core::php::truthy;
use rf_core::{Ctx, Response, Value, json};

/// `__( $text )` (core text domain).
pub fn __(ctx: &Ctx, text: &str) -> String {
    rf_l10n::__(ctx, text, "default")
}

/// `_x( $text, $context )` (core text domain).
pub fn _x(ctx: &Ctx, text: &str, context: &str) -> String {
    rf_l10n::_x(ctx, text, context, "default")
}

/// PHP `sprintf()` with string arguments (`%s`, `%1$s`, `%%`).
pub fn sprintf(format: &str, args: &[&str]) -> String {
    rf_schema::l10n::sprintf(format, args)
}

/// Push `ctx.env()` into the per-request copies of the crates this crate drives (the same
/// thing the server's bootstrap does through its glue; repeated here because the
/// installer screens change the flags — `WP_INSTALLING`, `WP_SETUP_CONFIG` — and because
/// the no-config mode has no bootstrap).
pub fn sync_request_flags(ctx: &Ctx) {
    let env = ctx.env().clone();
    rf_l10n::set_request_env(
        ctx,
        rf_l10n::RequestEnv {
            is_admin: Some(env.is_admin),
            is_network_admin: Some(env.is_network_admin),
            installing: Some(env.installing),
            pagenow: Some(env.pagenow.clone()),
            text_direction: None,
            local_package: None,
        },
    );
    rf_auth::request::update_request_flags(ctx, |f| {
        f.doing_ajax = Some(env.doing_ajax);
        f.rest_request = Some(env.rest_request);
        f.xmlrpc_request = Some(env.xmlrpc_request);
        f.is_admin = Some(env.is_admin);
        f.is_blog_admin = Some(false);
    });
    rf_assets::env::set_request_flags(ctx, |f| {
        f.is_admin = Some(env.is_admin);
        f.is_network_admin = Some(env.is_network_admin);
        f.is_rest = Some(env.rest_request);
        f.installing = Some(env.installing);
        f.pagenow = Some(env.pagenow.clone());
    });
}

/// Mark the request as `WP_INSTALLING` (install.php, setup-config.php, upgrade.php) and
/// non-admin (those scripts load `wp-load.php`, not `admin.php`).
pub fn begin_installing_request(ctx: &Ctx, pagenow: &str, setup_config: bool) {
    {
        let mut env = ctx.env_mut();
        env.installing = true;
        env.setup_config = setup_config;
        env.is_admin = false;
        env.is_network_admin = false;
        env.is_user_admin = false;
        env.pagenow = pagenow.to_string();
    }
    sync_request_flags(ctx);
    install_language_attributes_base(ctx);
}

/// Make rf-schema's installer strings (`wp_install()` default content, `populate_options()`,
/// `wp_upgrade()`) translatable through rf-l10n for this request, like PHP where the
/// installer's `load_default_textdomain()` affects every later `__()`. A translator the
/// server's bootstrap already installed (it does so for installing requests) is kept.
pub fn ensure_schema_translator(ctx: &Ctx) {
    if ctx
        .st::<rf_schema::l10n::SchemaTranslator>()
        .borrow()
        .0
        .is_some()
    {
        return;
    }
    rf_schema::l10n::set_translator(
        ctx,
        std::rc::Rc::new(|ctx: &Ctx, text: &str, context: &str| {
            if context.is_empty() {
                rf_l10n::__(ctx, text, "default")
            } else {
                rf_l10n::_x(ctx, text, context, "default")
            }
        }),
    );
}

/// `wp_die()` for errors raised while wp-settings.php is still loading (wp-load.php without
/// a configuration, `dead_db()` from `wp_not_installed()`): general-template.php and
/// robots-template.php are not loaded yet, so `_default_wp_die_handler()` prints a bare
/// `dir='ltr|rtl'` attribute instead of `language_attributes()` and no robots meta tag.
pub fn early_wp_die(
    ctx: &Ctx,
    message: String,
    title: &str,
    mut args: rf_auth::die::DieArgs,
) -> rf_core::RfError {
    let direction = if is_rtl(ctx) { "rtl" } else { "ltr" };
    add_filter(
        ctx,
        "wp_robots",
        "rf_install::no_robots_template",
        i32::MAX,
        |_, _, _| Value::Object(rf_core::Map::new()),
    );
    if args.text_direction.is_none() {
        args.text_direction = Some(direction.to_string());
    }
    rf_auth::die::wp_die(ctx, message, title, args)
}

/// `is_blog_installed()` as `wp_not_installed()` calls it from wp-settings.php (before
/// install.php / upgrade.php run): when WordPress tables exist without a readable `siteurl`,
/// `dead_db()` dies with the "One or more database tables are unavailable" page — printed
/// in the early form of [`early_wp_die`] (rf-schema's own `dead_db()` page assumes a fully
/// loaded WordPress).
pub fn is_blog_installed_early(ctx: &Ctx) -> rf_core::RfResult<bool> {
    match rf_schema::is_blog_installed(ctx) {
        Ok(b) => Ok(b),
        Err(rf_core::RfError::Halt(_)) => {
            let error = sprintf(
                &__(
                    ctx,
                    "One or more database tables are unavailable. The database may need to be <a href=\"%s\">repaired</a>.",
                ),
                &["maint/repair.php?referrer=is_blog_installed"],
            );
            Err(early_wp_die(ctx, error, "", Default::default()))
        }
        Err(e) => Err(e),
    }
}

/// rf-schema's `get_available_languages()` (used by `sanitize_option( 'WPLANG' )` when
/// `wp_install()` stores the chosen language) only lists `*.mo` files; WordPress 7.1.5 also
/// lists `*.l10n.php` translation files. A first `get_available_languages` callback adds the
/// languages that only have a `.l10n.php` file (rf-l10n's own list already has them; adding
/// is idempotent), so a language installed as `.l10n.php` is stored as `WPLANG` like in PHP.
pub fn ensure_l10n_php_languages(ctx: &Ctx) {
    if rf_core::hooks::has_filter_id(
        ctx,
        "get_available_languages",
        "rf_install::l10n_php_languages",
    )
    .is_some()
    {
        return;
    }
    add_filter(
        ctx,
        "get_available_languages",
        "rf_install::l10n_php_languages",
        i32::MIN,
        |ctx, v, args| {
            let mut list: Vec<String> = match &v {
                Value::Array(a) => a.iter().map(rf_core::php::to_php_string).collect(),
                Value::Object(m) => m.values().map(rf_core::php::to_php_string).collect(),
                _ => return v,
            };
            let dir = match args.first() {
                Some(Value::String(d)) if !d.is_empty() => d.clone(),
                _ => rf_l10n::wp_lang_dir(ctx),
            };
            for file in rf_l10n::textdomain_registry::get_language_files_from_path(ctx, &dir) {
                let Some(base) = file
                    .rsplit('/')
                    .next()
                    .and_then(|f| f.strip_suffix(".l10n.php"))
                else {
                    continue;
                };
                if base.starts_with("continents-cities")
                    || base.starts_with("ms-")
                    || base.starts_with("admin-")
                {
                    continue;
                }
                if !list.iter().any(|l| l == base) {
                    list.push(base.to_string());
                }
            }
            json!(list)
        },
    );
}

/// `wp_guess_url()` for the current request: `WP_SITEURL` when defined, else the scheme,
/// host and the part of `REQUEST_URI` before `/wp-admin…` / `/wp-login.php…` (requests for
/// other scripts use the directory of the script, `script` being relative to the web root).
pub fn wp_guess_url(ctx: &Ctx, script: &str) -> String {
    if let Some(u) = ctx.cfg().constant("WP_SITEURL")
        && !u.is_empty()
    {
        return u.trim_end_matches('/').to_string();
    }
    let uri = ctx.req.request_uri();
    let path = if uri.contains("wp-admin") || uri.contains("wp-login.php") {
        // preg_replace( '#/(wp-admin/?.*|wp-login\.php.*)#i', '', REQUEST_URI )
        static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
            regex::Regex::new(r"(?is)/(wp-admin/?.*|wp-login\.php.*)").unwrap()
        });
        RE.replace_all(&uri, "").into_owned()
    } else {
        // The script is a file in ABSPATH: PHP_SELF without its last segment.
        let php_self = format!("/{}", script.trim_start_matches('/'));
        match php_self.rfind('/') {
            Some(i) => php_self[..i].to_string(),
            None => String::new(),
        }
    };
    let scheme = if ctx.req.https { "https://" } else { "http://" };
    let host = if ctx.req.host.is_empty() {
        ctx.req.header("host").unwrap_or("")
    } else {
        &ctx.req.host
    };
    format!("{scheme}{host}{path}")
        .trim_end_matches('/')
        .to_string()
}

/// WordPress' script loader uses `site_url()` as the base URL of every asset and falls back
/// to `wp_guess_url()` while it is empty (`wp_default_scripts()` / `wp_default_styles()`:
/// `$guessurl = site_url(); if ( ! $guessurl ) $guessurl = wp_guess_url();`), i.e. while
/// WordPress is not configured or not installed yet. rf-assets always uses `site_url()`; this
/// installs a request-local `site_url` filter that prefixes the guessed URL to `site_url()`
/// (and `site_url( $path )`) while the option is empty. Call it before anything is printed.
pub fn ensure_asset_base_url(ctx: &Ctx, script: &str) {
    let guess = wp_guess_url(ctx, script);
    add_filter(
        ctx,
        "site_url",
        "rf_install::guessurl",
        i32::MIN,
        move |ctx, v, args| {
            // site_url() is "" (or "/path") while siteurl is unset; WordPress then uses
            // wp_guess_url() as the script base URL and for `_zxcvbnSettings`.
            let url = v.as_str().unwrap_or("");
            let relative = url.is_empty() || (url.starts_with('/') && !url.starts_with("//"));
            if args.get(1).and_then(Value::as_str) == Some("relative") {
                return v;
            }
            if relative && site_url_option_empty(ctx) {
                return json!(format!("{guess}{url}"));
            }
            v
        },
    );
}

fn site_url_option_empty(ctx: &Ctx) -> bool {
    if !ctx.app.has_db() {
        return true;
    }
    !truthy(&rf_core::options::get_option(ctx, "siteurl"))
}

/// `wp_admin_css( $file, true )`: print the stylesheet (and its dependencies) now.
pub fn wp_admin_css(ctx: &Ctx, file: &str) {
    let handle = file.strip_prefix("css/").unwrap_or(file);
    let out = rf_assets::output::capture(ctx, || {
        rf_assets::styles::wp_print_styles(ctx, Some(vec![handle.to_string()]));
    });
    ctx.echo(&out);
}

/// `wp_print_scripts( $handles )`.
pub fn wp_print_scripts(ctx: &Ctx, handles: &[&str]) {
    let out = rf_assets::output::capture(ctx, || {
        rf_assets::scripts::wp_print_scripts(
            ctx,
            Some(handles.iter().map(|h| h.to_string()).collect()),
        );
    });
    ctx.echo(&out);
}

/// `language_attributes()` (the `html` doctype).
pub fn language_attributes(ctx: &Ctx) -> String {
    install_language_attributes_base(ctx);
    rf_auth::die::get_language_attributes(ctx)
}

/// `get_bloginfo( 'language' )`.
pub fn bloginfo_language(ctx: &Ctx) -> String {
    let output = __(ctx, "html_lang_attribute");
    if output == "html_lang_attribute"
        || output
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '-'))
    {
        rf_l10n::determine_locale(ctx).replace('_', "-")
    } else {
        output
    }
}

/// The unfiltered `get_language_attributes( $doctype )` of general-template.php.
pub fn language_attributes_base(ctx: &Ctx, doctype: &str) -> String {
    let mut attributes: Vec<String> = Vec::new();
    if is_rtl(ctx) {
        attributes.push("dir=\"rtl\"".into());
    }
    let lang = bloginfo_language(ctx);
    let html_type = if ctx.app.has_db() {
        rf_core::options::get_option(ctx, "html_type")
    } else {
        Value::Bool(false)
    };
    let html_type_s = rf_core::php::to_php_string(&html_type);
    if !lang.is_empty() && lang != "0" {
        if html_type_s == "text/html" || doctype == "html" {
            attributes.push(format!("lang=\"{}\"", esc_attr(ctx, &lang)));
        }
        if (truthy(&html_type) && html_type_s != "text/html") || doctype == "xhtml" {
            attributes.push(format!("xml:lang=\"{}\"", esc_attr(ctx, &lang)));
        }
    }
    attributes.join(" ")
}

/// rf-auth's `get_language_attributes()` (used by `wp_die()` too) has no access to rf-l10n
/// and assumes `en-US` without a database; a first `language_attributes` filter replaces
/// its value by the complete port ([`language_attributes_base`]) for this request.
pub fn install_language_attributes_base(ctx: &Ctx) {
    if rf_core::hooks::has_filter_id(
        ctx,
        "language_attributes",
        "rf_install::language_attributes",
    )
    .is_some()
    {
        return;
    }
    add_filter(
        ctx,
        "language_attributes",
        "rf_install::language_attributes",
        i32::MIN,
        |ctx, _v, args| {
            let doctype = args
                .first()
                .and_then(Value::as_str)
                .unwrap_or("html")
                .to_string();
            json!(language_attributes_base(ctx, &doctype))
        },
    );
}

/// `is_rtl()`.
pub fn is_rtl(ctx: &Ctx) -> bool {
    rf_l10n::is_rtl(ctx)
}

/// `checked( $checked, $current )` with integer operands (`(string) $a === (string) $b`).
pub fn checked(a: i64, b: i64) -> &'static str {
    if a == b { " checked='checked'" } else { "" }
}

/// `get_submit_button( $text, $type, $name, $wrap, $other_attributes )` with an
/// attribute array (wp-admin/includes/template.php).
pub fn get_submit_button(
    ctx: &Ctx,
    text: &str,
    type_: &str,
    name: &str,
    wrap: bool,
    other_attributes: &[(&str, &str)],
) -> String {
    let button_shorthand = ["primary", "small", "large", "compact"];
    let mut classes: Vec<String> = vec!["button".into()];
    for t in type_.split(' ') {
        if t == "secondary" || t == "button-secondary" {
            continue;
        }
        let c = if button_shorthand.contains(&t) {
            format!("button-{t}")
        } else {
            t.to_string()
        };
        // array_unique( array_filter( $classes ) )
        if !c.is_empty() && !classes.contains(&c) {
            classes.push(c);
        }
    }
    let class = classes.join(" ");
    let text = if text.is_empty() || text == "0" {
        __(ctx, "Save Changes")
    } else {
        text.to_string()
    };
    let mut id = name.to_string();
    let mut attributes = String::new();
    for (attribute, value) in other_attributes {
        if *attribute == "id" {
            id = value.to_string();
        } else {
            attributes.push_str(&format!("{attribute}=\"{}\" ", esc_attr(ctx, value)));
        }
    }
    let name_attr = if name.is_empty() || name == "0" {
        String::new()
    } else {
        format!(" name=\"{}\"", esc_attr(ctx, name))
    };
    let id_attr = if id.is_empty() || id == "0" {
        String::new()
    } else {
        format!(" id=\"{}\"", esc_attr(ctx, &id))
    };
    let button = format!(
        "<input type=\"submit\"{name_attr}{id_attr} class=\"{}\" value=\"{}\" {attributes} />",
        esc_attr(ctx, &class),
        esc_attr(ctx, &text),
    );
    if wrap {
        format!("<p class=\"submit\">{button}</p>")
    } else {
        button
    }
}

/// PHP `htmlspecialchars( $s, ENT_QUOTES )` (double-encodes; `'` → `&#039;`).
pub fn htmlspecialchars_quotes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// PHP `htmlentities( $s, ENT_COMPAT, 'UTF-8' )` (HTML 4.01 entity table; `'` is kept).
pub fn htmlentities_compat(s: &str) -> String {
    use once_cell::sync::Lazy;
    use std::collections::HashMap;
    static TABLE: Lazy<HashMap<char, &'static str>> = Lazy::new(|| {
        let mut m = HashMap::new();
        for name in rf_formatting::data::html401_data::HTML401_ENTITY_NAMES {
            if let Some(ch) = rf_formatting::entities::decode_named_html5(name) {
                let mut chars = ch.chars();
                if let (Some(c), None) = (chars.next(), chars.next()) {
                    m.insert(c, *name);
                }
            }
        }
        m
    });
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\'' => out.push('\''),
            _ => match TABLE.get(&c) {
                Some(name) => {
                    out.push('&');
                    out.push_str(name);
                    out.push(';');
                }
                None => out.push(c),
            },
        }
    }
    out
}

/// `wp_is_file_mod_allowed( $context )`: `! DISALLOW_FILE_MODS`, filtered by
/// `file_mod_allowed`.
pub fn wp_is_file_mod_allowed(ctx: &Ctx, context: &str) -> bool {
    let disallowed = ctx.cfg().constant_bool("DISALLOW_FILE_MODS", false);
    truthy(&apply_filters(
        ctx,
        "file_mod_allowed",
        json!(!disallowed),
        &[json!(context)],
    ))
}

/// PHP `is_writable()` for a directory: whether a file can be created in it (probed by
/// creating and removing a temporary file — std has no `access(2)`).
pub fn is_dir_writable(dir: &std::path::Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(format!(".rf-install-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// PHP `is_writable()` for an existing file.
pub fn is_file_writable(path: &std::path::Path) -> bool {
    std::fs::OpenOptions::new().append(true).open(path).is_ok()
}

/// The HTML response of an installer screen: the buffered output with
/// `Content-Type: <content_type>` (setup-config.php and install.php send
/// `text/html; charset=utf-8`).
pub fn html_response(ctx: &Ctx, content_type: &str) -> Response {
    let mut r = Response::new(200);
    r.set_header("Content-Type", content_type);
    r.body = ctx.take_output().into_bytes();
    r
}

/// `esc_html()`.
pub fn esc_html(ctx: &Ctx, s: &str) -> String {
    rf_formatting::esc_html(ctx, s)
}

/// `esc_attr()`.
pub fn esc_attr(ctx: &Ctx, s: &str) -> String {
    rf_formatting::esc_attr(ctx, s)
}

/// `esc_url()`.
pub fn esc_url(ctx: &Ctx, s: &str) -> String {
    rf_formatting::esc_url(ctx, s)
}

/// `$_POST[ $key ]` as a string ('' when missing, like `trim( null )`).
pub fn post(ctx: &Ctx, key: &str) -> String {
    match ctx.req.post.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(v @ (Value::Number(_) | Value::Bool(_))) => rf_core::php::to_php_string(v),
        _ => String::new(),
    }
}

/// `isset( $_POST[ $key ] )`.
pub fn post_isset(ctx: &Ctx, key: &str) -> bool {
    ctx.req.post.get(key).is_some_and(|v| !v.is_null())
}

/// PHP `trim()` (strips " \t\n\r\0\x0B").
pub fn php_trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

/// PHP `(int) $string`.
pub fn php_intval(s: &str) -> i64 {
    rf_core::php::intval(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn htmlentities_like_php() {
        assert_eq!(
            htmlentities_compat("define( 'A', \"é&<>\" );\r\n"),
            "define( 'A', &quot;&eacute;&amp;&lt;&gt;&quot; );\r\n"
        );
        assert_eq!(htmlentities_compat("€ ™ ←"), "&euro; &trade; &larr;");
    }

    #[test]
    fn htmlspecialchars_quotes_like_php() {
        assert_eq!(htmlspecialchars_quotes("a'b\"c&d"), "a&#039;b&quot;c&amp;d");
    }

    #[test]
    fn checked_like_php() {
        assert_eq!(checked(0, 0), " checked='checked'");
        assert_eq!(checked(0, 1), "");
    }
}
