//! Request routing: which handler answers a request, the RustFolio replacement for
//! "which PHP file does the web server execute".
//!
//! Crates register handlers at boot:
//!
//! ```ignore
//! b.registry::<Routes>().script("wp-login.php", Arc::new(|ctx| login::handle(ctx)));
//! b.registry::<Routes>().script("wp-admin/options-general.php", Arc::new(admin::options_general));
//! b.registry::<Routes>().front(Arc::new(|ctx| frontend::index(ctx)));   // index.php
//! ```
//!
//! The server resolves a request path to a script path relative to the web root
//! (`/wp-admin/` → `wp-admin/index.php`, `/` and every non-file URL → `index.php`) and calls
//! the matching handler. `index.php` (pretty permalinks, `/wp-json/...`, feeds, sitemaps,
//! robots.txt) goes to the front controller.

use crate::app::Ctx;
use crate::error::RfResult;
use crate::http::Response;
use indexmap::IndexMap;
use std::sync::Arc;

/// A request handler (the body of one PHP entry script).
pub type Handler = Arc<dyn Fn(&Ctx) -> RfResult<Response> + Send + Sync>;

/// Registry of entry points. Later registrations replace earlier ones for the same path.
#[derive(Default, Clone)]
pub struct Routes {
    scripts: IndexMap<String, Handler>,
    front: Option<Handler>,
}

impl Routes {
    /// Register the handler for a PHP entry script, e.g. `wp-login.php`,
    /// `wp-admin/edit.php`, `wp-admin/admin-ajax.php` (no leading slash).
    pub fn script(&mut self, path: &str, h: Handler) -> &mut Self {
        self.scripts.insert(path.trim_start_matches('/').to_string(), h);
        self
    }
    /// Register the front controller (`index.php`): permalinks, REST, feeds, sitemaps...
    pub fn front(&mut self, h: Handler) -> &mut Self {
        self.front = Some(h);
        self
    }
    /// Handler for a script path (`index.php` resolves to the front controller).
    pub fn get(&self, script: &str) -> Option<&Handler> {
        let script = script.trim_start_matches('/');
        if script == "index.php" {
            if let Some(h) = self.scripts.get("index.php") {
                return Some(h);
            }
            return self.front.as_ref();
        }
        self.scripts.get(script)
    }
    /// The front controller, if registered.
    pub fn front_handler(&self) -> Option<&Handler> {
        self.front.as_ref()
    }
    /// All registered script paths (diagnostics).
    pub fn scripts(&self) -> impl Iterator<Item = &String> {
        self.scripts.keys()
    }
}

/// Is `path` (URL path, already percent-decoded, no query) a PHP entry script? Returns the
/// script path relative to the web root: `/wp-login.php` → `wp-login.php`,
/// `/wp-admin/` → `wp-admin/index.php`, `/wp-admin/network/` → `wp-admin/network/index.php`.
/// `None` for every other path (handled by static files or the front controller).
pub fn script_for_path(path: &str) -> Option<String> {
    let p = path.trim_start_matches('/');
    if p.ends_with(".php") {
        return Some(p.to_string());
    }
    if p == "wp-admin/" || p == "wp-admin/network/" || p == "wp-admin/user/" {
        return Some(format!("{p}index.php"));
    }
    None
}
