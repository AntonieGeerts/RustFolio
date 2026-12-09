//! Configuration. RustFolio reads a standard `wp-config.php` (its `define()` constants and
//! `$table_prefix`), so an existing WordPress install can be pointed at RustFolio unchanged.
//! The file is evaluated by [`crate::wpconfig`]: besides literals it understands
//! `getenv()`, the Docker image's `getenv_docker()`, `$_ENV[...]`, `?:`, `??`, `__DIR__`,
//! `dirname( __FILE__ )`, concatenation and `eval( getenv_docker( 'WORDPRESS_CONFIG_EXTRA' ) )`.
//!
//! Environment variables ([`Config::load`] only):
//!
//! * `RUSTFOLIO_CONFIG` — path to wp-config.php (default `<web_root>/wp-config.php`, or
//!   `<web_root>/../wp-config.php` when only that exists and the parent directory holds no
//!   `wp-settings.php`, like wp-load.php — see [`Config::locate`])
//! * `RUSTFOLIO_WEB_ROOT` — directory holding wp-admin/, wp-includes/, wp-content/
//! * `RUSTFOLIO_LISTEN` — listen address (default `127.0.0.1:8090`; use `0.0.0.0:8080` in
//!   containers)
//! * `RUSTFOLIO_DB_NAME`, `RUSTFOLIO_DB_USER`, `RUSTFOLIO_DB_PASSWORD`, `RUSTFOLIO_DB_HOST`,
//!   `RUSTFOLIO_DB_CHARSET`, `RUSTFOLIO_DB_COLLATE`, `RUSTFOLIO_TABLE_PREFIX` — override
//!   wp-config.php
//! * `WORDPRESS_DB_NAME`, `WORDPRESS_DB_USER`, `WORDPRESS_DB_PASSWORD`, `WORDPRESS_DB_HOST`,
//!   `WORDPRESS_DB_CHARSET`, `WORDPRESS_DB_COLLATE`, `WORDPRESS_TABLE_PREFIX` (the official
//!   Docker image's names; each also as `<NAME>_FILE`) — used when wp-config.php does not
//!   define the setting, or when there is no wp-config.php at all
//!
//! [`Config::load`] refuses to start (instead of silently connecting to `wordpress` as
//! `root`) when `DB_NAME` is undefined, or when a database setting, `$table_prefix` or a
//! secret key/salt is defined by an expression that cannot be evaluated.

use crate::wpconfig::{self, PhpVal};
use indexmap::IndexMap;
use std::path::{Path, PathBuf};

/// The default listen address.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8090";

/// Constants whose unresolved value refuses startup.
const CRITICAL: [&str; 14] = [
    "DB_NAME",
    "DB_USER",
    "DB_PASSWORD",
    "DB_HOST",
    "DB_CHARSET",
    "DB_COLLATE",
    "AUTH_KEY",
    "SECURE_AUTH_KEY",
    "LOGGED_IN_KEY",
    "NONCE_KEY",
    "AUTH_SALT",
    "SECURE_AUTH_SALT",
    "LOGGED_IN_SALT",
    "NONCE_SALT",
];

/// Database settings that can come from the environment: (constant, `RUSTFOLIO_*`, `WORDPRESS_*`).
const DB_ENV: [(&str, &str, &str); 6] = [
    ("DB_NAME", "RUSTFOLIO_DB_NAME", "WORDPRESS_DB_NAME"),
    ("DB_USER", "RUSTFOLIO_DB_USER", "WORDPRESS_DB_USER"),
    ("DB_PASSWORD", "RUSTFOLIO_DB_PASSWORD", "WORDPRESS_DB_PASSWORD"),
    ("DB_HOST", "RUSTFOLIO_DB_HOST", "WORDPRESS_DB_HOST"),
    ("DB_CHARSET", "RUSTFOLIO_DB_CHARSET", "WORDPRESS_DB_CHARSET"),
    ("DB_COLLATE", "RUSTFOLIO_DB_COLLATE", "WORDPRESS_DB_COLLATE"),
];

