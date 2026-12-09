//! The switchable RustFolio branding layer.
//!
//! Controlled by the wp-config.php constant **`RUSTFOLIO_BRANDING`** (default `true`). The
//! differential tests (rf-difftest's generated wp-config.php, `rf_core::testing::test_config`
//! and every PHP-parity test configuration) define it `false`, so with it off RustFolio's
//! output stays byte-identical to WordPress 7.1.5. With it on, everything is done through
//! WordPress' own hooks and filters, registered here at boot:
//!
//! | What | Hook |
//! |---|---|
//! | static assets under `/wp-includes/images/rustfolio/` | files in `web/wp-includes/images/rustfolio/` (copied from `branding/`) |
//! | default theme RustFolio One | `WP_DEFAULT_THEME` = `rustfolio-one` unless wp-config.php defines it (WordPress semantics: used by the installer and as the fallback of `validate_current_theme()`; an existing site's theme is never switched) |
//! | wp-login.php logo → RustFolio mark, link to the site, "Powered by RustFolio" | `login_head` (inline CSS), `login_headerurl`, `login_headertext` |
//! | admin bar: RustFolio mark instead of the WordPress logo, "About RustFolio", no wordpress.org support links | `admin_bar_menu` @ 11 (after `wp_admin_bar_wp_menu` @ 10), `wp_after_admin_bar_render` (inline CSS) |
//! | block editor pre-publish panel: RustFolio mark instead of the WordPress logo (no site icon) | `admin_head` (inline CSS) |
//! | `/favicon.ico` without a site icon → the RustFolio favicon | `do_faviconico` (before `do_favicon()` redirects to the WordPress logo) |
//! | installer / setup-config / upgrade / repair screens logo | `style_loader_tag` for the `install` stylesheet (inline CSS after it) |
//! | admin footer "Thank you for creating with RustFolio." and "RustFolio 0.0.1 · WordPress 7.1.5 compatible" instead of "Version 7.1.5" | `admin_footer_text`, `update_footer` @ 11 (after `core_update_footer` @ 10) |
//! | dashboard "At a Glance": "RustFolio 0.0.1 (WordPress 7.1.5 compatible) running … theme." | `update_right_now_text` |
//! | bundled themes' footer credit "Designed with RustFolio" (link to the project) | `render_block_core/paragraph` |
//! | RustFolio One header: the RustFolio mark as site logo while no custom logo is set | `render_block_core/site-logo` |
//! | block type titles/descriptions ("Use the classic RustFolio editor.") | `block_type_metadata_settings` (boot) |
//! | outgoing HTTP `User-Agent: RustFolio/0.0.1; WordPress/7.1.5; <home>` | `http_headers_useragent` |
//! | `/readme.html`, `/license.txt` → `web/wp-includes/rustfolio/` versions | [`static_override`] (called by the static file server) |
//! | generator meta `<meta name="generator" content="RustFolio 0.0.1">`, feed generators (atom, rss2, rdf, comment; the WXR export keeps WordPress) | `get_the_generator_{html,xhtml,atom,rss2,rdf,comment}` |
//! | every UI string: "WordPress" → "RustFolio" (page titles "‹ Site — RustFolio", "Welcome to RustFolio!", help tabs, installer, emails …) except the factual mentions of [`rf_auth::branding::is_kept_mention`] | `gettext`, `gettext_with_context`, `ngettext`, `ngettext_with_context` |
//! | the same for strings translated in the browser (block editor, media, …) | inline script after `wp-i18n`: `wp.hooks` filters `i18n.gettext*` |
//! | default email sender "RustFolio" &lt;rustfolio@domain&gt; instead of "WordPress" &lt;wordpress@domain&gt; | `wp_mail_from_name`, `wp_mail_from` @ 5 (only the defaults are replaced) |
//!
//! The WordPress compatibility version (`$wp_version`, `?ver=`, `db_version`) is unchanged.

use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Config, Ctx, Response, Value, json};

/// The credit link of the bundled WordPress themes' footer patterns.
const WP_CREDIT_LINK: &str = "<a href=\"https://wordpress.org\" rel=\"nofollow\">WordPress</a>";

/// Web path of the branding assets (below `includes_url()`).
pub const ASSETS: &str = "images/rustfolio/";
/// The default theme with branding on.
pub const DEFAULT_THEME: &str = "rustfolio-one";

/// `RUSTFOLIO_BRANDING` (default `true`).
pub fn enabled(cfg: &Config) -> bool {
    rf_auth::branding::enabled_cfg(cfg)
}

