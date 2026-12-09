//! Branding acceptance test (the "full rebrand" pass).
//!
//! With `RUSTFOLIO_BRANDING` on (the default), no user-visible "WordPress" may remain: the
//! test crawls the front end and wp-login.php anonymously, every wp-admin screen reachable
//! from the admin menu as the administrator, the installer screens (no wp-config.php, empty
//! database, already installed), the static readme.html, and the emails RustFolio sends,
//! and checks every visible text node, `<title>`, `alt`, `title`, `aria-label`,
//! `placeholder` and button value.
//!
//! The only allowed mentions are factual compatibility / credit statements, listed in
//! [`ALLOWED`] with the reason for each.
//!
//! With branding off, output stays byte-identical to PHP WordPress: that is what every
//! other parity test (`php_parity.rs`, `e2e.rs`, rf-difftest) checks, because they all run
//! with `RUSTFOLIO_BRANDING` false. [`branding_off_is_wordpress`] adds a direct check here.
//!
//! `RF_BRAND_DUMP=1` prints every offending occurrence with its URL and context.

mod common;

use rf_core::http::{Request, Response, parse_str};
use rf_core::{App, AppBuilder};
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

const HOST: &str = "127.0.0.1:8081";

/// Allowed visible mentions of "WordPress" (regexes matched around each occurrence) and why.
const ALLOWED: &[(&str, &str)] = &[
    // The compatibility claim in the admin footer / about page: RustFolio runs WordPress
    // 7.1.5 databases, themes and clients.
    (r"WordPress 7\.1\.5 compatible", "compatibility statement"),
    (r"WordPress \d+\.\d+(\.\d+)? compatib", "compatibility statement"),
    // Credits / licence attribution (GPL requires keeping the copyright notices).
    (r"based on WordPress", "credit"),
    (r"WordPress contributors", "credit"),
    (r"(the )?WordPress project", "credit"),
    (r"WordPress Foundation", "credit (trademark owner)"),
    (r"WordPress is a trademark", "trademark notice"),
    (r"WordPress copyright", "licence attribution"),
    // Importing a WordPress export file is a factual description of the data format.
    (r"WordPress eXtended RSS|\(WXR\)|WXR|Import from WordPress|WordPress export|WordPress Importer", "data format"),
    // The real external directories / services RustFolio links to by name.
    (r"WordPress\.org", "name of the external wordpress.org service"),
    // Third-party theme/plugin metadata shown as data (e.g. "Requires WordPress 6.7" of a
    // theme): a compatibility statement about the WordPress API level.
    (r"(Requires|requires) WordPress|WordPress version|version of WordPress|versions of WordPress|WordPress %s|WordPress [0-9]", "compatibility statement"),
];

/// One finding: where, and the text around it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Finding {
    url: String,
    context: String,
}

// ------------------------------------------------------------------------------------
// HTML → visible strings
// ------------------------------------------------------------------------------------

fn decode(s: &str) -> String {
    s.replace("&#8211;", "–")
        .replace("&#8212;", "—")
        .replace("&lsaquo;", "‹")
        .replace("&rsaquo;", "›")
        .replace("&nbsp;", " ")
        .replace("&#8217;", "’")
        .replace("&#8220;", "“")
        .replace("&#8221;", "”")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&amp;", "&")
}

