//! Plugin-file admin pages (`admin.php?page=my-plugin/page.php`): WordPress includes the
//! PHP file; RustFolio plugins register a callback for the file path instead.

use crate::ActionCallback;
use indexmap::IndexMap;
use rf_core::Ctx;

/// Boot registry: plugin page file (relative to the plugins dir) → page body callback.
#[derive(Default, Clone)]
pub struct PluginFilePages(pub IndexMap<String, ActionCallback>);

/// The callback serving `admin.php?page={file}`, if registered.
pub fn plugin_file_page(ctx: &Ctx, file: &str) -> Option<ActionCallback> {
    ctx.reg::<PluginFilePages>().and_then(|r| r.0.get(file).cloned())
}

/// Is `file` a plugin file RustFolio knows (a registered plugin page or a plugin's main
/// file)?
pub fn registered_plugin_file(ctx: &Ctx, file: &str) -> bool {
    plugin_file_page(ctx, file).is_some() || ctx.app.plugins.iter().any(|p| p.file() == file)
}