/// Root files that have a RustFolio version (in `web/wp-includes/rustfolio/`).
pub const BRANDED_ROOT_FILES: [&str; 2] = ["readme.html", "license.txt"];

/// The file the static server should send for web-root-relative path `rel` when branding
/// is on: `/readme.html` and `/license.txt` → `wp-includes/rustfolio/<file>` (the RustFolio
/// readme, and the GPL licence with the RustFolio *and* WordPress notices). `None` = serve
/// the path as usual (branding off: WordPress' own files, byte-identical for the parity
/// tests).
///
/// **Integration:** `http_server::static_path()` must call this before its root-file check.
pub fn static_override(cfg: &Config, rel: &str) -> Option<std::path::PathBuf> {
    if !enabled(cfg) || !BRANDED_ROOT_FILES.contains(&rel) {
        return None;
    }
    let p = cfg.includes_dir().join("rustfolio").join(rel);
    p.is_file().then_some(p)
}

/// The URL of a branding asset (`includes_url( 'images/rustfolio/<file>' )`).
pub fn asset_url(ctx: &Ctx, file: &str) -> String {
    rf_core::links::includes_url(ctx, &format!("{ASSETS}{file}"))
}

/// The admin footer version: "RustFolio 0.0.1 · WordPress 7.1.5 compatible".
pub fn footer_version() -> String {
    format!("{} &middot; {}", product(), rf_auth::branding::compat_label())
}

/// "RustFolio 0.0.1".
pub fn product() -> String {
    rf_auth::branding::product_version()
}

