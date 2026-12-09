//! Where `wp-config.php` lives, the sample it is generated from, and the reload signal
//! raised when setup-config.php writes it.

use rf_core::{AppBuilder, Ctx};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The `wp-config-sample.php` of WordPress 7.1.5, used when neither the web root nor its
/// parent directory holds one (RustFolio's web root ships without it).
pub const WP_CONFIG_SAMPLE: &str = include_str!("../data/wp-config-sample.php");

/// Boot settings of the installer (registry; every field defaults to the WordPress layout).
#[derive(Default, Clone, Debug)]
pub struct InstallSettings {
    /// Where setup-config.php writes `wp-config.php` and where it checks for an existing
    /// one. Default: `$RUSTFOLIO_CONFIG` if set, else `<web root>/wp-config.php` (or one
    /// level up when the sample lives there, like PHP).
    pub config_path: Option<PathBuf>,
    /// Override of the `wp-config-sample.php` to read. Default: `<web root>/wp-config-sample.php`,
    /// `<web root>/../wp-config-sample.php`, else the embedded [`WP_CONFIG_SAMPLE`].
    pub sample_path: Option<PathBuf>,
    /// Whether `wp_install()` probes the new site over HTTP to enable pretty permalinks
    /// (`wp_install_maybe_enable_pretty_permalinks()`). `None`/`Some(true)` = probe (5 s
    /// timeout per attempt), `Some(false)` = behave like a failed loopback request.
    pub permalink_probe: Option<bool>,
}

/// Raised (set to `true`) by setup-config.php after it wrote `wp-config.php`: the server
/// must re-read the configuration and rebuild its `App` (connect to the new database, leave
/// the no-config mode). Cheap to clone; all clones share the flag.
///
/// ```ignore
/// let signal = rf_install::config::reload_signal(&mut builder); // before build()
/// // ... per request, before dispatching:
/// if signal.take() { app = rustfolio::boot::boot()?; }
/// ```
#[derive(Default, Clone, Debug)]
pub struct ReloadSignal(Arc<AtomicBool>);

