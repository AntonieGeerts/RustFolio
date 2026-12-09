//! `wp-admin/import.php` and the importer API (wp-admin/includes/import.php):
//! `register_importer()`, `get_importers()`, `wp_get_popular_importers()`.

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::screen::{HelpTab, get_current_screen};
use crate::template::{NoticeArgs, wp_admin_notice};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::do_action;
use rf_core::util::add_query_arg;
use rf_core::{Ctx, Response, RfResult};

/// `register_importer( $id, $name, $description, $callback )`: adds to `$wp_importers` for
/// this request (call it from an `admin_init` callback, as plugins do).
pub fn register_importer(ctx: &Ctx, id: &str, name: &str, description: &str, callback: crate::ActionCallback) {
    crate::state::with_state(ctx, |s| {
        s.importers.insert(id.to_string(), crate::state::Importer { name: name.into(), description: description.into(), callback });
    });
}

/// `get_importers()`: `id => (name, description)`, sorted by name (`_usort_by_first_member`).
pub fn get_importers(ctx: &Ctx) -> IndexMap<String, (String, String)> {
    let mut v: Vec<(String, (String, String))> = crate::state::read_state(ctx, |s| s.importers.iter().map(|(k, i)| (k.clone(), (i.name.clone(), i.description.clone()))).collect());
    v.sort_by(|a, b| strnatcasecmp(&a.1.0, &b.1.0));
    v.into_iter().collect()
}

/// One entry of `wp_get_popular_importers()`.
#[derive(Clone, Debug)]
pub struct PopularImporter {
    pub name: String,
    pub description: String,
    pub plugin_slug: String,
    pub importer_id: String,
}

/// `wp_get_popular_importers()`. The api.wordpress.org list is not fetched (no outgoing
/// HTTP): this is PHP's built-in fallback list, which is what PHP shows whenever the API
/// cannot be reached.
pub fn wp_get_popular_importers(ctx: &Ctx) -> IndexMap<String, PopularImporter> {
    let e = |name: String, desc: &str, slug: &str, id: &str| PopularImporter { name, description: __(ctx, desc), plugin_slug: slug.into(), importer_id: id.into() };
    let mut m = IndexMap::new();
    m.insert("blogger".into(), e(__(ctx, "Blogger"), "Import posts, comments, and users from a Blogger blog.", "blogger-importer", "blogger"));
    m.insert("wpcat2tag".into(), e(__(ctx, "Categories and Tags Converter"), "Convert existing categories to tags or tags to categories, selectively.", "wpcat2tag-importer", "wp-cat2tag"));
    m.insert("livejournal".into(), e(__(ctx, "LiveJournal"), "Import posts from LiveJournal using their API.", "livejournal-importer", "livejournal"));
    m.insert("movabletype".into(), e(__(ctx, "Movable Type and TypePad"), "Import posts and comments from a Movable Type or TypePad blog.", "movabletype-importer", "mt"));
    m.insert("rss".into(), e(__(ctx, "RSS"), "Import posts from an RSS feed.", "rss-importer", "rss"));
    m.insert("tumblr".into(), e(__(ctx, "Tumblr"), "Import posts &amp; media from Tumblr using their API.", "tumblr-importer", "tumblr"));
    // RustFolio branding: the importer reads WordPress export files (WXR); name the format.
    let wp_name = if rf_auth::branding::enabled(ctx) { "WordPress (WXR)" } else { "WordPress" };
    m.insert("wordpress".into(), e(wp_name.into(), "Import posts, pages, comments, custom fields, categories, and tags from a WordPress export file.", "wordpress-importer", "wordpress"));
    m
}

/// `get_plugins( '/' . $slug )`: the plugin files (relative to the folder) with a
/// `Plugin Name` header, sorted by name.
fn folder_plugins(ctx: &Ctx, slug: &str) -> Vec<String> {
    let dir = ctx.cfg().plugins_dir().join(slug);
    let mut files: Vec<(String, String)> = Vec::new();
    let mut scan = |path: &std::path::Path, rel_prefix: &str| {
        let Ok(rd) = std::fs::read_dir(path) else { return Vec::new() };
        let mut subdirs = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let p = entry.path();
            if p.is_dir() {
                subdirs.push((p, name));
            } else if name.ends_with(".php") {
                let data = rf_l10n::l10n::get_file_data(ctx, &p.to_string_lossy(), &[("Name", "Plugin Name")], "plugin");
                let pname = data.get("Name").cloned().unwrap_or_default();
                if !pname.is_empty() {
                    files.push((format!("{rel_prefix}{name}"), pname));
                }
            }
        }
        subdirs
    };
    for (p, name) in scan(&dir, "") {
        scan(&p, &format!("{name}/"));
    }
    files.sort_by(|a, b| strnatcasecmp(&a.1, &b.1));
    files.into_iter().map(|(f, _)| f).collect()
}