#[derive(Debug, Clone)]
pub struct Config {
    pub db_name: String,
    pub db_user: String,
    pub db_password: String,
    /// Host without port.
    pub db_host: String,
    pub db_port: u16,
    /// Unix socket if DB_HOST was `localhost:/path/to.sock`.
    pub db_socket: Option<String>,
    pub db_charset: String,
    pub db_collate: String,
    pub table_prefix: String,
    /// Every `define()`d constant as a string (`true`/`false` become "1"/"").
    pub constants: IndexMap<String, String>,
    /// Directory with wp-admin/, wp-includes/, wp-content/ (static assets, themes, uploads).
    pub web_root: PathBuf,
    pub listen: String,
    /// Settings wp-config.php defines with an expression RustFolio cannot evaluate:
    /// (name — a constant or `$variable` — , reason). Such constants are left undefined.
    pub unresolved: Vec<(String, String)>,
}

fn php_get_env(name: &str) -> Option<String> {
    wpconfig::process_env(name)
}

/// `getenv_docker()` semantics for one variable: `<NAME>_FILE` (trailing newlines removed),
/// then `<NAME>`. Unset or empty `_FILE` → the plain variable.
fn env_or_file(name: &str) -> Result<Option<String>, String> {
    if let Some(f) = php_get_env(&format!("{name}_FILE")).filter(|f| !f.is_empty()) {
        return std::fs::read_to_string(&f)
            .map(|s| Some(s.trim_end_matches(['\r', '\n']).to_string()))
            .map_err(|e| format!("{name}_FILE={f}: {e}"));
    }
    Ok(php_get_env(name))
}

impl Config {
    /// Parse wp-config.php text (as if it were `<web_root>/wp-config.php`). Never fails:
    /// see [`Config::unresolved`] and [`Config::validate`].
    pub fn parse_wp_config(src: &str, web_root: PathBuf) -> Config {
        let file = web_root.join("wp-config.php");
        Config::parse_wp_config_at(src, web_root, &file, &php_get_env)
    }

