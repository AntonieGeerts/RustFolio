//! The PHP runtime facts that Site Health reports (`extension_loaded()`, `ini_get()`,
//! `PHP_SAPI`, `curl_version()`, `gd_info()`, `opcache_get_status()`, …).
//!
//! RustFolio has no PHP runtime. Like the emulated `PHP_VERSION` (`rf_theme::util::PHP_VERSION`)
//! these values describe the reference PHP 8.3 runtime that WordPress is compared against, so
//! Site Health answers the same. Facts about the machine itself (`php_uname()`,
//! `disk_free_space()`, `gs --version`, `gethostbyname()`, `is_writable()`) are probed for
//! real.

/// `get_loaded_extensions()`.
pub const LOADED_EXTENSIONS: &[&str] = &[
    "Core", "date", "libxml", "openssl", "pcre", "zlib", "filter", "hash", "json", "pcntl", "random", "Reflection", "SPL", "session", "standard", "sodium", "mysqlnd", "PDO", "xml",
    "bcmath", "calendar", "ctype", "curl", "dom", "mbstring", "FFI", "fileinfo", "ftp", "gd", "gettext", "gmp", "iconv", "exif", "mysqli", "pdo_mysql", "pdo_sqlite", "Phar",
    "posix", "readline", "shmop", "SimpleXML", "sockets", "sqlite3", "sysvmsg", "sysvsem", "sysvshm", "tokenizer", "xmlreader", "xmlwriter", "xsl", "zip", "Zend OPcache",
];

/// `PHP_SAPI`.
pub const PHP_SAPI: &str = "cli";

/// `$_SERVER['SERVER_SOFTWARE']` (unset under the reference CLI runner).
pub const SERVER_SOFTWARE: Option<&str> = None;

/// `PHP_INT_SIZE`.
pub const PHP_INT_SIZE: u32 = 8;

/// `curl_version()`: `version` and `ssl_version`.
pub const CURL_VERSION: (&str, &str) = ("8.5.0", "OpenSSL/3.0.13");

/// `gd_info()` (`GD Version` and the supported format flags).
pub const GD_VERSION: &str = "2.3.3";
pub const GD_SUPPORT: &[(&str, bool)] = &[
    ("GIF Read Support", true),
    ("GIF Create Support", true),
    ("JPEG Support", true),
    ("PNG Support", true),
    ("WBMP Support", true),
    ("XPM Support", true),
    ("XBM Support", true),
    ("WebP Support", true),
    ("BMP Support", true),
    ("AVIF Support", true),
    ("TGA Read Support", true),
];

/// `mysqli_get_client_info()` (`$wpdb->dbh->client_info`).
pub fn mysql_client_info() -> String {
    format!("mysqlnd {}", rf_theme::util::PHP_VERSION)
}

/// `ini_get( $name )`.
pub fn ini_get(name: &str) -> Option<&'static str> {
    Some(match name {
        "memory_limit" => "-1",
        "max_input_vars" => "1000",
        "max_execution_time" => "0",
        "max_input_time" => "-1",
        "upload_max_filesize" => "2M",
        "post_max_size" => "8M",
        "max_file_uploads" => "20",
        "file_uploads" => "1",
        "error_log" => "",
        _ => return None,
    })
}

/// `extension_loaded( $name )` (case-insensitive like PHP).
pub fn extension_loaded(name: &str) -> bool {
    LOADED_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(name))
}

/// `function_exists()` for the functions Site Health probes (by their extension).
pub fn function_exists(name: &str) -> bool {
    let ext = match name {
        "curl_version" => "curl",
        "exif_read_data" => "exif",
        "finfo_file" => "fileinfo",
        "hash" => "hash",
        "json_last_error" => "json",
        "mb_check_encoding" => "mbstring",
        "mysqli_connect" => "mysqli",
        "openssl_encrypt" => "openssl",
        "preg_match" => "pcre",
        "filter_list" => "filter",
        "iconv" => "iconv",
        "gd_info" => "gd",
        "opcache_get_status" => "Zend OPcache",
        "session_status" => "session",
        "php_uname" | "exec" | "disk_free_space" => "standard",
        _ => return false,
    };
    extension_loaded(ext)
}

/// `class_exists()` for the classes Site Health probes.
pub fn class_exists(name: &str) -> bool {
    match name {
        "DOMNode" => extension_loaded("dom"),
        "ZipArchive" => extension_loaded("zip"),
        "Imagick" => extension_loaded("imagick"),
        _ => false,
    }
}

/// `defined()` for the constants Site Health probes.
pub fn constant_defined(name: &str) -> bool {
    match name {
        "SODIUM_LIBRARY_VERSION" => extension_loaded("sodium"),
        _ => false,
    }
}

/// `opcache_get_status( false )`: `false` (opcache is not enabled for the CLI SAPI).
pub fn opcache_enabled() -> Option<bool> {
    None
}

fn read_trim(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// `sprintf( '%s %s %s', php_uname( 's' ), php_uname( 'r' ), php_uname( 'm' ) )`.
pub fn server_architecture() -> String {
    let s = read_trim("/proc/sys/kernel/ostype").unwrap_or_else(|| "Linux".into());
    let r = read_trim("/proc/sys/kernel/osrelease").unwrap_or_default();
    format!("{s} {r} {}", std::env::consts::ARCH)
}

/// `exec( 'gs --version' )` (the last output line, `''` when missing).
pub fn ghostscript_version() -> String {
    std::process::Command::new("gs")
        .arg("--version")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().last().unwrap_or("").trim_end().to_string())
        .unwrap_or_default()
}

/// `disk_free_space( $dir )` (`df`'s available bytes).
pub fn disk_free_space(dir: &str) -> Option<f64> {
    let out = std::process::Command::new("df").arg("-B1").arg("--output=avail").arg(dir).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().nth(1)?.trim().parse::<f64>().ok()
}

/// `gethostbyname( $host )` (the first IPv4 address, or the host itself).
pub fn gethostbyname(host: &str) -> String {
    use std::net::ToSocketAddrs;
    (host, 80)
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.find(|s| s.is_ipv4()))
        .map(|s| s.ip().to_string())
        .unwrap_or_else(|| host.to_string())
}

fn effective_ids() -> Option<(u32, Vec<u32>)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |k: &str| status.lines().find(|l| l.starts_with(k)).map(|l| l[k.len()..].split_whitespace().map(|x| x.parse::<u32>().unwrap_or(u32::MAX)).collect::<Vec<_>>());
    let uid = *field("Uid:")?.get(1)?;
    let mut gids = vec![*field("Gid:")?.get(1)?];
    gids.extend(field("Groups:").unwrap_or_default());
    Some((uid, gids))
}

/// `is_writable( $path )` (access(2) with the effective ids).
pub fn is_writable(path: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = std::fs::metadata(path) else { return false };
    let Some((uid, gids)) = effective_ids() else { return false };
    if uid == 0 {
        return true;
    }
    let mode = m.mode();
    if m.uid() == uid {
        return mode & 0o200 != 0;
    }
    if gids.contains(&m.gid()) {
        return mode & 0o020 != 0;
    }
    mode & 0o002 != 0
}