/// `wp-admin/import.php`.
pub fn import_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "import") {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to import content into this site.")));
    }
    let title = __(ctx, "Import");
    crate::state::set_title(ctx, &title);
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "This screen lists links to plugins to import data from blogging/content management platforms. Choose the platform you want to import from, and click Install Now when you are prompted in the popup window. If your platform is not listed, click the link to search the plugin directory for other importer plugins to see if there is one for your platform."),
            __(ctx, "In previous versions of WordPress, all importers were built-in. They have been turned into plugins since most people only use them once or infrequently.")
        )));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/tools-import-screen/\">Documentation on Import</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
    }
    let popular = if can(ctx, "install_plugins") { wp_get_popular_importers(ctx) } else { IndexMap::new() };
    if let Some(invalid) = get(ctx, "invalid").filter(|i| !i.is_empty() && i != "0")
        && let Some(p) = popular.get(&invalid)
        && p.importer_id != invalid
    {
        return Err(redirect_exit(ctx, &admin_url(ctx, &format!("admin.php?import={}", p.importer_id))));
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "thickbox");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "thickbox");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "plugin-install");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "updates");
    admin_header(ctx)?;
    crate::state::set_parent_file(ctx, "tools.php");
    ctx.echo(&format!("\n<div class=\"wrap\">\n<h1>{}</h1>\n", esc_html(ctx, &title)));
    if let Some(invalid) = get(ctx, "invalid").filter(|i| !i.is_empty() && i != "0") {
        let msg = format!(
            "<strong>{}</strong> {}",
            __(ctx, "Error:"),
            sprintf(&__(ctx, "The %s importer is invalid or is not installed."), &[&format!("<strong>{}</strong>", esc_html(ctx, &invalid))])
        );
        wp_admin_notice(ctx, &msg, &NoticeArgs { additional_classes: vec!["error".into()], ..Default::default() });
    }
    ctx.echo(&format!("<p>{}</p>\n\n", __(ctx, "If you have posts or comments in another system, WordPress can import those into this site. To get started, choose a system to import from below:")));
    // (id, (name, description, install slug))
    type Row = (String, (String, String, Option<String>));
    let mut importers: Vec<Row> = get_importers(ctx).into_iter().map(|(k, (n, d))| (k, (n, d, None))).collect();
    for (pop_id, pop) in &popular {
        if importers.iter().any(|(k, _)| k == pop_id || *k == pop.importer_id) {
            continue;
        }
        importers.push((pop.importer_id.clone(), (pop.name.clone(), pop.description.clone(), Some(pop.plugin_slug.clone()))));
    }
    if importers.is_empty() {
        ctx.echo(&format!("<p>{}</p>", __(ctx, "No importers are available.")));
    } else {
        importers.sort_by(|a, b| strnatcasecmp(&a.1.0, &b.1.0));
        ctx.echo("<table class=\"widefat importers striped\">\n\n\t");
        for (importer_id, (name, desc, install)) in &importers {
            let mut action = String::new();
            let mut installed = false;
            let mut plugin_slug = String::new();
            if let Some(slug) = install {
                plugin_slug = slug.clone();
                if ctx.cfg().plugins_dir().join(slug).exists()
                    && let Some(first) = folder_plugins(ctx, slug).first()
                {
                    let plugin_file = format!("{slug}/{first}");
                    let url = rf_auth::nonces::wp_nonce_url(
                        ctx,
                        &add_query_arg(&[("action", Some("activate")), ("plugin", Some(&plugin_file)), ("from", Some("import"))], &admin_url(ctx, "plugins.php")),
                        &format!("activate-plugin_{plugin_file}"),
                        "_wpnonce",
                    );
                    action = format!("<a href=\"{}\" aria-label=\"{}\">{}</a>", esc_url(ctx, &url), esc_attr(ctx, &sprintf(&__(ctx, "Run %s"), &[name])), __(ctx, "Run Importer"));
                    installed = true;
                }
                if action.is_empty() {
                    let url = rf_auth::nonces::wp_nonce_url(
                        ctx,
                        &add_query_arg(&[("action", Some("install-plugin")), ("plugin", Some(slug)), ("from", Some("import"))], &self_admin_url(ctx, "update.php")),
                        &format!("install-plugin_{slug}"),
                        "_wpnonce",
                    );
                    action = format!(
                        "<a href=\"{}\" class=\"install-now\" data-slug=\"{}\" data-name=\"{}\" aria-label=\"{}\">{}</a>",
                        esc_url(ctx, &url),
                        esc_attr(ctx, slug),
                        esc_attr(ctx, name),
                        esc_attr(ctx, &sprintf(&_x(ctx, "Install %s now", "plugin"), &[name])),
                        _x(ctx, "Install Now", "plugin")
                    );
                }
            } else {
                let url = add_query_arg(&[("import", Some(importer_id))], &self_admin_url(ctx, "admin.php"));
                action = format!("<a href=\"{}\" aria-label=\"{}\">{}</a>", esc_url(ctx, &url), esc_attr(ctx, &sprintf(&__(ctx, "Run %s"), &[name])), __(ctx, "Run Importer"));
                installed = true;
            }
            if !installed {
                let url = add_query_arg(
                    &[
                        ("tab", Some("plugin-information")),
                        ("plugin", Some(&plugin_slug)),
                        ("from", Some("import")),
                        ("TB_iframe", Some("true")),
                        ("width", Some("600")),
                        ("height", Some("550")),
                    ],
                    &admin_url(ctx, "plugin-install.php"),
                );
                action.push_str(&format!(
                    " | <a href=\"{}\" class=\"thickbox open-plugin-details-modal\" aria-label=\"{}\">{}</a>",
                    esc_url(ctx, &url),
                    esc_attr(ctx, &sprintf(&__(ctx, "More information about %s"), &[name])),
                    __(ctx, "Details")
                ));
            }
            ctx.echo(&format!(
                "\n\t\t\t<tr class='importer-item'>\n\t\t\t\t<td class='import-system'>\n\t\t\t\t\t<span class='importer-title'>{name}</span>\n\t\t\t\t\t<span class='importer-action'>{action}</span>\n\t\t\t\t</td>\n\t\t\t\t<td class='desc'>\n\t\t\t\t\t<span class='importer-desc'>{desc}</span>\n\t\t\t\t</td>\n\t\t\t</tr>"
            ));
        }
        ctx.echo("</table>\n\t");
    }
    if can(ctx, "install_plugins") {
        ctx.echo(&format!(
            "<p>{}</p>",
            sprintf(
                &__(ctx, "If the importer you need is not listed, <a href=\"%s\">search the plugin directory</a> to see if an importer is available."),
                &[&esc_url(ctx, &admin_url(ctx, "plugin-install.php?tab=search&type=tag&s=importer"))]
            )
        ));
    }
    do_action(ctx, "import_filters", &[]);
    ctx.echo("\n</div>\n\n");
    wp_print_admin_notice_templates(ctx);
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp_print_admin_notice_templates()` (wp-admin/includes/update.php).
pub fn wp_print_admin_notice_templates(ctx: &Ctx) {
    ctx.echo(&format!(
        "\t<script id=\"tmpl-wp-updates-admin-notice\" type=\"text/html\">\n\t\t<div <# if ( data.id ) {{ #>id=\"{{{{ data.id }}}}\"<# }} #> class=\"notice {{{{ data.className }}}}\"><p>{{{{{{ data.message }}}}}}</p></div>\n\t</script>\n\t<script id=\"tmpl-wp-bulk-updates-admin-notice\" type=\"text/html\">\n\t\t<div id=\"{{{{ data.id }}}}\" class=\"{{{{ data.className }}}} notice <# if ( data.errorMessage ) {{ #>notice-error<# }} else {{ #>notice-success<# }} #>\">\n\t\t\t<p>\n\t\t\t\t<# if ( data.successMessage ) {{ #>\n\t\t\t\t\t{{{{{{ data.successMessage }}}}}}\n\t\t\t\t<# }} #>\n\t\t\t\t<# if ( data.errorMessage ) {{ #>\n\t\t\t\t\t<button class=\"button-link bulk-action-errors-collapsed\" aria-expanded=\"false\">\n\t\t\t\t\t\t{{{{{{ data.errorMessage }}}}}}\n\t\t\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t\t\t\t{}\t\t\t\t\t\t</span>\n\t\t\t\t\t\t<span class=\"toggle-indicator\" aria-hidden=\"true\"></span>\n\t\t\t\t\t</button>\n\t\t\t\t<# }} #>\n\t\t\t</p>\n\t\t\t<# if ( data.errorMessages ) {{ #>\n\t\t\t\t<ul class=\"bulk-action-errors hidden\">\n\t\t\t\t\t<# _.each( data.errorMessages, function( errorMessage ) {{ #>\n\t\t\t\t\t\t<li>{{{{ errorMessage }}}}</li>\n\t\t\t\t\t<# }} ); #>\n\t\t\t\t</ul>\n\t\t\t<# }} #>\n\t\t</div>\n\t</script>\n\t",
        __(ctx, "Show more details")
    ));
}