    /// Parse wp-config.php text read from `file` (for `__FILE__` / `__DIR__`), with `env`
    /// answering `getenv()`.
    pub fn parse_wp_config_at(
        src: &str,
        web_root: PathBuf,
        file: &Path,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Config {
        let ev = wpconfig::evaluate(src, file, &web_root, env);
        let mut constants = IndexMap::new();
        let mut unresolved = Vec::new();
        for (name, val) in ev.constants {
            match val.to_php_string() {
                Some(v) => {
                    constants.insert(name, v);
                }
                None => {
                    if let PhpVal::Unresolved(why) = val {
                        unresolved.push((name, why));
                    }
                }
            }
        }
        let table_prefix = match ev.vars.get("table_prefix") {
            Some(PhpVal::Unresolved(why)) => {
                unresolved.push(("$table_prefix".into(), why.clone()));
                "wp_".to_string()
            }
            Some(v) => v.to_php_string().unwrap_or_default(),
            None => "wp_".to_string(),
        };
        let mut cfg = Config {
            db_name: String::new(),
            db_user: String::new(),
            db_password: String::new(),
            db_host: String::new(),
            db_port: 3306,
            db_socket: None,
            db_charset: String::new(),
            db_collate: String::new(),
            table_prefix,
            constants,
            web_root,
            listen: php_get_env("RUSTFOLIO_LISTEN").filter(|l| !l.is_empty()).unwrap_or_else(|| DEFAULT_LISTEN.into()),
            unresolved,
        };
        cfg.apply_db_constants();
        cfg
    }

    /// Fill the `db_*` fields from the constants (defaults like the previous reader).
    fn apply_db_constants(&mut self) {
        let get = |k: &str, d: &str| self.constants.get(k).cloned().unwrap_or_else(|| d.to_string());
        let (db_host, db_port, db_socket) = parse_db_host(&get("DB_HOST", "localhost"));
        self.db_name = get("DB_NAME", "wordpress");
        self.db_user = get("DB_USER", "root");
        self.db_password = get("DB_PASSWORD", "");
        self.db_charset = get("DB_CHARSET", "utf8mb4");
        self.db_collate = get("DB_COLLATE", "");
        self.db_host = db_host;
        self.db_port = db_port;
        self.db_socket = db_socket;
    }

    /// Apply the `RUSTFOLIO_*` (override) and `WORDPRESS_*` (fallback) environment variables.
    fn apply_env(&mut self, env: &dyn Fn(&str) -> Result<Option<String>, String>) -> Result<(), String> {
        for (constant, ours, docker) in DB_ENV {
            if let Some(v) = env(ours)? {
                self.constants.insert(constant.into(), v);
                self.unresolved.retain(|(n, _)| n != constant);
            } else if !self.constants.contains_key(constant)
                && !self.unresolved.iter().any(|(n, _)| n == constant)
                && let Some(v) = env(docker)?
            {
                self.constants.insert(constant.into(), v);
            }
        }
        if let Some(p) = env("RUSTFOLIO_TABLE_PREFIX")? {
            self.table_prefix = p;
            self.unresolved.retain(|(n, _)| n != "$table_prefix");
        }
        self.apply_db_constants();
        Ok(())
    }

    /// Whether `DB_NAME` comes from the environment (`RUSTFOLIO_DB_NAME` / `WORDPRESS_DB_NAME`):
    /// RustFolio can then boot without a wp-config.php.
    pub fn env_db_configured() -> bool {
        ["RUSTFOLIO_DB_NAME", "WORDPRESS_DB_NAME", "RUSTFOLIO_DB_NAME_FILE", "WORDPRESS_DB_NAME_FILE"]
            .iter()
            .any(|k| php_get_env(k).is_some_and(|v| !v.is_empty()))
    }

    /// Refuse configurations that would make RustFolio connect to the wrong database or run
    /// with secrets it could not read. `Err` holds a message for the operator.
    pub fn validate(&self) -> Result<(), String> {
        let mut problems = Vec::new();
        for (name, why) in &self.unresolved {
            if CRITICAL.contains(&name.as_str()) || name == "$table_prefix" {
                problems.push(format!("{name} cannot be evaluated ({why})"));
            }
        }
        if self.constants.get("DB_NAME").is_some_and(|n| n.is_empty()) {
            problems.push("DB_NAME is empty (an unset environment variable?)".into());
        } else if !self.constants.contains_key("DB_NAME") && !self.unresolved.iter().any(|(n, _)| n == "DB_NAME") {
            problems.push("DB_NAME is not defined (define it in wp-config.php or set RUSTFOLIO_DB_NAME / WORDPRESS_DB_NAME)".into());
        }
        if !self.table_prefix.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            problems.push(format!("$table_prefix {:?} may only contain letters, numbers and underscores", self.table_prefix));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "invalid configuration:\n  - {}\nRustFolio evaluates define() values made of literals, getenv(), getenv_docker(), \
                 $_ENV[...], ?:, ??, __DIR__, dirname(__FILE__) and concatenation; set the value literally or through \
                 the RUSTFOLIO_DB_* / WORDPRESS_DB_* environment variables.",
                problems.join("\n  - ")
            ))
        }
    }

    /// Load from environment / defaults: find and evaluate wp-config.php, apply the
    /// environment, validate. Without a wp-config.php, `RUSTFOLIO_DB_NAME` /
    /// `WORDPRESS_DB_NAME` configure the database alone.
    pub fn load() -> std::io::Result<Config> {
        let web_root = std::env::var("RUSTFOLIO_WEB_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("web"));
        Config::load_from(web_root)
    }

    /// [`Config::load`] for an explicit web root.
    pub fn load_from(web_root: PathBuf) -> std::io::Result<Config> {
        let cfg_path = match std::env::var("RUSTFOLIO_CONFIG") {
            Ok(p) if !p.is_empty() => Some(PathBuf::from(p)),
            _ => Config::locate(&web_root),
        };
        // A `RUSTFOLIO_CONFIG` file that does not exist yet (the setup wizard writes it, e.g.
        // into a container volume) is the same as no wp-config.php: the environment alone may
        // configure the database.
        let cfg_path = cfg_path.filter(|p| p.exists() || !Config::env_db_configured());
        let mut cfg = match cfg_path {
            Some(path) => {
                let src = std::fs::read_to_string(&path)
                    .map_err(|e| std::io::Error::new(e.kind(), format!("cannot read {}: {e}", path.display())))?;
                let abs = std::path::absolute(&path).unwrap_or(path);
                Config::parse_wp_config_at(&src, web_root, &abs, &php_get_env)
            }
            None if Config::env_db_configured() => Config::parse_wp_config("", web_root),
            None => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("no wp-config.php in {} (or its parent directory)", web_root.display()),
                ));
            }
        };
        cfg.apply_env(&env_or_file).map_err(std::io::Error::other)?;
        cfg.validate().map_err(std::io::Error::other)?;
        Ok(cfg)
    }

    /// wp-load.php's search for the configuration file: `ABSPATH . 'wp-config.php'` if it
    /// exists, else `dirname( ABSPATH ) . '/wp-config.php'` when that exists and the parent
    /// is not another installation (no `wp-settings.php` there). `None` → setup-config.
    pub fn locate(web_root: &Path) -> Option<PathBuf> {
        let own = web_root.join("wp-config.php");
        if own.exists() {
            return Some(own);
        }
        let parent = std::path::absolute(web_root).ok()?.parent()?.to_path_buf();
        let up = parent.join("wp-config.php");
        (up.exists() && !parent.join("wp-settings.php").exists()).then_some(up)
    }

    /// Whether a wp-config.php exists (used to start the setup-config flow).
    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    /// A constant's value, if defined.
    pub fn constant(&self, name: &str) -> Option<&str> {
        self.constants.get(name).map(String::as_str)
    }
    /// A boolean constant (`define('WP_DEBUG', true)`). Undefined → `default`.
    pub fn constant_bool(&self, name: &str, default: bool) -> bool {
        match self.constants.get(name) {
            Some(v) => !(v.is_empty() || v == "0"),
            None => default,
        }
    }
    /// Secret keys/salts (`AUTH_KEY`, `AUTH_SALT`, ...). Empty if undefined.
    pub fn salt_constant(&self, name: &str) -> &str {
        self.constant(name).unwrap_or("")
    }
    /// Path to wp-content (WP_CONTENT_DIR).
    pub fn content_dir(&self) -> PathBuf {
        self.constant("WP_CONTENT_DIR").map(PathBuf::from).unwrap_or_else(|| self.web_root.join("wp-content"))
    }
    /// Path to wp-includes.
    pub fn includes_dir(&self) -> PathBuf {
        self.web_root.join("wp-includes")
    }
    /// Path to wp-admin.
    pub fn admin_dir(&self) -> PathBuf {
        self.web_root.join("wp-admin")
    }
    /// Themes root.
    pub fn themes_dir(&self) -> PathBuf {
        self.content_dir().join("themes")
    }
    /// Plugins dir (WP_PLUGIN_DIR).
    pub fn plugins_dir(&self) -> PathBuf {
        self.constant("WP_PLUGIN_DIR").map(PathBuf::from).unwrap_or_else(|| self.content_dir().join("plugins"))
    }
    pub fn debug(&self) -> bool {
        self.constant_bool("WP_DEBUG", false)
    }

    /// PHP-parity mode: every RustFolio behaviour that differs from WordPress (class S/S*
    /// settings in docs/roadmap/00-ROADMAP.md §2.2) is switched off. Minimal reader until the
    /// settings registry (P0-F1) exists: the `RUSTFOLIO_PARITY` constant or environment
    /// variable when set (environment wins), otherwise parity follows `RUSTFOLIO_BRANDING =
    /// false` (what the PHP-differential tests define).
    pub fn parity(&self) -> bool {
        if let Some(v) = php_get_env("RUSTFOLIO_PARITY").filter(|v| !v.is_empty()) {
            return !matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no");
        }
        if self.constants.contains_key("RUSTFOLIO_PARITY") {
            return self.constant_bool("RUSTFOLIO_PARITY", false);
        }
        !self.constant_bool("RUSTFOLIO_BRANDING", true)
    }
}