impl ReloadSignal {
    /// Ask the server to reload its configuration.
    pub fn request(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    /// Whether a reload was requested (without clearing it).
    pub fn is_requested(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    /// Clear the flag and return whether a reload was requested.
    pub fn take(&self) -> bool {
        self.0.swap(false, Ordering::SeqCst)
    }
}

/// The reload signal of an app under construction (created on first use). Keep the clone
/// and poll it; the handlers raise the same flag.
pub fn reload_signal(b: &mut AppBuilder) -> ReloadSignal {
    b.registry::<ReloadSignal>().clone()
}

/// Raise the app's reload signal (no-op when the app has none).
pub fn request_reload(ctx: &Ctx) {
    if let Some(s) = ctx.reg::<ReloadSignal>() {
        s.request();
    }
}

fn settings(ctx: &Ctx) -> InstallSettings {
    ctx.reg::<InstallSettings>().cloned().unwrap_or_default()
}

/// `dirname( ABSPATH )`.
fn parent_of(web_root: &Path) -> PathBuf {
    let abs = std::fs::canonicalize(web_root).unwrap_or_else(|_| web_root.to_path_buf());
    abs.parent().map(Path::to_path_buf).unwrap_or(abs)
}

/// The sample file setup-config.php reads: `(path, lines)` where each line keeps its line
/// ending (PHP `file()`). `path` is `None` for the embedded copy.
pub fn read_config_sample(ctx: &Ctx) -> (Option<PathBuf>, Vec<String>) {
    let web_root = ctx.cfg().web_root.clone();
    let candidates: Vec<PathBuf> = match settings(ctx).sample_path {
        Some(p) => vec![p],
        None => vec![
            web_root.join("wp-config-sample.php"),
            parent_of(&web_root).join("wp-config-sample.php"),
        ],
    };
    for c in candidates {
        if let Ok(src) = std::fs::read(&c) {
            return (Some(c), php_file_lines(&String::from_utf8_lossy(&src)));
        }
    }
    (None, php_file_lines(WP_CONFIG_SAMPLE))
}

/// PHP `file()`: lines including their `\n`.
pub fn php_file_lines(src: &str) -> Vec<String> {
    src.split_inclusive('\n').map(str::to_string).collect()
}

/// Where `wp-config.php` must be written: the configured path, `$RUSTFOLIO_CONFIG`, else
/// `ABSPATH . 'wp-config.php'` when the sample is in ABSPATH (or embedded) and
/// `dirname( ABSPATH ) . '/wp-config.php'` when the sample was found one level up.
pub fn config_write_path(ctx: &Ctx, sample_path: Option<&Path>) -> PathBuf {
    if let Some(p) = settings(ctx).config_path {
        return p;
    }
    if let Ok(p) = std::env::var("RUSTFOLIO_CONFIG")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    let web_root = &ctx.cfg().web_root;
    if web_root.join("wp-config-sample.php").exists() {
        return web_root.join("wp-config.php");
    }
    match sample_path {
        // The sample was found one level up (the develop repository layout).
        Some(s) if s == parent_of(web_root).join("wp-config-sample.php") => {
            parent_of(web_root).join("wp-config.php")
        }
        // An explicit sample path or the embedded sample.
        _ => web_root.join("wp-config.php"),
    }
}

/// The checks setup-config.php makes before doing anything.
pub enum ExistingConfig {
    /// No configuration file.
    None,
    /// `ABSPATH . 'wp-config.php'` (or the configured path) exists.
    InRoot(PathBuf),
    /// `ABSPATH . '../wp-config.php'` exists and is not part of another installation.
    OneLevelUp(PathBuf),
}

/// Whether a configuration file already exists (setup-config.php's two `file_exists()`
/// checks; the configured/`RUSTFOLIO_CONFIG` path counts as `ABSPATH . 'wp-config.php'`).
pub fn existing_config(ctx: &Ctx) -> ExistingConfig {
    let web_root = ctx.cfg().web_root.clone();
    let mut root_candidates = vec![web_root.join("wp-config.php")];
    if let Some(p) = settings(ctx).config_path {
        root_candidates.insert(0, p);
    } else if let Ok(p) = std::env::var("RUSTFOLIO_CONFIG")
        && !p.is_empty()
    {
        root_candidates.insert(0, PathBuf::from(p));
    }
    for c in root_candidates {
        if c.exists() {
            return ExistingConfig::InRoot(c);
        }
    }
    let parent = parent_of(&web_root);
    let up = parent.join("wp-config.php");
    if up.exists() && !parent.join("wp-settings.php").exists() {
        return ExistingConfig::OneLevelUp(up);
    }
    ExistingConfig::None
}

/// wp-load.php's lookup: the `wp-config.php` WordPress would load for this web root —
/// `$RUSTFOLIO_CONFIG`, `<web root>/wp-config.php`, or `<web root>/../wp-config.php` when
/// that directory is not another WordPress installation. `None` = start the setup flow.
/// The server should use this (and not only `<web root>/wp-config.php`) to decide whether
/// it boots normally or in no-config mode.
pub fn locate_wp_config(web_root: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RUSTFOLIO_CONFIG")
        && !p.is_empty()
    {
        let p = PathBuf::from(p);
        return p.exists().then_some(p);
    }
    let in_root = web_root.join("wp-config.php");
    if in_root.exists() {
        return Some(in_root);
    }
    let parent = parent_of(web_root);
    let up = parent.join("wp-config.php");
    if up.exists() && !parent.join("wp-settings.php").exists() {
        return Some(up);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_round_trip() {
        let s = ReloadSignal::default();
        let c = s.clone();
        assert!(!s.take());
        c.request();
        assert!(s.is_requested());
        assert!(s.take());
        assert!(!c.is_requested());
    }

    #[test]
    fn sample_lines_keep_crlf() {
        let lines = php_file_lines(WP_CONFIG_SAMPLE);
        assert_eq!(lines[0], "<?php\r\n");
        assert!(lines.iter().any(|l| l.starts_with("$table_prefix =")));
        assert_eq!(lines.concat(), WP_CONFIG_SAMPLE);
    }

    #[test]
    fn locate_prefers_root_then_parent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("web");
        std::fs::create_dir(&root).unwrap();
        if std::env::var("RUSTFOLIO_CONFIG").is_ok() {
            return;
        }
        assert_eq!(locate_wp_config(&root), None);
        std::fs::write(dir.path().join("wp-config.php"), "<?php").unwrap();
        assert_eq!(
            locate_wp_config(&root),
            Some(
                std::fs::canonicalize(dir.path())
                    .unwrap()
                    .join("wp-config.php")
            )
        );
        std::fs::write(dir.path().join("wp-settings.php"), "<?php").unwrap();
        assert_eq!(locate_wp_config(&root), None);
        std::fs::write(root.join("wp-config.php"), "<?php").unwrap();
        assert_eq!(locate_wp_config(&root), Some(root.join("wp-config.php")));
    }
}
