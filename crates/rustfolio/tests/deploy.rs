//! Container-style deployments (Dockerfile / docker-compose.yml): `RUSTFOLIO_CONFIG` points
//! at a wp-config.php that does not exist yet (a persistent volume), with or without the
//! database configured through the environment.
//!
//! * no DB environment → the server starts in no-config mode and the setup wizard is served
//!   (it writes the file to `RUSTFOLIO_CONFIG`); runs without MySQL;
//! * `WORDPRESS_DB_*` environment → the server boots normally, sends visitors to
//!   install.php (which enables pretty permalinks), and setup-config.php refuses to write a
//!   wp-config.php. Skips without the dev MySQL.

mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server {
    child: Child,
    port: u16,
    dir: std::path::PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn start(name: &str, env: &[(&str, String)]) -> Server {
    let dir = std::env::temp_dir().join(format!("rf-deploy-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // A web root without wp-config.php (like the container image): the repository's web/
    // directories, linked.
    let web = dir.join("web");
    std::fs::create_dir_all(&web).unwrap();
    for sub in ["wp-admin", "wp-includes", "wp-content"] {
        std::os::unix::fs::symlink(rf_core::testing::web_root().join(sub), web.join(sub)).unwrap();
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustfolio"));
    cmd.env_remove("RUSTFOLIO_DB_NAME")
        .env_remove("WORDPRESS_DB_NAME")
        .env("RUSTFOLIO_CONFIG", dir.join("config/wp-config.php"))
        .env("RUSTFOLIO_WEB_ROOT", &web)
        .env("RUSTFOLIO_LISTEN", format!("127.0.0.1:{port}"))
        .env("RUSTFOLIO_WORKERS", "2")
        .env("RUST_LOG", "error")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let child = cmd.spawn().expect("spawn rustfolio");
    let s = Server { child, port, dir };
    for _ in 0..400 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return s;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("server did not start");
}

/// `GET path` → (status, Location header, body).
fn get(port: u16, path: &str) -> (u16, String, String) {
    request(port, "GET", path, "")
}

/// A form POST → (status, Location header, body).
fn post(port: u16, path: &str, form: &str) -> (u16, String, String) {
    request(port, "POST", path, form)
}

fn request(port: u16, method: &str, path: &str, form: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let body_headers = if method == "POST" {
        format!("Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n", form.len())
    } else {
        String::new()
    };
    write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{body_headers}\r\n{form}").unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(0);
    let location = head
        .lines()
        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| v.trim().to_string()))
        .unwrap_or_default();
    (status, location, body.to_string())
}

#[test]
fn missing_config_file_serves_the_setup_wizard() {
    let s = start("noconfig", &[]);
    let (status, location, _) = get(s.port, "/");
    assert_eq!(status, 302, "front page redirects to the installer");
    assert!(location.ends_with("/wp-admin/setup-config.php"), "{location}");
    let (status, _, body) = get(s.port, "/wp-admin/setup-config.php?step=1");
    assert_eq!(status, 200);
    assert!(body.contains("name=\"dbname\""), "database form");
    assert!(!s.dir.join("config/wp-config.php").exists());
}

#[test]
fn environment_database_without_config_file_goes_to_install() {
    if !common::db_available() {
        eprintln!("SKIP: dev MySQL (127.0.0.1:3307) not running");
        return;
    }
    let db = "rf_test_deploy_envdb";
    let admin = rf_core::testing::test_config(rf_core::testing::REFERENCE_DB);
    let conn = rf_core::Db::connect(&admin).expect("dev MySQL");
    conn.query(&format!("DROP DATABASE IF EXISTS `{db}`"), ()).unwrap();
    conn.query(&format!("CREATE DATABASE `{db}` DEFAULT CHARACTER SET utf8mb4"), ()).unwrap();
    let host = format!("{}:{}", rf_core::testing::TEST_DB_HOST, rf_core::testing::TEST_DB_PORT);
    let s = start(
        "envdb",
        &[
            ("WORDPRESS_DB_NAME", db.to_string()),
            ("WORDPRESS_DB_USER", rf_core::testing::TEST_DB_USER.to_string()),
            ("WORDPRESS_DB_PASSWORD", rf_core::testing::TEST_DB_PASS.to_string()),
            ("WORDPRESS_DB_HOST", host),
        ],
    );
    let (status, location, _) = get(s.port, "/");
    assert_eq!(status, 302, "an empty database redirects to install.php");
    assert!(location.ends_with("/wp-admin/install.php"), "{location}");
    let (status, _, body) = get(s.port, "/wp-admin/install.php");
    assert_eq!(status, 200);
    assert!(body.contains("name=\"weblog_title\""), "the install form asks for the site title");
    let (status, _, body) = get(s.port, "/wp-admin/setup-config.php?step=1");
    assert_eq!(status, 409, "setup-config.php must not write a wp-config.php");
    assert!(body.contains("environment variables"), "{body}");
    assert!(!s.dir.join("config/wp-config.php").exists());

    // install.php: only the site title and the admin account. RustFolio serves pretty
    // permalinks without web server configuration, so they are enabled without the loopback
    // probe (which cannot reach the public address from inside a container).
    let (status, _, body) = post(
        s.port,
        "/wp-admin/install.php?step=2",
        "weblog_title=Deploy+Test&user_name=admin&admin_password=Corr3ct-Horse-Battery&admin_password2=Corr3ct-Horse-Battery&admin_email=admin%40example.com&blog_public=0&Submit=Install",
    );
    assert_eq!(status, 200);
    assert!(body.contains("<h1>Success!</h1>"), "{body}");
    let site = rf_core::Db::connect(&rf_core::testing::test_config(db)).unwrap();
    let structure = site.get_var("SELECT option_value FROM wp_options WHERE option_name = 'permalink_structure'", ()).unwrap();
    assert_eq!(structure.as_deref(), Some("/%year%/%monthnum%/%day%/%postname%/"));
    let (status, _, body) = get(s.port, "/wp-json/");
    assert_eq!(status, 200);
    assert!(body.contains("\"name\":\"Deploy Test\""), "{}", &body[..body.len().min(300)]);
    let (status, _, body) = get(s.port, "/");
    assert_eq!(status, 200);
    assert!(body.contains("Deploy Test"));
    drop(site);
    drop(s);
    let _ = conn.query(&format!("DROP DATABASE IF EXISTS `{db}`"), ());
}
