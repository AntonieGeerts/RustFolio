//! Test harness: throwaway PHP WordPress copies served by `php -S`, scratch databases, and a
//! RustFolio app that dispatches requests to rf-install's handlers the way the server does.
#![allow(dead_code)]

use rf_core::db::Db;
use rf_core::http::parse_str;
use rf_core::routes::Routes;
use rf_core::testing::{TEST_DB_HOST, TEST_DB_PASS, TEST_DB_PORT, TEST_DB_USER, test_config};
use rf_core::{App, AppBuilder, Config, Ctx, Request, Response, RfError};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

pub const WP_SOURCE: &str = "/var/www/wprust/wordpress";
pub const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
pub const UA_MOBILE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

/// The fixed dev salts of `rf_core::testing::test_config`, as wp-config.php lines.
pub const TEST_SALTS: &str = "define( 'AUTH_KEY', 'rp-dev-auth_key' );\ndefine( 'SECURE_AUTH_KEY', 'rp-dev-secure_auth_key' );\n\
define( 'LOGGED_IN_KEY', 'rp-dev-logged_in_key' );\ndefine( 'NONCE_KEY', 'rp-dev-nonce_key' );\n\
define( 'AUTH_SALT', 'rp-dev-auth_salt' );\ndefine( 'SECURE_AUTH_SALT', 'rp-dev-secure_auth_salt' );\n\
define( 'LOGGED_IN_SALT', 'rp-dev-logged_in_salt' );\ndefine( 'NONCE_SALT', 'rp-dev-nonce_salt' );\n";

const MU_PLUGIN: &str = r#"<?php
// RustFolio test harness: no network access (like RustFolio), optional fake translations list.
add_filter( 'pre_http_request', function () { return new WP_Error( 'http_request_failed', 'offline' ); } );
add_filter( 'translations_api', function ( $res ) {
	$f = WP_CONTENT_DIR . '/rf-fake-translations.json';
	if ( file_exists( $f ) ) { return json_decode( file_get_contents( $f ), true ); }
	return $res;
} );
"#;

/// Whether the PHP CLI and the dev MySQL server are available.
pub fn environment_ok() -> bool {
    let php = Command::new("php")
        .arg("-v")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    php && Path::new(WP_SOURCE).join("wp-settings.php").exists() && admin_db().is_some()
}

/// Admin connection to the dev MySQL server.
pub fn admin_db() -> Option<Db> {
    let db = Db::connect(&test_config(rf_core::testing::REFERENCE_DB)).ok()?;
    db.get_var("SELECT 1", ()).ok()?;
    Some(db)
}

pub fn create_empty_db(name: &str) {
    assert!(name.starts_with("rf_test_"));
    let a = admin_db().unwrap();
    a.query(&format!("DROP DATABASE IF EXISTS `{name}`"), ())
        .unwrap();
    a.query(
        &format!(
            "CREATE DATABASE `{name}` DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci"
        ),
        (),
    )
    .unwrap();
}

/// A copy of the pristine reference install.
pub fn create_reference_copy(name: &str) {
    create_empty_db(name);
    let a = admin_db().unwrap();
    for t in a.get_col("SHOW TABLES", ()).unwrap() {
        a.query(
            &format!("CREATE TABLE `{name}`.`{t}` LIKE `wp_ref`.`{t}`"),
            (),
        )
        .unwrap();
        a.query(
            &format!("INSERT INTO `{name}`.`{t}` SELECT * FROM `wp_ref`.`{t}`"),
            (),
        )
        .unwrap();
    }
}

pub fn drop_db(name: &str) {
    if let Some(a) = admin_db() {
        let _ = a.query(&format!("DROP DATABASE IF EXISTS `{name}`"), ());
    }
}