/// The strings a user can see: text nodes outside `<script>`/`<style>`/comments, `<title>`,
/// and the `alt` / `title` / `aria-label` / `placeholder` / `aria-description` attributes and
/// submit/button values.
fn visible_strings(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let attr_re = regex::Regex::new(
        r#"(?is)\s(alt|title|aria-label|aria-description|placeholder|value|content|data-title|label)\s*=\s*("([^"]*)"|'([^']*)')"#,
    )
    .unwrap();
    const INLINE: &[&str] = &["a", "strong", "em", "b", "i", "span", "code", "abbr", "small", "sup", "sub", "kbd", "cite", "q"];
    fn flush(run: &mut String, out: &mut Vec<String>) {
        let t = run.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            out.push(decode(&t));
        }
        run.clear();
    }
    let mut run = String::new();
    let mut i = 0;
    let b = html.as_bytes();
    let lower = html.to_ascii_lowercase();
    while i < b.len() {
        if b[i] == b'<' {
            if lower[i..].starts_with("<!--") {
                i = lower[i..].find("-->").map_or(b.len(), |e| i + e + 3);
                continue;
            }
            let end = match html[i..].find('>') {
                Some(e) => i + e + 1,
                None => b.len(),
            };
            let tag = &html[i..end];
            let tl = tag.to_ascii_lowercase();
            let name: String = tl[1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            let is_button_value = name == "input" && (tl.contains("type=\"submit\"") || tl.contains("type=\"button\""))
                || name == "button";
            for c in attr_re.captures_iter(tag) {
                let a = c[1].to_ascii_lowercase();
                let v = c.get(3).or(c.get(4)).map_or("", |m| m.as_str());
                if a == "value" && !is_button_value {
                    continue;
                }
                if a == "content" && !(name == "meta" && (tl.contains("name=\"generator\"") || tl.contains("name=\"description\""))) {
                    continue;
                }
                out.push(decode(v));
            }
            // Script/style bodies are code; a textarea holds editable data (theme files,
            // custom CSS, Site Health's copy-paste report).
            // Inline elements do not end a run of text ("based on <a>WordPress</a>" is read
            // as one phrase); every other tag does.
            let name_plain = name.trim_start_matches('/');
            if !INLINE.contains(&name_plain) {
                flush(&mut run, &mut out);
            }
            if name == "script" || name == "style" || name == "textarea" {
                let close = format!("</{name}");
                i = lower[end..].find(&close).map_or(b.len(), |e| end + e);
                continue;
            }
            i = end;
        } else {
            let end = html[i..].find('<').map_or(b.len(), |e| i + e);
            run.push_str(&html[i..end]);
            i = end;
        }
    }
    flush(&mut run, &mut out);
    out
}

/// String literals inside inline scripts that mention "WordPress" (localized UI strings).
fn script_strings(html: &str) -> Vec<String> {
    let re = regex::Regex::new(r#"(?s)<script[^>]*>(.*?)</script>"#).unwrap();
    let lit = regex::Regex::new(r#""((?:[^"\\]|\\.)*WordPress(?:[^"\\]|\\.)*)""#).unwrap();
    let mut out = Vec::new();
    for c in re.captures_iter(html) {
        for l in lit.captures_iter(&c[1]) {
            out.push(l[1].replace("\\/", "/"));
        }
    }
    out
}

fn allowed_re() -> Vec<regex::Regex> {
    ALLOWED.iter().map(|(r, _)| regex::Regex::new(r).unwrap()).collect()
}

/// Every occurrence of "WordPress" in `s` that no allow-list entry covers.
fn offending(s: &str, allowed: &[regex::Regex]) -> Vec<String> {
    let mut bad = Vec::new();
    // Spans covered by an allowed phrase.
    let mut covered: Vec<(usize, usize)> = Vec::new();
    for re in allowed {
        for m in re.find_iter(s) {
            covered.push((m.start(), m.end()));
        }
    }
    for (pos, _) in s.match_indices("WordPress") {
        // The runtime rule (`rf_auth::branding::is_kept_mention`: service names, compatibility
        // statements, credits, identifiers) or one of the phrases above.
        if rf_auth::branding::is_kept_mention(s, pos) || covered.iter().any(|&(a, e)| a <= pos && pos < e) {
            continue;
        }
        let lo = s[..pos].char_indices().rev().nth(60).map_or(0, |(i, _)| i);
        let hi = s[pos..].char_indices().nth(70).map_or(s.len(), |(i, _)| pos + i);
        bad.push(s[lo..hi].replace('\n', " "));
    }
    bad
}

// ------------------------------------------------------------------------------------
// Requests
// ------------------------------------------------------------------------------------

type Jar = Vec<(String, String)>;

fn request(app: &Arc<App>, method: &str, path: &str, form: &[(&str, &str)], jar: &Jar) -> Response {
    let mut req = Request::get(path);
    req.method = method.to_string();
    req.host = HOST.into();
    req.headers.insert("host".into(), HOST.into());
    req.headers.insert(
        "user-agent".into(),
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36".into(),
    );
    if method == "POST" {
        let body = form
            .iter()
            .map(|(k, v)| format!("{}={}", rf_core::util::urlencode(k), rf_core::util::urlencode(v)))
            .collect::<Vec<_>>()
            .join("&");
        req.headers.insert("content-type".into(), "application/x-www-form-urlencoded".into());
        req.post = parse_str(&body);
        req.body = body.into_bytes();
    }
    for (k, v) in jar {
        req.cookies.insert(k.clone(), rf_core::util::urldecode(v));
    }
    if !jar.is_empty() {
        req.headers.insert("cookie".into(), jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; "));
    }
    rustfolio::dispatch::dispatch(app.clone(), req)
}

fn jar_of(resp: &Response) -> Jar {
    resp.headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, c)| {
            let (k, v) = c.split(';').next()?.split_once('=')?;
            let v = v.trim();
            (v != "deleted" && !v.is_empty() && !c.to_lowercase().contains("max-age=0"))
                .then(|| (k.trim().to_string(), v.to_string()))
        })
        .collect()
}

fn header<'a>(resp: &'a Response, name: &str) -> Option<&'a str> {
    resp.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// Branding-on App on a fresh copy of `wp_ref`; sent mail is collected in `mails`.
