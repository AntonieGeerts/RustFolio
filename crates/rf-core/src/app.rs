//! Process state ([`App`]) and request state ([`Ctx`]).

use crate::cache::ObjectCache;
use crate::config::Config;
use crate::db::Db;
use crate::hooks::Hooks;
use crate::http::{Request, Response};
use crate::plugin::Plugin;
use crate::typemap::{LocalTypeMap, TypeMap};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Builder used during boot. Every crate's `register(&mut AppBuilder)` adds hooks and registries.
pub struct AppBuilder {
    pub cfg: Config,
    /// None only in offline/unit-test apps.
    pub db: Option<Db>,
    pub hooks: Hooks,
    /// Boot-time registries keyed by type (e.g. `PostTypeRegistry`, `BlockTypeRegistry`).
    pub ext: TypeMap,
    pub plugins: Vec<Arc<dyn Plugin>>,
}

impl AppBuilder {
    pub fn new(cfg: Config, db: Option<Db>) -> Self {
        AppBuilder { cfg, db, hooks: Hooks::new(), ext: TypeMap::new(), plugins: Vec::new() }
    }
    /// Get-or-create a registry.
    pub fn registry<T: Default + Send + Sync + 'static>(&mut self) -> &mut T {
        self.ext.entry::<T>()
    }
    pub fn add_plugin(&mut self, p: Arc<dyn Plugin>) {
        self.plugins.push(p);
    }
    pub fn build(mut self) -> Arc<App> {
        self.hooks.freeze();
        Arc::new(App {
            cfg: self.cfg,
            db: self.db,
            hooks: self.hooks,
            ext: self.ext,
            plugins: self.plugins,
        })
    }

    /// Run `f` with a temporary request context built from the current boot state, e.g. to
    /// apply registration filters (`register_post_type_args`) at boot. Hooks added through
    /// the context and per-request state are discarded; registries in `ext` are kept.
    pub fn with_ctx<R>(&mut self, f: impl FnOnce(&Ctx) -> R) -> R {
        let mut hooks = self.hooks.clone();
        hooks.freeze();
        let app = Arc::new(App {
            cfg: self.cfg.clone(),
            db: self.db.clone(),
            hooks,
            ext: std::mem::take(&mut self.ext),
            plugins: self.plugins.clone(),
        });
        let r = {
            let ctx = Ctx::cli(app.clone());
            f(&ctx)
        };
        match Arc::try_unwrap(app) {
            Ok(app) => self.ext = app.ext,
            Err(_) => panic!("AppBuilder::with_ctx: the temporary App outlived the closure"),
        }
        r
    }
}

/// Immutable process-wide state.
pub struct App {
    pub cfg: Config,
    db: Option<Db>,
    /// Hooks registered at boot; copied into every [`Ctx`].
    pub hooks: Hooks,
    /// Boot-time registries keyed by type.
    pub ext: TypeMap,
    pub plugins: Vec<Arc<dyn Plugin>>,
}

impl App {
    pub fn db(&self) -> &Db {
        self.db.as_ref().expect("this App has no database (offline app)")
    }
    pub fn has_db(&self) -> bool {
        self.db.is_some()
    }
    /// Read a boot-time registry.
    pub fn get<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.ext.get::<T>()
    }
}

/// Headers/cookies/status accumulated while handling a request (PHP `header()`, `setcookie()`).
#[derive(Default, Debug, Clone)]
pub struct OutMeta {
    pub status: Option<u16>,
    pub headers: Vec<(String, String)>,
}