/// Install the branding hooks (no-op when `RUSTFOLIO_BRANDING` is false).
pub fn register(b: &mut AppBuilder) {
    if !enabled(&b.cfg) {
        return;
    }
    // WP_DEFAULT_THEME semantics: only when wp-config.php does not choose one, and only if
    // the theme is installed.
    if b.cfg.constant("WP_DEFAULT_THEME").is_none() && b.cfg.themes_dir().join(DEFAULT_THEME).join("style.css").is_file() {
        b.cfg.constants.insert("WP_DEFAULT_THEME".into(), DEFAULT_THEME.into());
    }
    let h = &mut b.hooks;

    // wp-login.php.
    h.add_action("login_head", "rustfolio_login_logo", 10, |ctx, _| {
        ctx.echo(&format!(
            "<style id=\"rustfolio-login-logo\">.login h1 a{{background-image:url({});background-size:84px;}}</style>\n",
            asset_url(ctx, "rustfolio-mark-168.png")
        ));
    });
    h.add_filter("login_headerurl", "rustfolio_login_headerurl", 10, |ctx, _, _| json!(rf_core::links::home_url(ctx, "/")));
    h.add_filter("login_headertext", "rustfolio_login_headertext", 10, |_, _, _| json!("Powered by RustFolio"));

    // Admin bar.
    h.add_action("admin_bar_menu", "rustfolio_admin_bar_menu", 11, |ctx, _| admin_bar_menu(ctx));
    h.add_action("wp_after_admin_bar_render", "rustfolio_admin_bar_css", 10, |ctx, _| {
        ctx.echo(&format!(
            "<style id=\"rustfolio-admin-bar\">#wpadminbar #wp-admin-bar-wp-logo>.ab-item .ab-icon:before{{content:\"\";}}#wpadminbar #wp-admin-bar-wp-logo>.ab-item .ab-icon{{background:url({}) no-repeat center/20px 20px;width:20px;height:20px;}}</style>\n",
            asset_url(ctx, "rustfolio-mark-168.png")
        ));
    });

    // Block editor pre-publish panel: the site icon fallback is the WordPress logo (an SVG
    // drawn by the editor's JavaScript) → the RustFolio mark.
    h.add_action("admin_head", "rustfolio_editor_logo", 10, |ctx, _| {
        ctx.echo(&format!(
            "<style id=\"rustfolio-editor-logo\">svg.components-site-icon path{{display:none;}}svg.components-site-icon{{background:url({}) no-repeat center/contain;}}</style>\n",
            asset_url(ctx, "rustfolio-mark-168.png")
        ));
    });

    // /favicon.ico without a site icon.
    h.add_action("do_faviconico", "rustfolio_favicon", 10, |ctx, _| {
        if !rf_login::site_icon::has_site_icon(ctx) {
            ctx.exit(Some(favicon_response(ctx)));
        }
    });

    // Installer screens (`wp_admin_css( 'install', true )`).
    h.add_filter("style_loader_tag", "rustfolio_install_logo", 10, |ctx, tag, args| {
        let tag = to_php_string(&tag);
        if args.get(1).map(to_php_string).as_deref() != Some("install") {
            return Value::String(tag);
        }
        Value::String(format!(
            "{tag}<style id=\"rustfolio-install-logo\">#logo{{background-image:url({});background-size:84px;}}</style>\n",
            asset_url(ctx, "rustfolio-mark-168.png")
        ))
    });

    // wp_install(): the sample comment's author ("A RustFolio Commenter") links to the
    // project instead of wordpress.org.
    h.add_action("wp_install", "rustfolio_first_comment_url", 10, |ctx, _| {
        let sql = format!(
            "UPDATE {} SET comment_author_url = ? WHERE comment_ID = 1 AND comment_author_url = 'https://wordpress.org/'",
            ctx.db().comments()
        );
        if let Err(e) = ctx.db().query(&sql, (rf_auth::branding::PROJECT_URL,)) {
            tracing::warn!("branding: could not update the sample comment URL: {e}");
        }
    });

    // Admin footer.
    h.add_filter("admin_footer_text", "rustfolio_admin_footer_text", 10, |_, v, _| {
        let v = to_php_string(&v);
        // Only the default text (a plugin's own footer text is kept).
        if v.contains("id=\"footer-thankyou\"") {
            json!("<span id=\"footer-thankyou\">Thank you for creating with RustFolio.</span>")
        } else {
            json!(v)
        }
    });
    h.add_filter("update_footer", "rustfolio_update_footer", 11, |ctx, v, _| {
        let v = to_php_string(&v);
        let default = rf_core::util::sprintf(&rf_l10n::__(ctx, "Version %s", "default"), &[&rf_core::bloginfo::get_bloginfo(ctx, "version", "display")]);
        if v == default { json!(footer_version()) } else { json!(v) }
    });
    // Dashboard "At a Glance": "RustFolio 0.0.1 (WordPress 7.1.5 compatible) running … theme."
    h.add_filter("update_right_now_text", "rustfolio_right_now_text", 10, |_, v, _| {
        let v = to_php_string(&v);
        match v.strip_prefix("WordPress %1$s running") {
            Some(rest) => json!(format!("{} (WordPress %1$s compatible) running{rest}", product())),
            None => json!(v),
        }
    });

    // UI strings (gettext): "WordPress" → "RustFolio" except factual mentions.
    for tag in ["gettext", "gettext_with_context", "ngettext", "ngettext_with_context"] {
        h.add_filter(tag, "rustfolio_gettext", 10, |_, v, _| match v {
            Value::String(s) => match rf_auth::branding::rebrand(&s) {
                Some(r) => Value::String(r),
                None => Value::String(s),
            },
            other => other,
        });
    }
    // Block type titles/descriptions/keywords: registered at boot from block.json, where
    // WordPress runs them through `translate_settings_using_i18n_schema()` (the gettext
    // filters) — rebrand them once here.
    b.registry::<rf_blocks::registry::BlockTypeRegistry>().for_each_mut(|bt| {
        if let Some(t) = rf_auth::branding::rebrand(&bt.title) {
            bt.title = t;
        }
        if let Some(d) = rf_auth::branding::rebrand(&bt.description) {
            bt.description = d;
        }
        for k in bt.keywords.iter_mut() {
            if let Some(r) = rf_auth::branding::rebrand(k) {
                *k = r;
            }
        }
    });
    // … and the block types registered later (`rf_blocks::init` runs this filter at boot).
    b.hooks.add_filter("block_type_metadata_settings", "rustfolio_block_type_branding", 10, |_, v, _| {
        let Value::Object(mut m) = v else { return v };
        for key in ["title", "description"] {
            if let Some(Value::String(t)) = m.get(key)
                && let Some(r) = rf_auth::branding::rebrand(t)
            {
                m.insert(key.into(), Value::String(r));
            }
        }
        if let Some(Value::Array(k)) = m.get_mut("keywords") {
            for w in k.iter_mut() {
                if let Value::String(t) = w
                    && let Some(r) = rf_auth::branding::rebrand(t)
                {
                    *w = Value::String(r);
                }
            }
        }
        Value::Object(m)
    });
    // Bundled themes' footer credit ("Designed with / Proudly powered by <a>WordPress</a>").
    b.hooks.add_filter("render_block_core/paragraph", "rustfolio_theme_credit", 10, |_, v, _| match v {
        Value::String(s) if s.contains(WP_CREDIT_LINK) => Value::String(s.replace(
            WP_CREDIT_LINK,
            &format!("<a href=\"{}\" rel=\"nofollow\">RustFolio</a>", rf_auth::branding::PROJECT_URL),
        )),
        other => other,
    });
    // RustFolio One's header: the RustFolio mark as the site logo while no custom logo is set.
    b.hooks.add_filter("render_block_core/site-logo", "rustfolio_site_logo_fallback", 10, |ctx, v, a| {
        if !to_php_string(&v).trim().is_empty() || active_stylesheet(ctx) != DEFAULT_THEME {
            return v;
        }
        Value::String(site_logo_fallback(ctx, a.first()))
    });
    // Strings translated in the browser (`wp.i18n`).
    let js = i18n_js();
    rf_assets::registry::add_scripts_initializer(b, "rustfolio_i18n_branding", 20, move |_, s| {
        s.add_inline_script("wp-i18n", &js, "after");
    });
    let h = &mut b.hooks;

    // Default email sender (a plugin's or a header's sender is kept).
    h.add_filter("wp_mail_from_name", "rustfolio_mail_from_name", 5, |_, v, _| {
        if to_php_string(&v) == "WordPress" { json!(rf_auth::branding::PRODUCT) } else { v }
    });
    h.add_filter("wp_mail_from", "rustfolio_mail_from", 5, |_, v, _| {
        let v = to_php_string(&v);
        match v.strip_prefix("wordpress@") {
            Some(domain) => json!(format!("rustfolio@{domain}")),
            None => json!(v),
        }
    });

    // Generator meta.
    for ty in ["html", "xhtml"] {
        h.add_filter(&format!("get_the_generator_{ty}"), "rustfolio_generator", 10, move |_, _, _| {
            let close = if ty == "xhtml" { " />" } else { ">" };
            json!(format!("<meta name=\"generator\" content=\"{}\"{close}", product()))
        });
    }
    // Outgoing HTTP User-Agent: "RustFolio/0.0.1; WordPress/7.1.5; <home>" (the WordPress
    // token stays for services that check the API level).
    h.add_filter("http_headers_useragent", "rustfolio_user_agent", 10, |_, v, _| {
        let v = to_php_string(&v);
        if v.starts_with("WordPress/") {
            json!(format!("RustFolio/{}; {v}", rf_core::RUSTFOLIO_VERSION))
        } else {
            json!(v)
        }
    });
    // Feed generators (the WXR export keeps "WordPress/7.1.5": it names the file format's
    // producer for importers).
    let ver = rf_core::RUSTFOLIO_VERSION;
    let url = rf_auth::branding::PROJECT_URL;
    let feed_gens = [
        ("atom", format!("<generator uri=\"{url}\" version=\"{ver}\">RustFolio</generator>")),
        ("rss2", format!("<generator>{url}?v={ver}</generator>")),
        ("rdf", format!("<admin:generatorAgent rdf:resource=\"{url}?v={ver}\" />")),
        ("comment", format!("<!-- generator=\"RustFolio/{ver}\" -->")),
    ];
    for (ty, generator) in feed_gens {
        h.add_filter(&format!("get_the_generator_{ty}"), "rustfolio_generator", 10, move |_, _, _| json!(generator));
    }
}

