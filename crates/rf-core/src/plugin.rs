//! RustFolio plugins. PHP plugins cannot run; plugins are Rust crates implementing
//! [`Plugin`] and compiled into the binary. They appear on the Plugins screen and are
//! activated/deactivated through the `active_plugins` option exactly like WordPress
//! (the plugin's `file()` is what's stored, e.g. `hello.php`).

use crate::app::{AppBuilder, Ctx};

/// Plugin header data (what WordPress parses from the plugin file's comment header).
#[derive(Debug, Clone, Default)]
pub struct PluginHeader {
    pub name: String,
    pub plugin_uri: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub author_uri: String,
    pub text_domain: String,
    pub requires_wp: String,
    pub requires_php: String,
    pub network: bool,
}

pub trait Plugin: Send + Sync {
    /// Basename as stored in `active_plugins`, e.g. `hello.php` or `akismet/akismet.php`.
    fn file(&self) -> &str;
    fn header(&self) -> PluginHeader;
    /// Called once at boot for every *installed* plugin. Register hooks here; check
    /// [`is_plugin_active`] inside callbacks or use [`Plugin::boot_active`].
    fn boot(&self, _b: &mut AppBuilder) {}
    /// Called at the start of each request when the plugin is active (`plugins_loaded`).
    fn load(&self, _ctx: &Ctx) {}
    /// Activation hook.
    fn activate(&self, _ctx: &Ctx) {}
    /// Deactivation hook.
    fn deactivate(&self, _ctx: &Ctx) {}
}

/// Whether a plugin file is in the `active_plugins` option.
pub fn is_plugin_active(ctx: &Ctx, file: &str) -> bool {
    match crate::options::get_option(ctx, "active_plugins") {
        crate::Value::Array(a) => a.iter().any(|v| v.as_str() == Some(file)),
        crate::Value::Object(m) => m.values().any(|v| v.as_str() == Some(file)),
        _ => false,
    }
}