/// Request-wide flags that WordPress keeps in constants and globals (`is_admin()`,
/// `$pagenow`, `DOING_AJAX`, `REST_REQUEST`, `wp_installing()`, ...). Set by the router
/// before handing the request to a handler.
#[derive(Default, Debug, Clone)]
pub struct ReqEnv {
    /// `is_admin()` (`WP_ADMIN`).
    pub is_admin: bool,
    /// `is_network_admin()` (`WP_NETWORK_ADMIN`).
    pub is_network_admin: bool,
    /// `is_user_admin()` (`WP_USER_ADMIN`).
    pub is_user_admin: bool,
    /// `$pagenow`, e.g. `index.php`, `wp-login.php`, `post.php`.
    pub pagenow: String,
    /// `wp_doing_ajax()` (`DOING_AJAX`).
    pub doing_ajax: bool,
    /// `wp_doing_cron()` (`DOING_CRON`).
    pub doing_cron: bool,
    /// `REST_REQUEST` / `wp_is_serving_rest_request()`.
    pub rest_request: bool,
    /// `XMLRPC_REQUEST`.
    pub xmlrpc_request: bool,
    /// `IFRAME_REQUEST`.
    pub iframe_request: bool,
    /// `wp_installing()` (`WP_INSTALLING`).
    pub installing: bool,
    /// `WP_SETUP_CONFIG`.
    pub setup_config: bool,
    /// `$typenow` (admin screens).
    pub typenow: String,
    /// `$taxnow` (admin screens).
    pub taxnow: String,
    /// `$hook_suffix` (admin screens).
    pub hook_suffix: String,
    /// The `FORCE_SSL_ADMIN` value as computed at bootstrap (`wp_ssl_constants()`), when no
    /// constant is configured. `None` = not yet computed (done lazily on first use).
    pub force_ssl_admin: Option<bool>,
}

type ObCallback = Box<dyn FnOnce(&Ctx, String) -> String>;

/// `$current_user` is `null` (not determined yet).
const USER_UNSET: u8 = 0;
/// `determine_current_user` is running.
const USER_DETERMINING: u8 = 1;
/// `$current_user` is set.
const USER_SET: u8 = 2;

/// Maps the id passed to `wp_set_current_user()` to the id of the resulting `WP_User`
/// (PHP's `new WP_User( $id )` yields ID 0 for a user that does not exist). Registered by
/// the users crate; without it the id is used as is.
pub struct CurrentUserResolver(pub UserResolverFn);

/// The [`CurrentUserResolver`] function type.
pub type UserResolverFn = Arc<dyn Fn(&Ctx, u64) -> u64 + Send + Sync>;

/// One level of PHP output buffering.
struct ObLevel {
    buf: String,
    cb: Option<ObCallback>,
}

/// Per-request context — the RustFolio replacement for PHP's request globals.
pub struct Ctx {
    pub app: Arc<App>,
    /// Shortcut to the database (panics on offline apps when used).
    db_handle: Option<Db>,
    pub req: Request,
    /// Request-local hooks (start as a copy of the boot hooks).
    pub hooks: RefCell<Hooks>,
    /// Non-persistent object cache (`wp_cache_*`).
    pub cache: RefCell<ObjectCache>,
    /// Typed per-request state (current query, enqueued scripts, global `$post`, ...).
    pub state: LocalTypeMap,
    user_id: Cell<u64>,
    /// PHP `$current_user`: [`USER_UNSET`], [`USER_DETERMINING`] or [`USER_SET`].
    user_state: Cell<u8>,
    /// `define()`s made while handling this request (`DOING_AUTOSAVE`, `IFRAME_REQUEST` ...).
    defines: RefCell<indexmap::IndexMap<String, crate::Value>>,
    /// `$_SERVER['REQUEST_URI'] = ...` override (see [`Ctx::set_request_uri`]).
    request_uri_override: RefCell<Option<String>>,
    /// Pending response headers/cookies/status.
    pub out: RefCell<OutMeta>,
    /// Request start (unix seconds) — `time()` / `$_SERVER['REQUEST_TIME']`.
    pub request_time: i64,
    /// Request start with microseconds (`microtime(true)`).
    pub request_time_float: f64,
    /// Request flags (`is_admin()`, `$pagenow`, `DOING_AJAX`, ...).
    pub env: RefCell<ReqEnv>,
    /// PHP output buffer stack; level 0 is the response body.
    ob: RefCell<Vec<ObLevel>>,
    /// Set by [`Ctx::exit`]: the request is finished (PHP `exit` / `die`).
    exit: RefCell<Option<Response>>,
    exiting: Cell<bool>,
}