fn branded_app(db: &str, mails: Arc<Mutex<Vec<rf_login::mail::OutgoingMail>>>) -> Option<Arc<App>> {
    if !common::db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return None;
    }
    let mut b = rf_core::testing::test_builder(db);
    // The reference database was installed by PHP WordPress: its sample content ("Welcome
    // to WordPress. This is your first post.", "A WordPress Commenter") is user content.
    // Make it what a branded RustFolio install writes (checked by
    // `branding_on_installer_screens`).
    if let Some(d) = b.db.as_ref() {
        for sql in [
            "UPDATE wp_posts SET post_content = REPLACE(post_content, 'WordPress', 'RustFolio'), post_title = REPLACE(post_title, 'WordPress', 'RustFolio')",
            "UPDATE wp_comments SET comment_author = REPLACE(comment_author, 'WordPress', 'RustFolio'), comment_content = REPLACE(comment_content, 'WordPress', 'RustFolio')",
        ] {
            d.query(sql, ()).unwrap();
        }
    }
    configure(&mut b, true, mails);
    rustfolio::boot::register_all(&mut b);
    Some(b.build())
}

fn configure(b: &mut AppBuilder, branding: bool, mails: Arc<Mutex<Vec<rf_login::mail::OutgoingMail>>>) {
    b.cfg.constants.insert("RUSTFOLIO_BRANDING".into(), if branding { "1" } else { "" }.into());
    for c in ["DISABLE_WP_CRON", "WP_HTTP_BLOCK_EXTERNAL", "AUTOMATIC_UPDATER_DISABLED"] {
        b.cfg.constants.insert(c.into(), "1".into());
    }
    b.registry::<rf_login::mail::MailTransport>().set(move |_, m| {
        mails.lock().unwrap().push(m.clone());
        Ok(())
    });
}

struct Crawl {
    allowed: Vec<regex::Regex>,
    findings: BTreeSet<Finding>,
    script_findings: BTreeSet<Finding>,
    pages: usize,
}

impl Crawl {
    fn new() -> Crawl {
        Crawl { allowed: allowed_re(), findings: BTreeSet::new(), script_findings: BTreeSet::new(), pages: 0 }
    }

    fn check_html(&mut self, url: &str, html: &str) {
        self.pages += 1;
        if let Ok(dir) = std::env::var("RF_BRAND_SAVE") {
            let slug: String = url.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(format!("{dir}/{slug}.html"), html);
        }
        for s in visible_strings(html) {
            for ctx in offending(&s, &self.allowed) {
                self.findings.insert(Finding { url: url.to_string(), context: ctx });
            }
        }
        for s in script_strings(html) {
            for ctx in offending(&s, &self.allowed) {
                self.script_findings.insert(Finding { url: url.to_string(), context: ctx });
            }
        }
    }

    fn check_text(&mut self, url: &str, text: &str) {
        for ctx in offending(text, &self.allowed) {
            self.findings.insert(Finding { url: url.to_string(), context: ctx });
        }
    }

