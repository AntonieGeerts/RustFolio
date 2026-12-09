//! The RustFolio About screens (`about.php`, `credits.php`, `freedoms.php`, `privacy.php`,
//! `contribute.php`) shown when `RUSTFOLIO_BRANDING` is on.
//!
//! They keep WordPress' markup and CSS (`about__container`, `about__header`,
//! `about__section` …) so the screens look native, but describe RustFolio and credit
//! WordPress as its foundation (GPL). With branding off the WordPress screens are printed
//! unchanged (see the callers in `simple_screens.rs` and rf-admin-site's `about.rs`).

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::util::*;
use rf_auth::branding::{PROJECT_URL, compat_label, product_version};
use rf_core::{Ctx, Response, RfResult};

/// The five tabs: (file, label).
const TABS: [(&str, &str); 5] = [
    ("about.php", "What&#8217;s New"),
    ("credits.php", "Credits"),
    ("freedoms.php", "Freedoms"),
    ("privacy.php", "Privacy"),
    ("contribute.php", "Get Involved"),
];

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// Header with the RustFolio logo, title, subtitle and the tab navigation.
fn header(ctx: &Ctx, active: &str, title: &str, subtitle: &str) {
    let logo = rf_core::links::includes_url(ctx, "images/rustfolio/rustfolio-mark-168.png");
    e(
        ctx,
        &format!(
            "<style id=\"rustfolio-about\">.about__header{{background-image:url({logo});background-size:auto 70%;background-position:right 2rem center;background-color:#f6efe6;color:#1f1b18;}}.about__header-title h1,.about__header-text{{color:#1f1b18;}}</style>\n"
        ),
    );
    e(ctx, "<div class=\"wrap about__container\">\n\n\t<div class=\"about__header\">\n\t\t<div class=\"about__header-title\">\n\t\t\t<h1>");
    e(ctx, &esc_html(ctx, title));
    e(ctx, "</h1>\n\t\t</div>\n\n\t\t<div class=\"about__header-text\">");
    e(ctx, subtitle);
    e(ctx, "</div>\n\t</div>\n\n\t<nav class=\"about__header-navigation nav-tab-wrapper wp-clearfix\" aria-label=\"");
    e(ctx, &esc_attr(ctx, &__(ctx, "Secondary menu")));
    e(ctx, "\">\n");
    for (file, label) in TABS {
        let current = if file == active { " nav-tab-active\" aria-current=\"page" } else { "" };
        e(ctx, &format!("\t\t<a href=\"{file}\" class=\"nav-tab{current}\">{}</a>\n", __(ctx, label)));
    }
    e(ctx, "\t</nav>\n\n");
}

/// One text section: `<h2>` + paragraphs (HTML).
fn section(ctx: &Ctx, heading: &str, paragraphs: &[String]) {
    e(ctx, "\t<div class=\"about__section\">\n\t\t<div class=\"column\">\n");
    e(ctx, &format!("\t\t\t<h2>{heading}</h2>\n"));
    for p in paragraphs {
        e(ctx, &format!("\t\t\t<p>{p}</p>\n"));
    }
    e(ctx, "\t\t</div>\n\t</div>\n\n");
}

/// A row of 2–4 short feature columns: (heading, text).
fn columns(ctx: &Ctx, items: &[(&str, String)]) {
    let n = items.len();
    e(ctx, &format!("\t<div class=\"about__section has-{n}-columns\">\n"));
    for (h, t) in items {
        e(ctx, &format!("\t\t<div class=\"column\">\n\t\t\t<h3>{h}</h3>\n\t\t\t<p>{t}</p>\n\t\t</div>\n"));
    }
    e(ctx, "\t</div>\n\n");
}

fn link(url: &str, text: &str) -> String {
    format!("<a href=\"{url}\">{text}</a>")
}

fn footer(ctx: &Ctx) {
    e(ctx, "\t<hr class=\"is-large\" />\n\n\t<div class=\"return-to-dashboard\">\n\t\t");
    e(ctx, &format!("<a href=\"{}\">{}</a>", esc_url(ctx, &self_admin_url(ctx, "")), __(ctx, "Go to Dashboard &rarr; Home")));
    e(ctx, "\n\t</div>\n</div>\n");
}