/// Parse `DB_HOST` the way `wpdb::parse_db_host` does: `host`, `host:port`, `host:/socket`, `[ipv6]:port`.
pub fn parse_db_host(raw: &str) -> (String, u16, Option<String>) {
    let mut host = raw.to_string();
    let mut port = 3306u16;
    let mut socket = None;
    if let Some(idx) = host.find(":/") {
        socket = Some(host[idx + 1..].to_string());
        host.truncate(idx);
    }
    if host.starts_with('[') {
        if let Some(end) = host.find(']') {
            let h = host[1..end].to_string();
            if let Some(p) = host[end + 1..].strip_prefix(':') {
                port = p.parse().unwrap_or(3306);
            }
            host = h;
        }
    } else if let Some((h, p)) = host.rsplit_once(':')
        && let Ok(pn) = p.parse() {
            port = pn;
            host = h.to_string();
        }
    if host.is_empty() {
        host = "localhost".into();
    }
    (host, port, socket)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_like_wp_load() {
        let base = std::env::temp_dir().join(format!("rf-core-locate-{}", std::process::id()));
        let root = base.join("web");
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(Config::locate(&root), None);
        // One level up and not another installation.
        std::fs::write(base.join("wp-config.php"), "<?php").unwrap();
        assert_eq!(Config::locate(&root), Some(base.join("wp-config.php")));
        // The parent is another installation: setup-config.
        std::fs::write(base.join("wp-settings.php"), "<?php").unwrap();
        assert_eq!(Config::locate(&root), None);
        // ABSPATH . 'wp-config.php' always wins.
        std::fs::write(root.join("wp-config.php"), "<?php").unwrap();
        assert_eq!(Config::locate(&root), Some(root.join("wp-config.php")));
        std::fs::remove_dir_all(&base).unwrap();
    }
    #[test]
    fn parses_wp_config() {
        let src = r#"<?php
define( 'DB_NAME', 'wp_ref' );
define( 'DB_USER', 'wp' );
define( 'DB_PASSWORD', 'it\'s' );
define( 'DB_HOST', '127.0.0.1:3307' );
define( 'WP_DEBUG', false );
define('AUTH_KEY', "abc");
$table_prefix = 'xy_';
"#;
        let c = Config::parse_wp_config(src, "web".into());
        assert_eq!(c.db_name, "wp_ref");
        assert_eq!(c.db_password, "it's");
        assert_eq!(c.db_host, "127.0.0.1");
        assert_eq!(c.db_port, 3307);
        assert_eq!(c.table_prefix, "xy_");
        assert!(!c.debug());
        assert_eq!(c.salt_constant("AUTH_KEY"), "abc");
    }

    #[test]
    fn refuses_unresolved_db_and_salts() {
        let none = |_: &str| None;
        let src = "<?php define('DB_NAME', getenv('DB')); define('AUTH_KEY', secret('x')); $table_prefix = 'wp_';";
        let c = Config::parse_wp_config_at(src, "web".into(), Path::new("/x/wp-config.php"), &none);
        // getenv() of an unset variable is `false` (a resolved value), so DB_NAME is "".
        assert_eq!(c.db_name, "");
        let err = c.validate().unwrap_err();
        assert!(err.contains("AUTH_KEY cannot be evaluated") && err.contains("DB_NAME is empty"), "{err}");
        let src = "<?php define('DB_NAME', $name); $table_prefix = $p;";
        let c = Config::parse_wp_config_at(src, "web".into(), Path::new("/x/wp-config.php"), &none);
        let err = c.validate().unwrap_err();
        assert!(err.contains("DB_NAME cannot be evaluated") && err.contains("$table_prefix cannot be evaluated"), "{err}");
        // Undefined DB_NAME is refused too (PHP: fatal "Undefined constant").
        let c = Config::parse_wp_config_at("<?php $table_prefix = 'wp_';", "web".into(), Path::new("/x/wp-config.php"), &none);
        assert!(c.validate().unwrap_err().contains("DB_NAME is not defined"));
        // A plain config is fine; an undefined salt is fine (wp_salt() falls back to the DB).
        let c = Config::parse_wp_config_at("<?php define('DB_NAME','a');", "web".into(), Path::new("/x/wp-config.php"), &none);
        assert!(c.validate().is_ok());
    }

    #[test]
    fn environment_overrides_and_fallbacks() {
        let src = "<?php define('DB_NAME', getenv_docker('WORDPRESS_DB_NAME', 'wordpress')); define('DB_USER', 'u'); \
                   define('DB_HOST', getenv('NOPE') ?: 'db:3307'); define('DB_PASSWORD', __DIR__);";
        let env = |k: &str| match k {
            "WORDPRESS_DB_NAME" => Some("fromdocker".to_string()),
            _ => None,
        };
        let mut c = Config::parse_wp_config_at(src, "/srv/web".into(), Path::new("/srv/wp-config.php"), &env);
        assert_eq!(c.db_name, "fromdocker");
        assert_eq!((c.db_host.as_str(), c.db_port), ("db", 3307));
        assert_eq!(c.db_password, "/srv");
        // RUSTFOLIO_* override; WORDPRESS_* only fill what wp-config.php leaves undefined.
        let env2 = |k: &str| -> Result<Option<String>, String> {
            Ok(match k {
                "RUSTFOLIO_DB_USER" => Some("override".into()),
                "WORDPRESS_DB_USER" => Some("ignored".into()),
                "WORDPRESS_DB_COLLATE" => Some("utf8mb4_bin".into()),
                "RUSTFOLIO_TABLE_PREFIX" => Some("rf_".into()),
                _ => None,
            })
        };
        c.apply_env(&env2).unwrap();
        assert_eq!(c.db_user, "override");
        assert_eq!(c.constant("DB_USER"), Some("override"));
        assert_eq!(c.db_collate, "utf8mb4_bin");
        assert_eq!(c.table_prefix, "rf_");
        assert!(c.validate().is_ok());
    }
}