    fn report(&self) -> String {
        let mut s = String::new();
        // Group by context to keep the report short.
        let mut by_ctx: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
        for f in &self.findings {
            by_ctx.entry(&f.context).or_default().push(&f.url);
        }
        for (ctx, urls) in &by_ctx {
            s.push_str(&format!("{ctx:?}\n    on {} page(s): {}\n", urls.len(), urls.iter().take(4).cloned().collect::<Vec<_>>().join(" ")));
        }
        if !self.script_findings.is_empty() {
            s.push_str("--- in inline script strings ---\n");
            let mut by_ctx: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
            for f in &self.script_findings {
                by_ctx.entry(&f.context).or_default().push(&f.url);
            }
            for (ctx, urls) in &by_ctx {
                s.push_str(&format!("{ctx:?}\n    on {} page(s): {}\n", urls.len(), urls.iter().take(4).cloned().collect::<Vec<_>>().join(" ")));
            }
        }
        s
    }

    fn finish(&self, what: &str) {
        let report = self.report();
        if std::env::var("RF_BRAND_DUMP").is_ok() {
            eprintln!("=== {what}: {} pages ===\n{report}", self.pages);
        }
        assert!(
            self.findings.is_empty() && self.script_findings.is_empty(),
            "{what}: visible \"WordPress\" left on {} of the crawled pages:\n{report}",
            self.pages
        );
    }
}