/// The inline script that rebrands `wp.i18n` translations in the browser: the same rule
/// as [`rf_auth::branding::rebrand`] (the keep lists are passed as JSON).
pub fn i18n_js() -> String {
    let after = serde_json::to_string(rf_auth::branding::KEEP_AFTER).unwrap_or_else(|_| "[]".into());
    let before = serde_json::to_string(rf_auth::branding::KEEP_BEFORE).unwrap_or_else(|_| "[]".into());
    format!(
        "( function( hooks ) {{\n\tif ( ! hooks ) {{ return; }}\n\tvar after = {after}, before = {before};\n\tfunction kept( s, i ) {{\n\t\tvar a = s.slice( i + 9 ), b = s.slice( 0, i );\n\t\tif ( /[A-Za-z0-9_-]$/.test( b ) || /^[A-Za-z0-9_-]/.test( a ) || /^( |&nbsp;)[0-9]/.test( a ) ) {{ return true; }}\n\t\tfor ( var k = 0; k < after.length; k++ ) {{ if ( a.indexOf( after[ k ] ) === 0 ) {{ return true; }} }}\n\t\tfor ( k = 0; k < before.length; k++ ) {{ if ( b.slice( -before[ k ].length ) === before[ k ] ) {{ return true; }} }}\n\t\treturn false;\n\t}}\n\tfunction rebrand( t ) {{\n\t\treturn 'string' === typeof t && t.indexOf( 'WordPress' ) !== -1 ? t.replace( /WordPress/g, function( m, i, s ) {{ return kept( s, i ) ? m : 'RustFolio'; }} ) : t;\n\t}}\n\t[ 'i18n.gettext', 'i18n.gettext_with_context', 'i18n.ngettext', 'i18n.ngettext_with_context' ].forEach( function( h ) {{\n\t\thooks.addFilter( h, 'rustfolio/branding', rebrand );\n\t}} );\n}} )( window.wp && window.wp.hooks );"
    )
}