impl Ctx {
    pub fn new(app: Arc<App>, req: Request) -> Ctx {
        let hooks = app.hooks.clone();
        let db_handle = app.db.clone();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        Ctx {
            app,
            db_handle,
            req,
            hooks: RefCell::new(hooks),
            cache: RefCell::new(ObjectCache::default()),
            state: LocalTypeMap::default(),
            user_id: Cell::new(0),
            user_state: Cell::new(USER_UNSET),
            defines: RefCell::new(indexmap::IndexMap::new()),
            request_uri_override: RefCell::new(None),
            out: RefCell::new(OutMeta::default()),
            request_time: now.as_secs() as i64,
            request_time_float: now.as_secs_f64(),
            env: RefCell::new(ReqEnv::default()),
            ob: RefCell::new(vec![ObLevel { buf: String::new(), cb: None }]),
            exit: RefCell::new(None),
            exiting: Cell::new(false),
        }
    }

    // ---- exit / die ----

    /// PHP `exit` from anywhere, including inside a hook callback (e.g. `wp_redirect(); exit;`
    /// in a `template_redirect` callback). Remaining callbacks of the running hooks are
    /// skipped and the handler that started the request must return as soon as it sees
    /// [`Ctx::exiting`] (use [`Ctx::check_exit`]). `resp: None` ends the request with the
    /// output and headers produced so far.
    pub fn exit(&self, resp: Option<Response>) {
        self.exiting.set(true);
        if let Some(r) = resp {
            *self.exit.borrow_mut() = Some(r);
        }
    }
    /// Has [`Ctx::exit`] been called?
    pub fn exiting(&self) -> bool {
        self.exiting.get()
    }
    /// `Err(RfError::Halt(..))` with the exit response if [`Ctx::exit`] has been called, so
    /// handlers can write `ctx.check_exit()?;` after running hooks.
    pub fn check_exit(&self) -> crate::RfResult<()> {
        if !self.exiting.get() {
            return Ok(());
        }
        Err(crate::RfError::halt(self.take_exit_response()))
    }
    /// The response for an exited request: the explicit exit response, or the buffered
    /// output with the pending status/headers.
    pub fn take_exit_response(&self) -> Response {
        let explicit = self.exit.borrow_mut().take();
        match explicit {
            Some(r) => self.finalize(r),
            None => {
                let body = self.take_output();
                let mut r = Response::html(body);
                // PHP's default `text/html` only applies when no `Content-Type` was sent
                // (e.g. the feed type sent by `WP::send_headers()` before a HEAD exit or a
                // canonical redirect).
                let has_type = self.out.borrow().headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("content-type"));
                if has_type {
                    r.headers.retain(|(n, _)| !n.eq_ignore_ascii_case("content-type"));
                }
                self.finalize(r)
            }
        }
    }

    /// Read the request flags.
    pub fn env(&self) -> std::cell::Ref<'_, ReqEnv> {
        self.env.borrow()
    }
    /// Modify the request flags.
    pub fn env_mut(&self) -> std::cell::RefMut<'_, ReqEnv> {
        self.env.borrow_mut()
    }
    /// `is_admin()`.
    pub fn is_admin(&self) -> bool {
        self.env.borrow().is_admin
    }
    /// `wp_installing()`.
    pub fn installing(&self) -> bool {
        self.env.borrow().installing
    }

    // ---- output buffering (PHP `echo` / `ob_*`) ----

    /// PHP `echo`: append to the innermost output buffer.
    pub fn echo(&self, s: &str) {
        let mut ob = self.ob.borrow_mut();
        ob.last_mut().expect("base output level").buf.push_str(s);
    }
    /// `ob_start()`.
    pub fn ob_start(&self) {
        self.ob.borrow_mut().push(ObLevel { buf: String::new(), cb: None });
    }
    /// `ob_start( $callback )`: the callback receives the buffer when it is flushed
    /// (`ob_end_flush()` or the end of the request) and returns what is output.
    pub fn ob_start_with(&self, cb: impl FnOnce(&Ctx, String) -> String + 'static) {
        self.ob.borrow_mut().push(ObLevel { buf: String::new(), cb: Some(Box::new(cb)) });
    }
    /// `ob_get_level()` (0 = no user buffer open).
    pub fn ob_level(&self) -> usize {
        self.ob.borrow().len() - 1
    }
    /// `ob_get_contents()`.
    pub fn ob_get_contents(&self) -> String {
        self.ob.borrow().last().map(|l| l.buf.clone()).unwrap_or_default()
    }
    /// `ob_get_clean()`: close the innermost buffer and return its contents (the callback,
    /// if any, is not run — same as PHP). Returns `None` when no buffer is open.
    pub fn ob_get_clean(&self) -> Option<String> {
        let mut ob = self.ob.borrow_mut();
        if ob.len() <= 1 {
            return None;
        }
        ob.pop().map(|l| l.buf)
    }
    /// `ob_end_clean()`.
    pub fn ob_end_clean(&self) -> bool {
        self.ob_get_clean().is_some()
    }
    /// `ob_end_flush()`: close the innermost buffer, pass it through its callback and append
    /// the result to the enclosing level.
    pub fn ob_end_flush(&self) -> bool {
        let level = {
            let mut ob = self.ob.borrow_mut();
            if ob.len() <= 1 {
                return false;
            }
            ob.pop().expect("checked")
        };
        let out = match level.cb {
            Some(cb) => cb(self, level.buf),
            None => level.buf,
        };
        self.echo(&out);
        true
    }
    /// `ob_get_flush()`.
    pub fn ob_get_flush(&self) -> Option<String> {
        let contents = self.ob_get_contents();
        self.ob_end_flush().then_some(contents)
    }
    /// Run `f` with output captured (`ob_start(); f(); ob_get_clean()`).
    pub fn capture(&self, f: impl FnOnce()) -> String {
        self.ob_start();
        f();
        self.ob_get_clean().unwrap_or_default()
    }
    /// Flush every open buffer (running callbacks, innermost first) and take the response
    /// body accumulated so far.
    pub fn take_output(&self) -> String {
        while self.ob_end_flush() {}
        std::mem::take(&mut self.ob.borrow_mut()[0].buf)
    }

    /// A context with an empty GET request to `/` (CLI tasks, cron, tests).
    pub fn cli(app: Arc<App>) -> Ctx {
        Ctx::new(app, Request::get("/"))
    }

    pub fn db(&self) -> &Db {
        self.db_handle.as_ref().expect("this Ctx has no database (offline app)")
    }
    pub fn cfg(&self) -> &Config {
        &self.app.cfg
    }

    /// Per-request typed state (created with `Default` on first access).
    pub fn st<T: Default + 'static>(&self) -> Rc<RefCell<T>> {
        self.state.get::<T>()
    }

    /// Boot-time registry access.
    pub fn reg<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.app.get::<T>()
    }

    /// `get_current_user_id()` (0 = logged out). The first call determines the user like
    /// `_wp_get_current_user()`: 0 for XML-RPC requests, otherwise the
    /// `determine_current_user` filter (initial value `false`), then
    /// [`Ctx::wp_set_current_user`], which fires `set_current_user`.
    pub fn current_user_id(&self) -> u64 {
        if self.user_state.get() == USER_UNSET {
            self.user_state.set(USER_DETERMINING);
            let id = if self.env.borrow().xmlrpc_request {
                0
            } else {
                let v = crate::hooks::apply_filters(self, "determine_current_user", crate::Value::Bool(false), &[]);
                if crate::php::truthy(&v) { crate::php::absint(&v) } else { 0 }
            };
            if self.user_state.get() == USER_DETERMINING {
                self.user_state.set(USER_UNSET);
                self.wp_set_current_user(id);
            }
        }
        self.user_id.get()
    }
    /// The current user id if it has already been determined (`None` while `$current_user`
    /// is `null`, i.e. before the first `current_user_id()` / `wp_set_current_user()` and
    /// after [`Ctx::reset_current_user`]).
    pub fn current_user_id_if_set(&self) -> Option<u64> {
        (self.user_state.get() == USER_SET).then(|| self.user_id.get())
    }
    /// Sets the current user id **without** firing `set_current_user` (low-level setter for
    /// callers that fire the action themselves). Prefer [`Ctx::wp_set_current_user`].
    pub fn set_current_user_id(&self, id: u64) {
        self.user_state.set(USER_SET);
        self.user_id.set(id);
    }
    /// `wp_set_current_user( $id )`: does nothing when `$current_user` is already set to
    /// this id; otherwise sets it (through [`CurrentUserResolver`] when registered) and fires
    /// `set_current_user`. Returns whether the user was (re)set.
    pub fn wp_set_current_user(&self, id: u64) -> bool {
        if self.user_state.get() == USER_SET && self.user_id.get() == id {
            return false;
        }
        let resolved = match self.reg::<CurrentUserResolver>() {
            Some(r) => (r.0)(self, id),
            None => id,
        };
        self.user_state.set(USER_SET);
        self.user_id.set(resolved);
        crate::hooks::do_action(self, "set_current_user", &[]);
        true
    }
    /// `$current_user = null`: the next [`Ctx::current_user_id`] determines the user again
    /// (e.g. `WP_REST_Server::serve_request()` once `REST_REQUEST` is defined).
    pub fn reset_current_user(&self) {
        self.user_state.set(USER_UNSET);
        self.user_id.set(0);
    }
    pub fn is_user_logged_in(&self) -> bool {
        self.current_user_id() > 0
    }

    // ---- request-level constants / $_SERVER overrides ----

    /// PHP `define( $name, $value )` during the request (`DOING_AUTOSAVE`, `IFRAME_REQUEST`,
    /// `WP_ADMIN` ...). Returns `false` (and changes nothing) when the constant is already
    /// defined, like PHP. Defining one of the request-flag constants also sets the matching
    /// [`ReqEnv`] flag.
    pub fn define(&self, name: &str, value: crate::Value) -> bool {
        if self.constant(name).is_some() {
            return false;
        }
        let on = crate::php::truthy(&value);
        {
            let mut env = self.env.borrow_mut();
            match name {
                "WP_ADMIN" => env.is_admin = on,
                "WP_NETWORK_ADMIN" => env.is_network_admin = on,
                "WP_USER_ADMIN" => env.is_user_admin = on,
                "DOING_AJAX" => env.doing_ajax = on,
                "DOING_CRON" => env.doing_cron = on,
                "REST_REQUEST" => env.rest_request = on,
                "XMLRPC_REQUEST" => env.xmlrpc_request = on,
                "IFRAME_REQUEST" => env.iframe_request = on,
                "WP_INSTALLING" => env.installing = on,
                "WP_SETUP_CONFIG" => env.setup_config = on,
                _ => {}
            }
        }
        self.defines.borrow_mut().insert(name.to_string(), value);
        true
    }
    /// `defined( $name ) ? constant( $name ) : null`: request-level [`Ctx::define`]s first,
    /// then the request flags of [`ReqEnv`] that WordPress keeps in constants (`true` when
    /// set), then the wp-config.php constants (as strings; `true`/`false` are `"1"`/`""`).
    pub fn constant(&self, name: &str) -> Option<crate::Value> {
        if let Some(v) = self.defines.borrow().get(name) {
            return Some(v.clone());
        }
        let flag = {
            let env = self.env.borrow();
            match name {
                "WP_ADMIN" => env.is_admin,
                "WP_NETWORK_ADMIN" => env.is_network_admin,
                "WP_USER_ADMIN" => env.is_user_admin,
                "DOING_AJAX" => env.doing_ajax,
                "DOING_CRON" => env.doing_cron,
                "REST_REQUEST" => env.rest_request,
                "XMLRPC_REQUEST" => env.xmlrpc_request,
                "IFRAME_REQUEST" => env.iframe_request,
                "WP_INSTALLING" => env.installing,
                "WP_SETUP_CONFIG" => env.setup_config,
                _ => false,
            }
        };
        if flag {
            return Some(crate::Value::Bool(true));
        }
        self.app.cfg.constant(name).map(|v| crate::Value::String(v.to_string()))
    }
    /// `defined( $name )`.
    pub fn defined(&self, name: &str) -> bool {
        self.constant(name).is_some()
    }
    /// `defined( $name ) && constant( $name )` (PHP truthiness); `default` when undefined.
    pub fn constant_bool(&self, name: &str, default: bool) -> bool {
        self.constant(name).map_or(default, |v| crate::php::truthy(&v))
    }
    /// `$_SERVER['REQUEST_URI'] = $uri` (e.g. edit-tags.php's `remove_query_arg()` after a
    /// notice). Seen by [`Ctx::request_uri`].
    pub fn set_request_uri(&self, uri: impl Into<String>) {
        *self.request_uri_override.borrow_mut() = Some(uri.into());
    }
    /// `$_SERVER['REQUEST_URI']`: the [`Ctx::set_request_uri`] override, else the request's.
    pub fn request_uri(&self) -> String {
        match &*self.request_uri_override.borrow() {
            Some(u) => u.clone(),
            None => self.req.request_uri(),
        }
    }

    /// `time()`.
    pub fn time(&self) -> i64 {
        self.request_time
    }

    /// PHP `header()`; replaces an existing header of the same name.
    pub fn header(&self, name: &str, value: &str) {
        let mut o = self.out.borrow_mut();
        o.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        o.headers.push((name.to_string(), value.to_string()));
    }
    /// Append a header without replacing (Set-Cookie, Link).
    pub fn add_header(&self, name: &str, value: &str) {
        self.out.borrow_mut().headers.push((name.to_string(), value.to_string()));
    }
    pub fn remove_header(&self, name: &str) {
        self.out.borrow_mut().headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    }
    /// `status_header()`.
    pub fn status(&self, code: u16) {
        self.out.borrow_mut().status = Some(code);
    }
    /// PHP `setcookie()`. `expire` = unix time (0 = session cookie).
    #[allow(clippy::too_many_arguments)]
    pub fn set_cookie(&self, name: &str, value: &str, expire: i64, path: &str, domain: &str, secure: bool, httponly: bool) {
        let mut c = format!("{}=", name);
        if value.is_empty() {
            // ext/standard/head.c: an empty value deletes the cookie (expiry in the past).
            c.push_str("deleted; expires=Thu, 01 Jan 1970 00:00:01 GMT; Max-Age=0");
        } else {
            c.push_str(&urlencoding_encode(value));
        }
        if !value.is_empty() && expire > 0 {
            let dt = chrono::DateTime::from_timestamp(expire, 0).unwrap_or_default();
            c.push_str(&format!("; expires={}", dt.format("%a, %d %b %Y %H:%M:%S GMT")));
            let max_age = (expire - self.time()).max(0);
            c.push_str(&format!("; Max-Age={max_age}"));
        }
        if !path.is_empty() {
            c.push_str(&format!("; path={path}"));
        }
        if !domain.is_empty() {
            c.push_str(&format!("; domain={domain}"));
        }
        if secure {
            c.push_str("; secure");
        }
        if httponly {
            c.push_str("; HttpOnly");
        }
        self.add_header("Set-Cookie", &c);
    }

    /// Merge pending headers/status into a response (headers set on the response win).
    /// The pending status and headers are consumed, so finalizing twice (e.g. an exit
    /// response that is finalized again by the dispatcher) cannot duplicate `Set-Cookie` /
    /// `Link` headers.
    pub fn finalize(&self, mut resp: Response) -> Response {
        let o = std::mem::take(&mut *self.out.borrow_mut());
        if let Some(s) = o.status
            && resp.status == 200
        {
            resp.status = s;
        }
        let mut merged: Vec<(String, String)> = Vec::new();
        for (n, v) in o.headers {
            let overridden = !n.eq_ignore_ascii_case("set-cookie")
                && !n.eq_ignore_ascii_case("link")
                && resp.headers.iter().any(|(rn, _)| rn.eq_ignore_ascii_case(&n));
            if !overridden {
                merged.push((n, v));
            }
        }
        merged.append(&mut resp.headers);
        resp.headers = merged;
        resp
    }
}

fn urlencoding_encode(s: &str) -> String {
    // PHP setcookie() uses urlencode-like encoding (space → %20 for rawurlencode semantics)
    percent_encoding::utf8_percent_encode(s, crate::util::RAWURLENCODE_SET).to_string()
}