/// Links worth following from an admin page: same-site wp-admin screens, no state-changing
/// GET actions.
fn admin_links(html: &str) -> Vec<String> {
    let re = regex::Regex::new(r#"href=["']([^"'#]+)["']"#).unwrap();
    let mut out = Vec::new();
    for c in re.captures_iter(html) {
        let href = decode(&c[1]);
        let path = if let Some(p) = href.strip_prefix(&format!("http://{HOST}")) {
            p.to_string()
        } else if href.starts_with("/wp-admin/") {
            href.clone()
        } else if !href.contains("://") && !href.starts_with('/') && href.contains(".php") {
            format!("/wp-admin/{href}")
        } else {
            continue;
        };
        if !path.starts_with("/wp-admin/") {
            continue;
        }
        let lower = path.to_lowercase();
        let unsafe_get = ["nonce", "action=", "logout", "delete", "trash", "activate", "deactivate", "untrash", "spam",
            "approve", "export.php?download", "admin-ajax", "load-scripts", "load-styles", "async-upload",
            "customize.php", "update.php", "post.php?", "paged=", "orderby=", "&s=", "?s=", "mode=", "m=", "author="];
        if unsafe_get.iter().any(|u| lower.contains(u)) && !lower.contains("site-health.php?tab=") {
            continue;
        }
        out.push(path);
    }
    out
}

#[test]
fn branding_on_has_no_visible_wordpress() {
    let mails = Arc::new(Mutex::new(Vec::new()));
    let Some(app) = branded_app("rf_test_branding_crawl", mails.clone()) else { return };
    let mut crawl = Crawl::new();
    let none: Jar = Vec::new();

    // Anonymous front end, login and misc entry scripts.
    for path in [
        "/",
        "/?p=1",
        "/?page_id=2",
        "/?s=hello",
        "/?s=no-such-thing-xyz",
        "/?cat=1",
        "/?author=1",
        "/?m=2026",
        "/?p=999999",
        "/no-such-page-xyz/",
        "/wp-login.php",
        "/wp-login.php?action=lostpassword",
        "/wp-login.php?action=register",
        "/wp-login.php?checkemail=confirm",
        "/wp-login.php?action=rp&key=bad&login=admin",
        "/wp-login.php?action=resetpass",
        "/wp-login.php?loggedout=true",
        "/wp-login.php?action=confirmaction",
        "/wp-signup.php",
        "/wp-activate.php",
        "/wp-comments-post.php",
        "/wp-admin/install.php",
        "/wp-admin/setup-config.php",
        "/wp-admin/upgrade.php",
        "/wp-admin/maint/repair.php",
        "/wp-trackback.php",
        "/wp-mail.php",
        "/xmlrpc.php",
        "/?feed=rss2",
    ] {
        let r = request(&app, "GET", path, &[], &none);
        crawl.check_html(path, &String::from_utf8_lossy(&r.body));
    }
    // Failed login and the lost-password email.
    let r = request(&app, "POST", "/wp-login.php", &[("log", "admin"), ("pwd", "wrong"), ("testcookie", "1")], &none);
    crawl.check_html("POST /wp-login.php (wrong password)", &String::from_utf8_lossy(&r.body));
    let r = request(&app, "POST", "/wp-login.php?action=lostpassword", &[("user_login", "admin")], &none);
    crawl.check_html("POST lostpassword", &String::from_utf8_lossy(&r.body));
    // An anonymous comment (moderation / notification emails).
    let r = request(
        &app,
        "POST",
        "/wp-comments-post.php",
        &[("comment_post_ID", "1"), ("author", "Visitor"), ("email", "visitor@example.com"), ("comment", "A branded comment test"), ("url", "")],
        &none,
    );
    crawl.check_html("POST wp-comments-post.php", &String::from_utf8_lossy(&r.body));

    // Log in as the administrator.
    let test_cookie: Jar = vec![("wordpress_test_cookie".into(), "WP%20Cookie%20check".into())];
    let r = request(&app, "POST", "/wp-login.php", &[("log", "admin"), ("pwd", "admin"), ("testcookie", "1"), ("redirect_to", "/wp-admin/")], &test_cookie);
    assert_eq!(r.status, 302, "login failed");
    let jar = jar_of(&r);

    // Crawl wp-admin.
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    for p in [
        "/wp-admin/",
        "/wp-admin/about.php",
        "/wp-admin/credits.php",
        "/wp-admin/freedoms.php",
        "/wp-admin/privacy.php",
        "/wp-admin/contribute.php",
        "/wp-admin/site-health.php?tab=debug",
        "/wp-admin/update-core.php",
        "/wp-admin/import.php",
        "/wp-admin/export.php",
        "/wp-admin/plugin-install.php",
        "/wp-admin/theme-install.php",
        "/wp-admin/post-new.php",
        "/wp-admin/post.php?post=1&action=edit",
        "/wp-admin/site-editor.php",
        "/wp-admin/customize.php",
        "/wp-admin/user-new.php",
        "/wp-admin/profile.php",
        "/wp-admin/options-privacy.php",
        "/wp-admin/erase-personal-data.php",
        "/wp-admin/export-personal-data.php",
        "/wp-admin/authorize-application.php",
        "/wp-admin/nav-menus.php",
        "/wp-admin/widgets.php",
        "/wp-admin/user-edit.php?user_id=1",
        "/wp-admin/comment.php?action=editcomment&c=1",
        "/wp-admin/term.php?taxonomy=category&tag_ID=1",
        "/wp-admin/edit.php?post_type=wp_block",
        "/wp-admin/post.php?post=2&action=edit",
        "/wp-admin/options.php",
        "/wp-admin/link-manager.php",
        "/wp-admin/my-sites.php",
        "/wp-admin/moderation.php",
        "/wp-admin/press-this.php",
        "/wp-admin/upload.php?mode=list",
        "/wp-admin/site-health.php?tab=debug",
    ] {
        queue.push_back(p.to_string());
    }
    let limit: usize = std::env::var("RF_BRAND_MAX_PAGES").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
    while let Some(path) = queue.pop_front() {
        if !seen.insert(path.clone()) || seen.len() > limit {
            continue;
        }
        let r = request(&app, "GET", &path, &[], &jar);
        let body = String::from_utf8_lossy(&r.body).into_owned();
        if r.status == 302 {
            continue;
        }
        crawl.check_html(&path, &body);
        for l in admin_links(&body) {
            if !seen.contains(&l) {
                queue.push_back(l);
            }
        }
    }

    // The other notification emails RustFolio sends (as the administrator).
    {
        let ctx = common::ctx_for(&app, Request::get("/wp-admin/"), "wp-admin/index.php");
        rf_auth::authenticate::wp_set_current_user(&ctx, 1);
        rf_login::user::register_new_user(&ctx, "newbie", "newbie@example.com").unwrap().unwrap();
        rf_login::user::wp_site_admin_email_change_notification(&ctx, "old@example.com", "new@example.com", "admin_email");
        rf_login::user::update_option_new_admin_email(&ctx, &rf_core::Value::Null, "newadmin@example.com").unwrap();
        rf_login::notify::wp_notify_postauthor(&ctx, 1).unwrap();
        rf_login::notify::wp_notify_moderator(&ctx, 1).unwrap();
        for action in ["export_personal_data", "remove_personal_data"] {
            let id = rf_login::user_request::wp_create_user_request(&ctx, "visitor@example.com", action, &rf_core::Value::Null, "pending")
                .unwrap()
                .unwrap();
            rf_login::user_request::wp_send_user_request(&ctx, id).unwrap().unwrap();
        }
    }

    // Emails sent along the way.
    for m in mails.lock().unwrap().iter() {
        let url = format!("mail: {}", m.subject);
        crawl.check_text(&url, &m.subject);
        crawl.check_text(&url, &m.body);
        crawl.check_text(&url, &m.from_name);
        if m.from.starts_with("wordpress@") {
            crawl.findings.insert(Finding { url, context: format!("default From address {} (should be rustfolio@)", m.from) });
        }
    }
    assert!(mails.lock().unwrap().len() >= 8, "expected the password reset, comment, registration, admin email and privacy emails");
    eprintln!("crawled {} pages, {} emails", crawl.pages, mails.lock().unwrap().len());
    crawl.finish("branding on");
}

/// The installer screens: no wp-config.php (setup-config.php) and an empty database
/// (install.php).
#[test]
fn branding_on_installer_screens() {
    if !common::db_available() {
        eprintln!("SKIP: dev MySQL not running");
        return;
    }
    let mut crawl = Crawl::new();
    // No wp-config.php: a temporary web root with the real directories linked in.
    let root = std::env::temp_dir().join(format!("rf-branding-noconfig-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let web = rf_core::testing::web_root();
    for entry in std::fs::read_dir(&web).unwrap().flatten() {
        let name = entry.file_name();
        if name == "wp-config.php" {
            continue;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(entry.path(), root.join(&name)).unwrap();
    }
    let (app, _signal) = rustfolio::boot::boot_no_config(root.clone());
    for path in ["/wp-admin/setup-config.php", "/wp-admin/setup-config.php?step=0", "/wp-admin/setup-config.php?step=1"] {
        let mut req = Request::get(path);
        req.host = HOST.into();
        req.headers.insert("host".into(), HOST.into());
        let r = rustfolio::dispatch::dispatch_no_config(app.clone(), req);
        crawl.check_html(path, &String::from_utf8_lossy(&r.body));
    }
    let mut req = Request::get("/wp-login.php?setup-config");
    req.host = HOST.into();
    let r = rustfolio::dispatch::dispatch_no_config(app.clone(), req);
    crawl.check_html("/wp-login.php?setup-config (no config)", &String::from_utf8_lossy(&r.body));
    let _ = std::fs::remove_dir_all(&root);

    // Empty database: install.php.
    let db_name = "rf_test_branding_install";
    let admin = rf_core::db::Db::connect(&rf_core::testing::test_config("wp_ref")).unwrap();
    admin.query(&format!("DROP DATABASE IF EXISTS `{db_name}`"), ()).unwrap();
    admin.query(&format!("CREATE DATABASE `{db_name}` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci"), ()).unwrap();
    let cfg = rf_core::testing::test_config(db_name);
    let db = rf_core::db::Db::connect(&cfg).unwrap();
    let mut b = AppBuilder::new(cfg, Some(db));
    let install_mails = Arc::new(Mutex::new(Vec::new()));
    configure(&mut b, true, install_mails.clone());
    rustfolio::boot::register_all(&mut b);
    let app = b.build();
    for path in ["/", "/wp-admin/install.php", "/wp-admin/install.php?step=1", "/wp-login.php"] {
        let r = request(&app, "GET", path, &[], &Vec::new());
        crawl.check_html(path, &String::from_utf8_lossy(&r.body));
    }
    // Run the installation: the success screen, the "New Site" email and the sample content.
    let r = request(
        &app,
        "POST",
        "/wp-admin/install.php?step=2",
        &[
            ("weblog_title", "Branded Site"),
            ("user_name", "admin"),
            ("admin_password", "a-strong-Passw0rd!"),
            ("admin_password2", "a-strong-Passw0rd!"),
            ("pw_weak", "1"),
            ("admin_email", "admin@example.com"),
            ("blog_public", "1"),
            ("language", ""),
        ],
        &Vec::new(),
    );
    crawl.check_html("POST /wp-admin/install.php?step=2", &String::from_utf8_lossy(&r.body));
    for m in install_mails.lock().unwrap().iter() {
        crawl.check_text(&format!("mail: {}", m.subject), &format!("{}\n{}\n{}", m.subject, m.body, m.from_name));
        // The "--The RustFolio Team" signature links to the project, not wordpress.org.
        assert!(!m.body.contains("Team\nhttps://wordpress.org/"), "install email signature: {}", m.body);
    }
    assert!(!install_mails.lock().unwrap().is_empty(), "the installer sends the new-site email");
    let db = rf_core::db::Db::connect(&rf_core::testing::test_config(db_name)).unwrap();
    for sql in [
        "SELECT CONCAT(post_title, ' ', post_content) FROM wp_posts WHERE post_status <> 'auto-draft'",
        "SELECT CONCAT(comment_author, ' ', comment_content) FROM wp_comments",
        "SELECT option_value FROM wp_options WHERE option_name IN ('blogname', 'blogdescription')",
    ] {
        for v in db.get_col(sql, ()).unwrap() {
            crawl.check_text(&format!("installed content: {sql}"), &v);
        }
    }
    // The sample commenter links to the project (WordPress: https://wordpress.org/).
    assert_eq!(
        db.get_var("SELECT comment_author_url FROM wp_comments WHERE comment_ID = 1", ()).unwrap().as_deref(),
        Some(rf_auth::branding::PROJECT_URL)
    );
    crawl.finish("installer");
}

/// readme.html and license.txt served from the web root.
#[test]
fn branding_static_files() {
    let web = rf_core::testing::web_root();
    let mut crawl = Crawl::new();
    let cfg = rf_core::Config::parse_wp_config("", web.clone());
    let readme_path = rustfolio::branding::static_override(&cfg, "readme.html").expect("branded readme.html");
    let readme = std::fs::read_to_string(readme_path).unwrap();
    crawl.check_html("/readme.html", &readme);
    crawl.finish("static files");
    let license = std::fs::read_to_string(rustfolio::branding::static_override(&cfg, "license.txt").unwrap()).unwrap();
    // Branding off: WordPress' own files.
    let off = rf_core::Config::parse_wp_config("define( 'RUSTFOLIO_BRANDING', false );", web.clone());
    assert_eq!(rustfolio::branding::static_override(&off, "readme.html"), None);
    assert_eq!(rustfolio::branding::static_override(&cfg, "index.php"), None);
    assert!(license.contains("GNU GENERAL PUBLIC LICENSE"), "license.txt keeps the GPL text");
    assert!(license.contains("WordPress"), "license.txt keeps the WordPress attribution");
    assert!(license.contains("RustFolio"), "license.txt names RustFolio");
}

/// With branding off, the RustFolio layer leaves WordPress' strings alone.
#[test]
fn branding_off_is_wordpress() {
    if !common::db_available() {
        return;
    }
    let mut b = rf_core::testing::test_builder("rf_test_branding_off");
    configure(&mut b, false, Arc::new(Mutex::new(Vec::new())));
    rustfolio::boot::register_all(&mut b);
    let app = b.build();
    let r = request(&app, "GET", "/wp-login.php", &[], &Vec::new());
    let body = String::from_utf8_lossy(&r.body);
    assert!(body.contains("Powered by WordPress"), "{body:.400}");
    // The reference site's own name ("RustFolio Reference", blogname) is site content.
    let without_site_name = body.replace("RustFolio Reference", "");
    assert!(!without_site_name.contains("RustFolio"), "{without_site_name}");
    let _ = header(&r, "content-type");
}

#[test]
fn visible_string_extraction() {
    let v = visible_strings(
        "<title>A &lsaquo; B &#8212; WordPress</title><script>var x=\"WordPress\";</script><!-- WordPress --><p title=\"About WordPress\">Hi <b>there</b></p><input type=\"submit\" value=\"Go\"><input type=\"hidden\" value=\"WordPress\">",
    );
    assert_eq!(v, vec!["A ‹ B — WordPress", "About WordPress", "Hi there", "Go"]);
    let a = allowed_re();
    assert!(offending("RustFolio 0.0.1 · WordPress 7.1.5 compatible", &a).is_empty());
    assert_eq!(offending("Welcome to WordPress!", &a).len(), 1);
    assert!(offending("Search WordPress.org themes", &a).is_empty());
}

/// Cost of the branding layer (gettext filters etc.): median request time of a few pages
/// with branding on vs off. `cargo test --release -p rustfolio --test branding -- --ignored
/// --nocapture branding_overhead`.
#[test]
#[ignore]
fn branding_overhead() {
    if !common::db_available() {
        return;
    }
    let pages = ["/wp-login.php", "/", "/wp-admin/index.php", "/wp-admin/options-general.php", "/wp-admin/edit.php"];
    let mut results: Vec<(String, f64, f64)> = pages.iter().map(|p| (p.to_string(), 0.0, 0.0)).collect();
    for branding in [false, true] {
        let mut b = rf_core::testing::test_builder(if branding { "rf_test_branding_bench_on" } else { "rf_test_branding_bench_off" });
        configure(&mut b, branding, Arc::new(Mutex::new(Vec::new())));
        rustfolio::boot::register_all(&mut b);
        let app = b.build();
        let test_cookie: Jar = vec![("wordpress_test_cookie".into(), "WP%20Cookie%20check".into())];
        let r = request(&app, "POST", "/wp-login.php", &[("log", "admin"), ("pwd", "admin"), ("testcookie", "1")], &test_cookie);
        let jar = jar_of(&r);
        for (i, p) in pages.iter().enumerate() {
            let jar = if p.starts_with("/wp-admin") { jar.clone() } else { Vec::new() };
            for _ in 0..5 {
                request(&app, "GET", p, &[], &jar);
            }
            let mut t: Vec<f64> = (0..41)
                .map(|_| {
                    let s = std::time::Instant::now();
                    request(&app, "GET", p, &[], &jar);
                    s.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            t.sort_by(|a, b| a.partial_cmp(b).unwrap());
            if branding { results[i].2 = t[20] } else { results[i].1 = t[20] }
        }
    }
    eprintln!("{:<32} {:>10} {:>10} {:>8}", "page", "off ms", "on ms", "delta");
    for (p, off, on) in results {
        eprintln!("{p:<32} {off:>10.2} {on:>10.2} {:>7.1}%", (on - off) / off * 100.0);
    }
}

/// RustFolio One (the default theme with branding on): front pages without any visible
/// "WordPress", and the RustFolio mark as the header's site logo while no custom logo is set.
#[test]
fn branding_rustfolio_one_front() {
    let mails = Arc::new(Mutex::new(Vec::new()));
    let Some(app) = branded_app("rf_test_branding_r1", mails) else { return };
    let ctx = rf_core::Ctx::new(app.clone(), Request::get("/"));
    ctx.db()
        .query("UPDATE wp_options SET option_value = 'rustfolio-one' WHERE option_name IN ('template', 'stylesheet')", ())
        .unwrap();
    drop(ctx);
    let mut crawl = Crawl::new();
    for path in ["/", "/?p=1", "/?page_id=2", "/?s=hello", "/no-such-page-xyz/"] {
        let r = request(&app, "GET", path, &[], &Vec::new());
        let body = String::from_utf8_lossy(&r.body).into_owned();
        if path == "/" {
            assert!(body.contains("wp-block-site-logo"), "site logo block rendered");
            assert!(body.contains("images/rustfolio/rustfolio-mark-168.png\" class=\"custom-logo\""), "RustFolio mark as logo fallback");
        }
        crawl.check_html(path, &body);
    }
    crawl.finish("RustFolio One front end");
}