/// The active theme's stylesheet (`get_stylesheet()` without the `stylesheet` filter).
fn active_stylesheet(ctx: &Ctx) -> String {
    to_php_string(&rf_core::options::get_option(ctx, "stylesheet"))
}

/// The `core/site-logo` markup with the RustFolio mark: the block's width (default 120,
/// RustFolio One uses 40), linked to the home page like `get_custom_logo()`, the site name
/// as alt text.
fn site_logo_fallback(ctx: &Ctx, parsed_block: Option<&Value>) -> String {
    let attrs = parsed_block.and_then(|b| b.get("attrs"));
    let width = attrs.and_then(|a| a.get("width")).map(rf_core::php::value_intval).filter(|w| *w > 0).unwrap_or(120);
    let align = attrs.and_then(|a| a.get("align")).map(to_php_string).filter(|a| !a.is_empty());
    let class = match align {
        Some(a) => format!("wp-block-site-logo align{}", rf_formatting::escape::esc_attr(ctx, &a)),
        None => "wp-block-site-logo".to_string(),
    };
    let name = rf_core::bloginfo::get_bloginfo(ctx, "name", "display");
    format!(
        "<div class=\"{class}\"><a href=\"{}\" class=\"custom-logo-link\" rel=\"home\"><img width=\"{width}\" height=\"{width}\" src=\"{}\" class=\"custom-logo\" alt=\"{}\" decoding=\"async\" /></a></div>",
        rf_formatting::escape::esc_url(ctx, &rf_core::links::home_url(ctx, "/")),
        rf_formatting::escape::esc_url(ctx, &asset_url(ctx, "rustfolio-mark-168.png")),
        rf_formatting::escape::esc_attr(ctx, &name),
    )
}

/// The RustFolio favicon (`web/wp-includes/images/rustfolio/favicon.ico`), else the
/// WordPress default redirect continues.
fn favicon_response(ctx: &Ctx) -> Response {
    let path = ctx.cfg().includes_dir().join(ASSETS).join("favicon.ico");
    match std::fs::read(&path) {
        Ok(bytes) => {
            let mut r = Response::new(200);
            r.set_header("Content-Type", "image/vnd.microsoft.icon");
            r.set_header("Cache-Control", "max-age=86400");
            r.body = bytes;
            r
        }
        Err(e) => {
            tracing::warn!("branding favicon {}: {e}", path.display());
            let mut r = Response::new(302);
            r.set_header("Location", &asset_url(ctx, "favicon.ico"));
            r
        }
    }
}

/// The admin bar's "W" menu as the RustFolio menu: "About RustFolio" (the about screen) and
/// "RustFolio Project" (instead of WordPress.org); the wordpress.org documentation / learn /
/// support / feedback links and "Get Involved" go.
fn admin_bar_menu(ctx: &Ctx) {
    if rf_admin::admin_bar::get_node(ctx, "wp-logo").is_none() {
        return;
    }
    let label = "About RustFolio";
    // add_node() merges into the existing node (href and other meta are kept).
    rf_admin::admin_bar::add_node(
        ctx,
        json!({
            "id": "wp-logo",
            "title": format!("<span class=\"ab-icon\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">{label}</span>"),
            "meta": {"menu_title": label},
        }),
    );
    if rf_admin::admin_bar::get_node(ctx, "about").is_some() {
        rf_admin::admin_bar::add_node(ctx, json!({"id": "about", "title": label}));
    }
    // "WordPress.org" → the RustFolio project (no technical reason to link wordpress.org here).
    if rf_admin::admin_bar::get_node(ctx, "wporg").is_some() {
        rf_admin::admin_bar::add_node(ctx, json!({"id": "wporg", "title": "RustFolio Project", "href": rf_auth::branding::PROJECT_URL}));
    }
    for id in ["contribute", "documentation", "learn", "support-forums", "feedback"] {
        rf_admin::admin_bar::remove_node(ctx, id);
    }
}