/// Print one of the RustFolio About screens (the caller has run `admin_bootstrap`).
/// `page` is the file name (`about.php` …).
pub fn page(ctx: &Ctx, page: &str) -> RfResult<Response> {
    let title = match page {
        "credits.php" => __(ctx, "Credits"),
        "freedoms.php" => __(ctx, "Freedoms"),
        "privacy.php" => __(ctx, "Privacy"),
        "contribute.php" => __(ctx, "Get Involved"),
        _ => _x(ctx, "About", "page title"),
    };
    crate::state::set_title(ctx, &title);
    admin_header(ctx)?;
    let repo = PROJECT_URL;
    let license = rf_core::links::site_url(ctx, "/license.txt");
    match page {
        "credits.php" => {
            header(ctx, page, "Credits", "RustFolio is based on WordPress.");
            section(ctx, "Based on WordPress", &[
                format!(
                    "RustFolio is based on {}, rewritten in Rust. Its data model, screens, block editor, themes, \
                     translations and the static JavaScript and CSS it serves are the work of the WordPress project and its \
                     thousands of contributors, released under the GPL. RustFolio would not exist without them.",
                    link("https://wordpress.org/", "WordPress")
                ),
                format!(
                    "The WordPress contributors are listed on the {}.",
                    link("https://wordpress.org/about/", "WordPress.org about pages")
                ),
            ]);
            columns(ctx, &[
                ("RustFolio", format!("The Rust server, its crates and the RustFolio One theme. Source and contributors: {}.", link(repo, "the RustFolio project"))),
                ("Rust ecosystem", "Built with Tokio, axum, hyper, serde, regex, MySQL and many more open source Rust crates.".to_string()),
                ("Fonts", "RustFolio One bundles Manrope, Instrument Sans, Fira Code and Literata (SIL Open Font License).".to_string()),
            ]);
        }
        "freedoms.php" => {
            header(ctx, page, "The Four Freedoms", "RustFolio is free and open source software");
            section(ctx, "Your rights", &[format!(
                "RustFolio is based on WordPress and comes with the same rights, courtesy of its {}: the GNU General \
                 Public License, version 2 or later.",
                link(&esc_url(ctx, &license), "license")
            )]);
            columns(ctx, &[
                ("The 1st Freedom", __(ctx, "To run the program for any purpose.")),
                ("The 2nd Freedom", __(ctx, "To study how the program works and change it to make it do what you wish.")),
                ("The 3rd Freedom", __(ctx, "To redistribute.")),
                ("The 4th Freedom", __(ctx, "To distribute copies of your modified versions to others.")),
            ]);
            section(ctx, "Built on free software", &[
                "RustFolio is based on WordPress, which is free software released under the GPL. RustFolio keeps the WordPress \
                 copyright notices and the same license."
                    .to_string(),
                format!(
                    "Themes that work with WordPress 7.1.5 work with RustFolio. If you get a theme from another source, make sure \
                     it is GPL-compatible. WordPress is a trademark of the WordPress Foundation; RustFolio is an independent \
                     project and is not endorsed by it ({}).",
                    link("https://wordpressfoundation.org/trademark-policy/", "trademark policy")
                ),
            ]);
        }
        "privacy.php" => {
            header(ctx, page, "Privacy", "RustFolio does not phone home");
            section(ctx, "What RustFolio sends", &[
                "RustFolio does not send usage statistics, and it does not report your version, plugins or themes to anyone. \
                 There are no automatic core update checks."
                    .to_string(),
                "Some features contact third-party services on behalf of your visitors or administrators: \
                 avatars are loaded from Gravatar, embeds fetch content from the embedded site (oEmbed), older browsers load \
                 emoji images from s.w.org, and Site Health checks may contact WordPress.org services. Plugins and themes can \
                 add their own requests."
                    .to_string(),
                format!(
                    "To learn which personal data your site stores, use the {} and suggest text for your site&#8217;s privacy policy.",
                    link(&esc_url(ctx, &admin_url(ctx, "options-privacy.php?tab=policyguide")), "Privacy Policy Guide")
                ),
            ]);
        }
        "contribute.php" => {
            header(ctx, page, "Get Involved", "Help make RustFolio better");
            section(ctx, "RustFolio is an open source project", &[format!(
                "Development happens in the open at {}. Everyone is welcome: users, testers, Rust developers, designers and \
                 translators.",
                link(repo, "the RustFolio project")
            )]);
            columns(ctx, &[
                ("Report issues", format!("Found a page that looks or behaves differently from WordPress 7.1.5? {}.", link(&format!("{repo}/issues"), "Open an issue"))),
                ("Write code", "RustFolio is written in Rust. Pick a crate, port or improve a feature, and check it against WordPress 7.1.5 with the differential test harness.".to_string()),
                ("Test", "Run RustFolio on a copy of an existing site&#8217;s database and tell us what breaks.".to_string()),
                ("Translate", "RustFolio reads the translation files of WordPress 7.1.5, so most screens are already available in your language.".to_string()),
            ]);
        }
        _ => {
            header(ctx, page, &product_version(), &format!("Based on WordPress, rewritten in Rust &#8212; {}", esc_html(ctx, &compat_label())));
            section(ctx, &format!("Welcome to {}", esc_html(ctx, &product_version())), &[
                "RustFolio is based on WordPress 7.1.5, rewritten in Rust. It uses the same database, the same URLs, the same \
                 block themes and the same REST and XML-RPC APIs, and it runs without PHP: one compiled server process serves \
                 your site, the admin and the API."
                    .to_string(),
                format!(
                    "Version {} is an early release. Read the release notes and the known limitations on {}.",
                    esc_html(ctx, rf_core::RUSTFOLIO_VERSION),
                    link(repo, "the project page")
                ),
            ]);
            columns(ctx, &[
                ("Same database", "Point RustFolio at the database of an existing site, or install a new one. The schema, options and content stay exactly as WordPress 7.1.5 stores them.".to_string()),
                ("No PHP", "Every page is rendered by Rust. The JavaScript and CSS of WordPress 7.1.5 are served unchanged, so the block editor and admin work as you know them.".to_string()),
                ("Compatible", format!("{}: themes, REST clients, mobile apps and translations keep working.", esc_html(ctx, &compat_label()))),
            ]);
            columns(ctx, &[
                ("RustFolio One", format!("The default theme, a block theme in the RustFolio colours. {}", link(&esc_url(ctx, &admin_url(ctx, "themes.php")), "Manage themes"))),
                ("Plugins", "PHP plugins do not run in RustFolio. Features are provided by RustFolio itself; a plugin system for Rust and WebAssembly modules is planned.".to_string()),
                ("Based on WordPress", format!("RustFolio is built on the work of the WordPress contributors. {}", link("credits.php", "See the credits"))),
            ]);
        }
    }
    footer(ctx);
    admin_footer(ctx);
    e(ctx, "\n");
    Ok(finish(ctx))
}