/// The wp-config.php used by both PHP and RustFolio test sites.
pub fn wp_config_php(db_name: &str, extra: &str) -> String {
    format!(
        "<?php\ndefine( 'DB_NAME', '{db_name}' );\ndefine( 'DB_USER', '{TEST_DB_USER}' );\ndefine( 'DB_PASSWORD', '{TEST_DB_PASS}' );\n\
define( 'DB_HOST', '{TEST_DB_HOST}:{TEST_DB_PORT}' );\ndefine( 'DB_CHARSET', 'utf8mb4' );\ndefine( 'DB_COLLATE', '' );\n{TEST_SALTS}{extra}\n\
$table_prefix = 'wp_';\ndefine( 'WP_DEBUG', false );\nif ( ! defined( 'ABSPATH' ) ) {{\n\tdefine( 'ABSPATH', __DIR__ . '/' );\n}}\nrequire_once ABSPATH . 'wp-settings.php';\n"
    )
}

/// A throwaway PHP WordPress: a copy of the 7.1.5 source served by `php -S`.
pub struct PhpSite {
    pub dir: tempfile::TempDir,
    pub port: u16,
    child: Child,
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn copy_dir(src: &Path, dst: &Path) {
    let st = Command::new("cp")
        .arg("-a")
        .arg(format!("{}/.", src.display()))
        .arg(dst)
        .status()
        .unwrap();
    assert!(st.success(), "cp failed");
}

impl PhpSite {
    /// Copy WordPress, install the offline mu-plugin, optionally write wp-config.php, start PHP.
    pub fn start(config: Option<&str>) -> PhpSite {
        Self::start_with(config, None)
    }

    /// [`PhpSite::start`] with an additional mu-plugin (PHP source).
    pub fn start_with(config: Option<&str>, mu_plugin: Option<&str>) -> PhpSite {
        let dir = tempfile::Builder::new()
            .prefix("rf-install-php-")
            .tempdir()
            .unwrap();
        copy_dir(Path::new(WP_SOURCE), dir.path());
        std::fs::create_dir_all(dir.path().join("wp-content/mu-plugins")).unwrap();
        std::fs::write(
            dir.path().join("wp-content/mu-plugins/rf-offline.php"),
            MU_PLUGIN,
        )
        .unwrap();
        if let Some(src) = mu_plugin {
            std::fs::write(
                dir.path().join("wp-content/mu-plugins/rf-test-extra.php"),
                src,
            )
            .unwrap();
        }
        if let Some(c) = config {
            std::fs::write(dir.path().join("wp-config.php"), c).unwrap();
        }
        let port = free_port();
        let child = Command::new("php")
            .arg("-d")
            .arg("display_errors=0")
            .arg("-S")
            .arg(format!("127.0.0.1:{port}"))
            .arg("-t")
            .arg(dir.path())
            .current_dir(dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("php -S");
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        PhpSite { dir, port, child }
    }

    pub fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Send a request; `form` = POST body (urlencoded) when `Some`.
    pub fn request(
        &self,
        path_and_query: &str,
        form: Option<&[(&str, &str)]>,
        headers: &[(&str, &str)],
    ) -> Resp {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        let url = format!("http://{}{}", self.host(), path_and_query);
        let mut resp = match form {
            Some(f) => {
                let mut req = agent
                    .post(&url)
                    .header("Content-Type", "application/x-www-form-urlencoded");
                for (k, v) in headers {
                    req = req.header(*k, *v);
                }
                req.send(encode_form(f)).expect("php request")
            }
            None => {
                let mut req = agent.get(&url);
                for (k, v) in headers {
                    req = req.header(*k, *v);
                }
                req.call().expect("php request")
            }
        };
        let status = resp.status().as_u16();
        let hdrs: Vec<(String, String)> = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        Resp {
            status,
            headers: hdrs,
            body,
        }
    }
}

impl Drop for PhpSite {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Restore permissions so the directory can be removed.
        let _ = Command::new("chmod")
            .arg("-R")
            .arg("u+w")
            .arg(self.dir.path())
            .status();
    }
}

/// `application/x-www-form-urlencoded` (PHP urlencode).
pub fn encode_form(f: &[(&str, &str)]) -> String {
    f.iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                rf_core::util::urlencode(k),
                rf_core::util::urlencode(v)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// A response (PHP or RustFolio).
#[derive(Debug, Clone)]
pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Resp {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A RustFolio web root for no-config tests: symlinks to the real `web/` asset directories
/// in a temporary directory (so wp-config.php can be written there).
pub struct TempWebRoot {
    pub dir: tempfile::TempDir,
}

impl TempWebRoot {
    pub fn new() -> TempWebRoot {
        let dir = tempfile::Builder::new()
            .prefix("rf-install-web-")
            .tempdir()
            .unwrap();
        let web = rf_core::testing::web_root();
        for d in ["wp-admin", "wp-includes", "wp-content"] {
            std::os::unix::fs::symlink(web.join(d), dir.path().join(d)).unwrap();
        }
        TempWebRoot { dir }
    }

    /// Like [`TempWebRoot::new`], but `wp-content` is a real directory (its entries are
    /// symlinked) with a `languages` directory holding the [`write_language_packs`] packs.
    pub fn with_languages() -> TempWebRoot {
        let dir = tempfile::Builder::new()
            .prefix("rf-install-web-")
            .tempdir()
            .unwrap();
        let web = rf_core::testing::web_root();
        for d in ["wp-admin", "wp-includes"] {
            std::os::unix::fs::symlink(web.join(d), dir.path().join(d)).unwrap();
        }
        let content = dir.path().join("wp-content");
        std::fs::create_dir(&content).unwrap();
        for e in std::fs::read_dir(web.join("wp-content")).unwrap() {
            let e = e.unwrap();
            std::os::unix::fs::symlink(e.path(), content.join(e.file_name())).unwrap();
        }
        let langs = content.join("languages");
        std::fs::create_dir(&langs).unwrap();
        write_language_packs(&langs);
        TempWebRoot { dir }
    }
    pub fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }
}

impl Drop for TempWebRoot {
    fn drop(&mut self) {
        let _ = Command::new("chmod")
            .arg("u+w")
            .arg(self.dir.path())
            .status();
    }
}

/// Two small fake core language packs (`.l10n.php`, read by PHP's
/// `WP_Translation_Controller` and by rf-l10n): `de_DE` (installer screens, error pages and
/// the default content written by `wp_install()`) and the right-to-left `he_IL`.
pub fn write_language_packs(dir: &Path) {
    const DE: &str = r#"<?php
return ['project-id-version'=>'WordPress - 7.1.x','language'=>'de_DE','plural-forms'=>'nplurals=2; plural=n != 1;','messages'=>[
'html_lang_attribute'=>'de-DE',
'WordPress &rsaquo; Installation'=>'WordPress &rsaquo; Installation (DE)',
'WordPress &rsaquo; Setup Configuration File'=>'WordPress &rsaquo; Konfigurationsdatei einrichten',
'WordPress &rsaquo; Update'=>'WordPress &rsaquo; Aktualisierung',
'Howdy'."\4".'Welcome'=>'Willkommen',
'Information needed'=>'Benötigte Informationen',
'Site Title'=>'Titel der Website',
'Username'=>'Benutzername',
'Password'=>'Passwort',
'Install WordPress'=>'WordPress installieren',
'Please provide a valid username.'=>'Bitte gib einen gültigen Benutzernamen an.',
'Success!'=>'Geschafft!',
'Log In'=>'Anmelden',
'Your chosen password.'=>'Dein gewähltes Passwort.',
'Before getting started'=>'Bevor es losgeht',
'Database Name'=>'Datenbank-Name',
'Submit'=>'Senden "<&>"',
'example username'."\4".'username'=>'nom d\'utilisateur',
'example password'."\4".'password'=>'mot de passe "x"',
'Let&#8217;s go!'=>'Los geht&#8217;s!',
'Try Again'=>'Erneut versuchen',
'Run the installation'=>'Installation ausführen',
'Error establishing a database connection'=>'Fehler beim Aufbau einer Datenbankverbindung',
'<strong>Error:</strong> "Table Prefix" must not be empty.'=>'<strong>Fehler:</strong> Das „Tabellen-Präfix“ darf nicht leer sein.',
'Hello world!'=>'Hallo Welt!',
'Default post slug'."\4".'hello-world'=>'hallo-welt',
'Uncategorized'=>'Allgemein',
'Default category slug'."\4".'Uncategorized'=>'Allgemein',
'Sample Page'=>'Beispiel-Seite',
'A WordPress Commenter'=>'Ein WordPress-Kommentator',
'F j, Y'=>'j. F Y',
'g:i a'=>'G:i',
'start of week'."\4".'1'=>'1',
'default GMT offset or timezone string'."\4".'0'=>'Europe/Berlin',
'Update Complete'=>'Aktualisierung abgeschlossen',
'Database Update Required'=>'Datenbank-Aktualisierung benötigt',
'No Update Required'=>'Keine Aktualisierung benötigt',
'Continue'=>'Weiter',
]];
"#;
    const HE: &str = r#"<?php
return ['project-id-version'=>'WordPress - 7.1.x','language'=>'he_IL','plural-forms'=>'nplurals=2; plural=n != 1;','messages'=>[
'html_lang_attribute'=>'he-IL',
'text direction'."\4".'ltr'=>'rtl',
'Success!'=>'הצלחה!',
'Hello world!'=>'שלום עולם!',
'Before getting started'=>'לפני שמתחילים',
]];
"#;
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("de_DE.l10n.php"), DE).unwrap();
    std::fs::write(dir.join("he_IL.l10n.php"), HE).unwrap();
}

/// Register the crates the way the server's `register_all` does (wave 1, then rf-install).
pub fn register_all(b: &mut AppBuilder, settings: rf_install::InstallSettings) {
    rf_l10n::register(b);
    rf_formatting::register(b);
    rf_html::register(b);
    rf_models::register(b);
    rf_auth::register(b);
    rf_schema::register(b);
    rf_themejson::register(b);
    rf_assets::register(b);
    rf_blocks::register(b);
    rf_install::register_with(b, settings);
    gettext_bridge(b);
    for p in b.plugins.clone() {
        p.boot(b);
    }
    rf_blocks::init(b);
}

/// The server's gettext bridge (`rustfolio::glue::gettext_bridge`, reduced to what the
/// installer screens use): wave-1 crates that cannot depend on rf-l10n (rf-assets'
/// `is_rtl()` and script strings, rf-formatting, rf-auth) translate through the `gettext`
/// filters; the bridge answers them with rf-l10n's translations.
fn gettext_bridge(b: &mut AppBuilder) {
    use rf_core::Value;
    #[derive(Default)]
    struct Guard(bool);
    fn arg(a: &[Value], i: usize) -> String {
        a.get(i)
            .map(rf_core::php::to_php_string)
            .unwrap_or_default()
    }
    fn raw(ctx: &Ctx, tags: &[&str], f: impl FnOnce() -> String) -> String {
        ctx.st::<Guard>().borrow_mut().0 = true;
        let saved: Vec<(String, Vec<rf_core::hooks::HookEntry>)> = tags
            .iter()
            .map(|t| (t.to_string(), ctx.hooks.borrow().callbacks(t)))
            .collect();
        for (tag, entries) in &saved {
            let mut h = ctx.hooks.borrow_mut();
            for e in entries {
                h.remove_filter(tag, &e.id, Some(e.priority));
            }
        }
        let r = f();
        for (tag, entries) in saved {
            let mut h = ctx.hooks.borrow_mut();
            for e in entries {
                h.add_filter_arc(&tag, &e.id, e.priority, e.cb.clone());
            }
        }
        ctx.st::<Guard>().borrow_mut().0 = false;
        r
    }
    fn applies(ctx: &Ctx, v: &Value, original: &str, domain: &str) -> bool {
        !ctx.st::<Guard>().borrow().0
            && v.as_str() == Some(original)
            && rf_l10n::get_translations_for_domain(ctx, domain)
                == rf_l10n::DomainTranslations::Translations
    }
    // glue: rf-auth's wp_die() asks `rf_is_rtl`.
    b.hooks.add_filter("rf_is_rtl", "is_rtl", 10, |ctx, _, _| {
        Value::Bool(rf_l10n::is_rtl(ctx))
    });
    const ID: &str = "test::gettext_bridge";
    b.hooks.add_filter("gettext", ID, i32::MIN, |ctx, v, a| {
        let (text, domain) = (arg(a, 0), arg(a, 1));
        if !applies(ctx, &v, &text, &domain) {
            return v;
        }
        Value::String(raw(ctx, &["gettext", &format!("gettext_{domain}")], || {
            rf_l10n::translate(ctx, &text, &domain)
        }))
    });
    b.hooks
        .add_filter("gettext_with_context", ID, i32::MIN, |ctx, v, a| {
            let (text, context, domain) = (arg(a, 0), arg(a, 1), arg(a, 2));
            if !applies(ctx, &v, &text, &domain) {
                return v;
            }
            Value::String(raw(
                ctx,
                &[
                    "gettext_with_context",
                    &format!("gettext_with_context_{domain}"),
                ],
                || rf_l10n::_x(ctx, &text, &context, &domain),
            ))
        });
    b.hooks.add_filter("ngettext", ID, i32::MIN, |ctx, v, a| {
        let (single, plural, domain) = (arg(a, 0), arg(a, 1), arg(a, 3));
        let n = a.get(2).map(rf_core::php::value_intval).unwrap_or(0);
        let english = if n == 1 { &single } else { &plural };
        if !applies(ctx, &v, english, &domain) {
            return v;
        }
        Value::String(raw(
            ctx,
            &["ngettext", &format!("ngettext_{domain}")],
            || rf_l10n::_n(ctx, &single, &plural, n, &domain),
        ))
    });
}

/// The no-config App (no database) for a web root.
pub fn no_config_app(
    web_root: PathBuf,
    settings: rf_install::InstallSettings,
) -> (Arc<App>, rf_install::ReloadSignal) {
    let mut b = rf_install::no_config::no_config_builder(web_root);
    register_all(&mut b, settings);
    let signal = rf_install::config::reload_signal(&mut b);
    (b.build(), signal)
}

/// A normal App connected to `db_name` (config = [`wp_config_php`] with `extra`).
pub fn db_app(db_name: &str, extra: &str, settings: rf_install::InstallSettings) -> Arc<App> {
    db_app_with(db_name, extra, settings, |_| {})
}

/// [`db_app`] with a boot-time customisation (e.g. hooks a plugin would add).
pub fn db_app_with(
    db_name: &str,
    extra: &str,
    settings: rf_install::InstallSettings,
    f: impl FnOnce(&mut AppBuilder),
) -> Arc<App> {
    let src = wp_config_php(db_name, extra);
    let cfg = Config::parse_wp_config(&src, rf_core::testing::web_root());
    let db = Db::connect(&cfg).unwrap();
    let mut b = AppBuilder::new(cfg, Some(db));
    register_all(&mut b, settings);
    f(&mut b);
    b.build()
}

/// Build a RustFolio request like the HTTP layer does.
pub fn make_request(
    host: &str,
    path_and_query: &str,
    form: Option<&[(&str, &str)]>,
    headers: &[(&str, &str)],
) -> Request {
    let (path, qs) = path_and_query
        .split_once('?')
        .unwrap_or((path_and_query, ""));
    let mut req = Request::get(path_and_query);
    req.path = path.to_string();
    req.query_string = qs.to_string();
    req.get = parse_str(qs);
    req.host = host.to_string();
    req.headers.insert("host".into(), host.to_string());
    for (k, v) in headers {
        req.headers.insert(k.to_ascii_lowercase(), v.to_string());
    }
    if let Some(f) = form {
        req.method = "POST".into();
        let body = encode_form(f);
        req.post = parse_str(&body);
        req.body = body.into_bytes();
        req.headers.insert(
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        );
    }
    if let Some(c) = req.headers.get("cookie").cloned() {
        req.cookies = rf_core::http::parse_cookies(&c);
    }
    req
}

/// Run a request through RustFolio: no-config dispatch or the registered script handler,
/// then assemble the response like the server (`dispatch::respond`).
pub fn rust_request(
    app: &Arc<App>,
    no_config: bool,
    host: &str,
    path_and_query: &str,
    form: Option<&[(&str, &str)]>,
    headers: &[(&str, &str)],
) -> Resp {
    let req = make_request(host, path_and_query, form, headers);
    let ctx = Ctx::new(app.clone(), req);
    let result = if no_config {
        rf_install::no_config::handle(&ctx)
    } else {
        let script = rf_install::no_config::script_for_request(&ctx);
        let h = app
            .get::<Routes>()
            .and_then(|r| r.get(&script))
            .cloned()
            .expect("handler");
        h(&ctx)
    };
    respond(&ctx, result)
}

fn respond(ctx: &Ctx, result: rf_core::RfResult<Response>) -> Resp {
    let mut resp = match result {
        Ok(r) => r,
        Err(RfError::Halt(r)) => *r,
        Err(e) => panic!("handler failed: {e}"),
    };
    let out = rf_assets::output::take_output(ctx);
    if !out.is_empty() {
        ctx.echo(&out);
    }
    while ctx.ob_level() > 0 {
        ctx.ob_end_flush();
    }
    let pending = ctx.take_output();
    if !pending.is_empty() {
        let mut body = pending.into_bytes();
        body.extend_from_slice(&resp.body);
        resp.body = body;
    }
    let out = std::mem::take(&mut *ctx.out.borrow_mut());
    if let Some(s) = out.status
        && resp.status == 200
    {
        resp.status = s;
    }
    let mut headers = Vec::new();
    for (n, v) in out.headers {
        if !resp
            .headers
            .iter()
            .any(|(rn, _)| rn.eq_ignore_ascii_case(&n))
        {
            headers.push((n, v));
        }
    }
    headers.append(&mut resp.headers);
    Resp {
        status: resp.status,
        headers,
        body: String::from_utf8_lossy(&resp.body).into_owned(),
    }
}

/// Assert two responses are equal (status, body, the given headers); prints a diff.
pub fn assert_same(label: &str, php: &Resp, rust: &Resp, headers: &[&str]) {
    assert_same_body(label, &php.body, &rust.body);
    assert_eq!(php.status, rust.status, "{label}: status");
    for h in headers {
        assert_eq!(
            php.header(h).map(|v| v.to_ascii_lowercase()),
            rust.header(h).map(|v| v.to_ascii_lowercase()),
            "{label}: header {h}"
        );
    }
}

pub fn assert_same_body(label: &str, php: &str, rust: &str) {
    if php != rust {
        if let Ok(dir) = std::env::var("RF_INSTALL_DUMP") {
            let safe: String = label
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let _ = std::fs::write(format!("{dir}/{safe}.php.html"), php);
            let _ = std::fs::write(format!("{dir}/{safe}.rust.html"), rust);
        }
        let pl: Vec<&str> = php.split('\n').collect();
        let rl: Vec<&str> = rust.split('\n').collect();
        let mut msg = String::new();
        for i in 0..pl.len().max(rl.len()) {
            let a = pl.get(i).copied().unwrap_or("<EOF>");
            let b = rl.get(i).copied().unwrap_or("<EOF>");
            if a != b {
                msg.push_str(&format!(
                    "line {}:\n  php : {:?}\n  rust: {:?}\n",
                    i + 1,
                    a,
                    b
                ));
                if msg.len() > 4000 {
                    break;
                }
            }
        }
        panic!("{label}: bodies differ\n{msg}");
    }
}

/// Replace every match of `re` (first capture group if any) with `with`.
pub fn normalize(s: &str, re: &str, with: &str) -> String {
    let re = regex::Regex::new(re).unwrap();
    re.replace_all(s, with).into_owned()
}

/// Compare every table of the two databases: structure and rows, with timestamps, dates,
/// password hashes and other random values normalised.
pub fn compare_databases(php_db: &str, rust_db: &str) {
    let a = admin_db().unwrap();
    let tables = |db: &str| a.get_col(&format!("SHOW TABLES FROM `{db}`"), ()).unwrap();
    let pt = tables(php_db);
    assert_eq!(pt, tables(rust_db), "table list");
    assert!(pt.len() >= 12, "the tables exist: {pt:?}");
    let count = |db: &str, t: &str| {
        a.get_var(&format!("SELECT COUNT(*) FROM `{db}`.`{t}`"), ())
            .unwrap()
            .unwrap_or_default()
    };
    assert!(
        count(php_db, "wp_options").parse::<u32>().unwrap() > 100,
        "options were written"
    );
    assert!(
        count(php_db, "wp_users").parse::<u32>().unwrap() >= 1,
        "users were written"
    );
    let mut diffs = Vec::new();
    for t in &pt {
        let create = |db: &str| {
            let row = a
                .get_row(&format!("SHOW CREATE TABLE `{db}`.`{t}`"), ())
                .unwrap()
                .unwrap();
            normalize(
                row.0
                    .values()
                    .nth(1)
                    .cloned()
                    .flatten()
                    .as_deref()
                    .unwrap_or(""),
                r" AUTO_INCREMENT=\d+",
                "",
            )
        };
        if create(php_db) != create(rust_db) {
            diffs.push(format!(
                "{t}: structure\n  php : {}\n  rust: {}",
                create(php_db),
                create(rust_db)
            ));
        }
        let rows = |db: &str| -> Vec<String> {
            a.get_results(&format!("SELECT * FROM `{db}`.`{t}`"), ())
                .unwrap()
                .iter()
                .map(|r| normalize_row(&format!("{:?}", r.0)))
                .collect::<Vec<_>>()
        };
        let mut pr = rows(php_db);
        let mut rr = rows(rust_db);
        pr.sort();
        rr.sort();
        for row in pr.iter().filter(|r| !rr.contains(r)) {
            diffs.push(format!("{t}: only in php : {row}"));
        }
        for row in rr.iter().filter(|r| !pr.contains(r)) {
            diffs.push(format!("{t}: only in rust: {row}"));
        }
    }
    assert!(diffs.is_empty(), "databases differ:\n{}", diffs.join("\n"));
}

pub fn normalize_row(s: &str) -> String {
    let s = normalize(s, r"\d{4}-\d\d-\d\d \d\d:\d\d:\d\d", "DATE");
    let s = normalize(&s, r"\b1[7-9]\d{8}(\.\d+)?\b", "TS");
    // Password hashes (bcrypt / phpass / wp-prefixed).
    let s = normalize(&s, r#"\$(wp)?\$?2y\$[^"\\]+|\$P\$[^"\\]+"#, "HASH");
    // Serialized lengths that depend on the timestamps above stay equal; the cron array's keys
    // are timestamps (covered by TS).
    normalize(
        &s,
        r#"user_activation_key": Some\("[^"]*"\)"#,
        r#"user_activation_key": Some("KEY")"#,
    )
}

/// Drops the named databases when dropped (also when a test panics).
pub struct DropDbs(pub Vec<String>);

impl Drop for DropDbs {
    fn drop(&mut self) {
        for db in &self.0 {
            drop_db(db);
        }
    }
}
