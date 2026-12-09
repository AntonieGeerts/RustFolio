//! `wp_xmlrpc_server` (wp-includes/class-wp-xmlrpc-server.php) on top of `IXR_Server`:
//! construction (method table, `xmlrpc_methods`, `xmlrpc_blog_options`, `is_enabled`),
//! dispatch (`IXR_Server::call()` / `multiCall()`), `login()`, `error()` / `output()` and
//! the shared helpers of the API methods (custom fields, date conversion).
//!
//! The API methods themselves live in [`crate::methods`] (`wp.*`), [`crate::legacy`]
//! (`blogger.*`, `metaWeblog.*`, `mt.*`), [`crate::pingback`](mod@crate::pingback) and [`crate::prepare`]
//! (`_prepare_*`).
//!
//! Return values follow PHP: a method returns a PHP value ([`Value`]); an `IXR_Error` is
//! the marker object `{"__class":"IXR_Error","code":..,"message":..}` (see
//! [`IxrError::to_value`]). The outer `RfResult` only carries database failures and
//! `wp_die()` halts.

use crate::compat::t;
use crate::ixr::{
    self, IxrDate, IxrError, IxrMessage, method_response_xml, output_document, value_xml,
};
use crate::php;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::{Ctx, Response, RfResult, Value};
use rf_models::User;
use serde_json::{Map, json};
use std::sync::Arc;

/// What an XML-RPC method returns (PHP `mixed`; an `IXR_Error` marker is a fault).
pub type MethodResult = RfResult<Value>;

/// A method callback registered by a plugin (the PHP callable a `xmlrpc_methods` filter
/// maps a method name to). Receives the server and the call's `$args`.
pub type XmlrpcCallback =
    Arc<dyn Fn(&Ctx, &mut WpXmlrpcServer, Value) -> MethodResult + Send + Sync>;

/// Boot registry of plugin method callbacks, keyed by the callable name used as the value
/// in the `xmlrpc_methods` filter (e.g. `$methods['my.method'] = 'my_function'`).
#[derive(Clone, Default)]
pub struct XmlrpcFunctions {
    pub functions: IndexMap<String, XmlrpcCallback>,
}

impl XmlrpcFunctions {
    /// Register a callable name (PHP function name) for `xmlrpc_methods` values.
    pub fn add(&mut self, name: &str, cb: XmlrpcCallback) {
        self.functions.insert(name.to_string(), cb);
    }
}

/// The PHP method table of `wp_xmlrpc_server::__construct()`, in order.
pub const METHODS: &[(&str, &str)] = &[
    ("wp.getUsersBlogs", "this:wp_getUsersBlogs"),
    ("wp.newPost", "this:wp_newPost"),
    ("wp.editPost", "this:wp_editPost"),
    ("wp.deletePost", "this:wp_deletePost"),
    ("wp.getPost", "this:wp_getPost"),
    ("wp.getPosts", "this:wp_getPosts"),
    ("wp.newTerm", "this:wp_newTerm"),
    ("wp.editTerm", "this:wp_editTerm"),
    ("wp.deleteTerm", "this:wp_deleteTerm"),
    ("wp.getTerm", "this:wp_getTerm"),
    ("wp.getTerms", "this:wp_getTerms"),
    ("wp.getTaxonomy", "this:wp_getTaxonomy"),
    ("wp.getTaxonomies", "this:wp_getTaxonomies"),
    ("wp.getUser", "this:wp_getUser"),
    ("wp.getUsers", "this:wp_getUsers"),
    ("wp.getProfile", "this:wp_getProfile"),
    ("wp.editProfile", "this:wp_editProfile"),
    ("wp.getPage", "this:wp_getPage"),
    ("wp.getPages", "this:wp_getPages"),
    ("wp.newPage", "this:wp_newPage"),
    ("wp.deletePage", "this:wp_deletePage"),
    ("wp.editPage", "this:wp_editPage"),
    ("wp.getPageList", "this:wp_getPageList"),
    ("wp.getAuthors", "this:wp_getAuthors"),
    ("wp.getCategories", "this:mw_getCategories"),
    ("wp.getTags", "this:wp_getTags"),
    ("wp.newCategory", "this:wp_newCategory"),
    ("wp.deleteCategory", "this:wp_deleteCategory"),
    ("wp.suggestCategories", "this:wp_suggestCategories"),
    ("wp.uploadFile", "this:mw_newMediaObject"),
    ("wp.deleteFile", "this:wp_deletePost"),
    ("wp.getCommentCount", "this:wp_getCommentCount"),
    ("wp.getPostStatusList", "this:wp_getPostStatusList"),
    ("wp.getPageStatusList", "this:wp_getPageStatusList"),
    ("wp.getPageTemplates", "this:wp_getPageTemplates"),
    ("wp.getOptions", "this:wp_getOptions"),
    ("wp.setOptions", "this:wp_setOptions"),
    ("wp.getComment", "this:wp_getComment"),
    ("wp.getComments", "this:wp_getComments"),
    ("wp.deleteComment", "this:wp_deleteComment"),
    ("wp.editComment", "this:wp_editComment"),
    ("wp.newComment", "this:wp_newComment"),
    ("wp.getCommentStatusList", "this:wp_getCommentStatusList"),
    ("wp.getMediaItem", "this:wp_getMediaItem"),
    ("wp.getMediaLibrary", "this:wp_getMediaLibrary"),
    ("wp.getPostFormats", "this:wp_getPostFormats"),
    ("wp.getPostType", "this:wp_getPostType"),
    ("wp.getPostTypes", "this:wp_getPostTypes"),
    ("wp.getRevisions", "this:wp_getRevisions"),
    ("wp.restoreRevision", "this:wp_restoreRevision"),
    ("blogger.getUsersBlogs", "this:blogger_getUsersBlogs"),
    ("blogger.getUserInfo", "this:blogger_getUserInfo"),
    ("blogger.getPost", "this:blogger_getPost"),
    ("blogger.getRecentPosts", "this:blogger_getRecentPosts"),
    ("blogger.newPost", "this:blogger_newPost"),
    ("blogger.editPost", "this:blogger_editPost"),
    ("blogger.deletePost", "this:blogger_deletePost"),
    ("metaWeblog.newPost", "this:mw_newPost"),
    ("metaWeblog.editPost", "this:mw_editPost"),
    ("metaWeblog.getPost", "this:mw_getPost"),
    ("metaWeblog.getRecentPosts", "this:mw_getRecentPosts"),
    ("metaWeblog.getCategories", "this:mw_getCategories"),
    ("metaWeblog.newMediaObject", "this:mw_newMediaObject"),
    ("metaWeblog.deletePost", "this:blogger_deletePost"),
    ("metaWeblog.getUsersBlogs", "this:blogger_getUsersBlogs"),
    ("mt.getCategoryList", "this:mt_getCategoryList"),
    ("mt.getRecentPostTitles", "this:mt_getRecentPostTitles"),
    ("mt.getPostCategories", "this:mt_getPostCategories"),
    ("mt.setPostCategories", "this:mt_setPostCategories"),
    ("mt.supportedMethods", "this:mt_supportedMethods"),
    ("mt.supportedTextFilters", "this:mt_supportedTextFilters"),
    ("mt.getTrackbackPings", "this:mt_getTrackbackPings"),
    ("mt.publishPost", "this:mt_publishPost"),
    ("pingback.ping", "this:pingback_ping"),
    (
        "pingback.extensions.getPingbacks",
        "this:pingback_extensions_getPingbacks",
    ),
    ("demo.sayHello", "this:sayHello"),
    ("demo.addTwoNumbers", "this:addTwoNumbers"),
];

/// The methods that index `$args` before any `minimum_args()` check: called with a single
/// `IXR_Date` parameter (IXR passes it unwrapped) they die with a PHP fatal error.
const INDEXES_ARGS_FIRST: &[&str] = &[
    "blogger_deletePost",
    "blogger_editPost",
    "blogger_getPost",
    "blogger_getRecentPosts",
    "blogger_getUserInfo",
    "blogger_newPost",
    "mw_editPost",
    "mw_getCategories",
    "mw_getPost",
    "mw_getRecentPosts",
    "mw_newPost",
    "mt_getCategoryList",
    "mt_getPostCategories",
    "mt_getRecentPostTitles",
    "mt_publishPost",
    "mt_setPostCategories",
    "pingback_extensions_getPingbacks",
    "pingback_ping",
    "wp_deleteCategory",
    "wp_deleteComment",
    "wp_deletePage",
    "wp_editComment",
    "wp_editPage",
    "wp_getAuthors",
    "wp_getCommentCount",
    "wp_getCommentStatusList",
    "wp_getComment",
    "wp_getComments",
    "wp_getMediaItem",
    "wp_getMediaLibrary",
    "wp_getOptions",
    "wp_getPageList",
    "wp_getPageStatusList",
    "wp_getPageTemplates",
    "wp_getPage",
    "wp_getPages",
    "wp_getPostFormats",
    "wp_getPostStatusList",
    "wp_getTags",
    "wp_newCategory",
    "wp_newComment",
    "wp_newPage",
    "wp_setOptions",
    "wp_suggestCategories",
];

/// PHP `(array) $v` for an XML-RPC value: arrays → their values, `null` → none, an
/// `IXR_Date` → its public properties (all strings), other scalars → themselves.
pub fn php_array_cast(ctx: &Ctx, v: &Value) -> RfResult<Vec<Value>> {
    let _ = ctx;
    Ok(match v {
        Value::Null => Vec::new(),
        _ if php::is_array(v) => php::values(v),
        _ if php::class_of(v) == Some("IXR_Date") => match IxrDate::from_value(v) {
            Some(d) => d.object_vars(),
            None => Vec::new(),
        },
        other => vec![other.clone()],
    })
}

/// PHP 8 semantics of `$v['key']` (read) on a mistyped XML-RPC argument: a string with a
/// non-numeric offset throws a `TypeError`, an object (`IXR_Date`) an `Error`; other
/// scalars read `null`.
pub fn php_read_offset(ctx: &Ctx, v: &Value) -> RfResult<()> {
    if php::is_string(v) {
        return Err(php_fatal_error(
            ctx,
            "Uncaught TypeError: Cannot access offset of type string on string",
        ));
    }
    php_isset_offset(ctx, v)
}

/// PHP 8 semantics of `isset( $v['key'] )` / `empty( $v['key'] )`: only objects without
/// `ArrayAccess` (`IXR_Date`) are fatal.
pub fn php_isset_offset(ctx: &Ctx, v: &Value) -> RfResult<()> {
    match php::class_of(v) {
        Some(class) if class != "__binary" => Err(php_fatal_error(
            ctx,
            &format!("Uncaught Error: Cannot use object of type {class} as array"),
        )),
        _ => Ok(()),
    }
}

/// PHP 8 semantics of `$v['key'] = …` / `unset( $v['key'] )`: fatal for strings (even
/// empty), objects and scalars other than `null` / `false` (auto-vivified or ignored).
pub fn php_write_offset(ctx: &Ctx, v: &Value, unset: bool) -> RfResult<()> {
    php_isset_offset(ctx, v)?;
    let msg = match v {
        _ if php::is_array(v) => return Ok(()),
        Value::Null | Value::Bool(false) => return Ok(()),
        _ if php::is_string(v) && unset => "Uncaught Error: Cannot unset string offsets",
        _ if php::is_string(v) => {
            "Uncaught TypeError: Cannot access offset of type string on string"
        }
        _ if unset => "Uncaught Error: Cannot unset offset in a non-array variable",
        _ => "Uncaught Error: Cannot use a scalar value as an array",
    };
    Err(php_fatal_error(ctx, msg))
}

/// `wp_insert_post()` / `wp_update_post()` with an array / object as `post_content`,
/// `post_title` or `post_excerpt`: `sanitize_post()`'s save filters
/// (`convert_invalid_entities()` …) throw a `TypeError`.
pub fn check_post_text_fields(ctx: &Ctx, data: &Value) -> RfResult<()> {
    for k in ["post_content", "post_title", "post_excerpt"] {
        let v = php::index(data, k);
        if php::is_array(&v) || php::is_marker(&v) && !php::is_string(&v) {
            return Err(php_fatal_error(
                ctx,
                &format!(
                    "Uncaught TypeError: str_contains(): Argument #1 ($haystack) must be of type string, {} given",
                    php::type_name(&v)
                ),
            ));
        }
    }
    Ok(())
}

/// `trim( $v )` (and the other string builtins) on an array / object: a fatal `TypeError`.
pub fn php_string_arg(ctx: &Ctx, func: &str, v: &Value) -> RfResult<()> {
    if php::is_array(v) || (php::is_marker(v) && !php::is_string(v)) {
        return Err(php_fatal_error(
            ctx,
            &format!(
                "Uncaught TypeError: {func}(): Argument #1 ($string) must be of type string, {} given",
                php::type_name(v)
            ),
        ));
    }
    Ok(())
}

/// PHP 8's `in_array( $needle, $fields, true )` on a non-array `$fields` (the
/// `_prepare_*()` helpers): a fatal `TypeError`.
pub fn check_fields(ctx: &Ctx, fields: &Value) -> RfResult<()> {
    if php::is_array(fields) {
        return Ok(());
    }
    Err(php_fatal_error(
        ctx,
        &format!(
            "Uncaught TypeError: in_array(): Argument #2 ($haystack) must be of type array, {} given",
            php::type_name(fields)
        ),
    ))
}

/// `new IXR_Error( $code, $message )` as a PHP value.
pub fn ixr_error(code: i64, message: &str) -> Value {
    IxrError::new(code, message).to_value()
}

/// `$value instanceof IXR_Error`.
pub fn is_ixr_error(v: &Value) -> bool {
    php::class_of(v) == Some("IXR_Error")
}

/// What WordPress answers when the PHP code hits a fatal error
/// (`WP_Fatal_Error_Handler::handle()` → `display_default_error_template()`): the
/// `wp_php_error_message` / `wp_php_error_args` filters and `wp_die()` with status 500 —
/// for XML-RPC requests the `_xmlrpc_wp_die_handler` fault document. `message` is the PHP
/// error message (passed to the filters in the `error_get_last()` array). The status is
/// always 500 (set by the PHP engine on a fatal error).
pub fn php_fatal_error(ctx: &Ctx, message: &str) -> rf_core::RfError {
    let error = json!({"type": 1, "message": message, "file": "", "line": 0});
    let text = format!(
        "<p>{}</p><p><a href=\"{}\">{}</a></p>",
        t(ctx, "There has been a critical error on this website."),
        t(ctx, "https://wordpress.org/documentation/article/faq-troubleshooting/"),
        t(ctx, "Learn more about troubleshooting WordPress.")
    );
    let text = rf_core::hooks::apply_filters_str(
        ctx,
        "wp_php_error_message",
        text,
        std::slice::from_ref(&error),
    );
    let args = apply_filters(
        ctx,
        "wp_php_error_args",
        json!({"response": 500, "exit": false}),
        &[error],
    );
    let status = match php::index(&args, "response") {
        Value::Null => 500,
        v => u16::try_from(php::int_cast(&v)).unwrap_or(500),
    };
    let mut r =
        rf_auth::die::wp_die_response(ctx, text, "", rf_auth::die::DieArgs::status(status));
    // PHP itself answers 500 after a fatal error (headers not sent yet), whatever the
    // die handler did with the status.
    r.status = 500;
    rf_core::RfError::halt(r)
}

/// `wp_xmlrpc_server`.
pub struct WpXmlrpcServer {
    /// `$methods`: method name → callable (`this:wp_getPost`, or a plugin callable name).
    pub methods: Map<String, Value>,
    /// `IXR_Server::$callbacks` (`$methods` plus `system.*`), set by `serve()`.
    pub callbacks: Map<String, Value>,
    /// `$blog_options` (after `xmlrpc_blog_options`).
    pub blog_options: Value,
    /// `$error` (last `IXR_Error`, or whatever `xmlrpc_login_error` returned).
    pub error: Value,
    /// `IXR_Server::$capabilities`.
    pub capabilities: Value,
    /// `IXR_Server::$message` of the request being served.
    pub message: Option<IxrMessage>,
    pub(crate) pingback_processed: bool,
    pub(crate) auth_failed: bool,
    pub(crate) is_enabled: bool,
}

impl WpXmlrpcServer {
    /// `new wp_xmlrpc_server()`.
    pub fn new(ctx: &Ctx) -> WpXmlrpcServer {
        let mut methods = Map::new();
        for (k, v) in METHODS {
            methods.insert((*k).to_string(), Value::from(*v));
        }
        let mut s = WpXmlrpcServer {
            methods,
            callbacks: Map::new(),
            blog_options: Value::Object(Map::new()),
            error: Value::Null,
            capabilities: ixr::default_capabilities(),
            message: None,
            pingback_processed: false,
            auth_failed: false,
            is_enabled: true,
        };
        s.initialise_blog_option_info(ctx);
        let filtered = apply_filters(ctx, "xmlrpc_methods", Value::Object(s.methods.clone()), &[]);
        s.methods = match filtered {
            Value::Object(m) => m,
            Value::Array(a) => a
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => Map::new(),
        };
        s.set_is_enabled(ctx);
        s
    }

    /// `wp_xmlrpc_server::set_is_enabled()`.
    fn set_is_enabled(&mut self, ctx: &Ctx) {
        let mut v = apply_filters(
            ctx,
            "pre_option_enable_xmlrpc",
            Value::Bool(false),
            &[json!("enable_xmlrpc"), json!(false)],
        );
        if v == Value::Bool(false) {
            v = apply_filters(
                ctx,
                "option_enable_xmlrpc",
                Value::Bool(true),
                &[json!("enable_xmlrpc")],
            );
        }
        let v = apply_filters(ctx, "xmlrpc_enabled", v, &[]);
        self.is_enabled = php::truthy(&v);
    }

    /// `$this->is_enabled`.
    pub fn is_enabled(&self) -> bool {
        self.is_enabled
    }

    /// The `$this` argument of the `xmlrpc_call` action (an opaque object marker).
    pub fn server_value() -> Value {
        json!({"__class": "wp_xmlrpc_server"})
    }

    /// `do_action( 'xmlrpc_call', $name, $args, $this )`. `$args` is passed slashed, as
    /// `escape()` left it in PHP.
    pub fn xmlrpc_call(&self, ctx: &Ctx, name: &str, args: &Value) {
        do_action(
            ctx,
            "xmlrpc_call",
            &[json!(name), php::wp_slash_value(args), Self::server_value()],
        );
    }

    /// `wp_xmlrpc_server::initialise_blog_option_info()`.
    pub fn initialise_blog_option_info(&mut self, ctx: &Ctx) {
        let ro = |desc: &str, key: &str, v: Value| -> Value {
            let mut m = Map::new();
            m.insert("desc".into(), json!(t(ctx, desc)));
            m.insert("readonly".into(), json!(true));
            m.insert(key.into(), v);
            Value::Object(m)
        };
        let rw = |desc: &str, option: &str| -> Value {
            json!({"desc": t(ctx, desc), "readonly": false, "option": option})
        };
        let mut o = Map::new();
        o.insert(
            "software_name".into(),
            ro("Software Name", "value", json!("WordPress")),
        );
        o.insert(
            "software_version".into(),
            ro(
                "Software Version",
                "value",
                json!(crate::compat::get_bloginfo(ctx, "version")),
            ),
        );
        o.insert(
            "blog_url".into(),
            ro("WordPress Address (URL)", "option", json!("siteurl")),
        );
        o.insert(
            "home_url".into(),
            ro("Site Address (URL)", "option", json!("home")),
        );
        o.insert(
            "login_url".into(),
            ro(
                "Login Address (URL)",
                "value",
                json!(rf_core::links::wp_login_url(ctx, "", false)),
            ),
        );
        o.insert(
            "admin_url".into(),
            ro(
                "The URL to the admin area",
                "value",
                json!(rf_core::links::admin_url(ctx, "")),
            ),
        );
        o.insert(
            "image_default_link_type".into(),
            ro(
                "Image default link type",
                "option",
                json!("image_default_link_type"),
            ),
        );
        o.insert(
            "image_default_size".into(),
            ro("Image default size", "option", json!("image_default_size")),
        );
        o.insert(
            "image_default_align".into(),
            ro(
                "Image default align",
                "option",
                json!("image_default_align"),
            ),
        );
        o.insert(
            "template".into(),
            ro("Template", "option", json!("template")),
        );
        o.insert(
            "stylesheet".into(),
            ro("Stylesheet", "option", json!("stylesheet")),
        );
        o.insert(
            "post_thumbnail".into(),
            ro(
                "Post Thumbnail",
                "value",
                json!(crate::bridges::current_theme_supports(
                    ctx,
                    "post-thumbnails"
                )),
            ),
        );
        o.insert("time_zone".into(), rw("Time Zone", "gmt_offset"));
        o.insert("blog_title".into(), rw("Site Title", "blogname"));
        o.insert("blog_tagline".into(), rw("Site Tagline", "blogdescription"));
        o.insert("date_format".into(), rw("Date Format", "date_format"));
        o.insert("time_format".into(), rw("Time Format", "time_format"));
        o.insert(
            "users_can_register".into(),
            rw("Allow new users to sign up", "users_can_register"),
        );
        o.insert(
            "thumbnail_size_w".into(),
            rw("Thumbnail Width", "thumbnail_size_w"),
        );
        o.insert(
            "thumbnail_size_h".into(),
            rw("Thumbnail Height", "thumbnail_size_h"),
        );
        o.insert(
            "thumbnail_crop".into(),
            rw("Crop thumbnail to exact dimensions", "thumbnail_crop"),
        );
        o.insert(
            "medium_size_w".into(),
            rw("Medium size image width", "medium_size_w"),
        );
        o.insert(
            "medium_size_h".into(),
            rw("Medium size image height", "medium_size_h"),
        );
        o.insert(
            "medium_large_size_w".into(),
            rw("Medium-Large size image width", "medium_large_size_w"),
        );
        o.insert(
            "medium_large_size_h".into(),
            rw("Medium-Large size image height", "medium_large_size_h"),
        );
        o.insert(
            "large_size_w".into(),
            rw("Large size image width", "large_size_w"),
        );
        o.insert(
            "large_size_h".into(),
            rw("Large size image height", "large_size_h"),
        );
        o.insert(
            "default_comment_status".into(),
            rw(
                "Allow people to submit comments on new posts.",
                "default_comment_status",
            ),
        );
        o.insert(
            "default_ping_status".into(),
            rw("Allow link notifications from other blogs (pingbacks and trackbacks) on new posts.", "default_ping_status"),
        );
        self.blog_options = apply_filters(ctx, "xmlrpc_blog_options", Value::Object(o), &[]);
    }

    // -----------------------------------------------------------------------------------
    // Authentication
    // -----------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::login( $username, $password )` with the values as the client sent
    /// them: PHP passes them through `escape()` first, so they reach `wp_authenticate()`
    /// slashed (a password containing a quote or backslash fails over XML-RPC in WordPress
    /// too). Returns the user, or `None` with `$this->error` set.
    pub fn login(
        &mut self,
        ctx: &Ctx,
        username: &Value,
        password: &Value,
    ) -> RfResult<Option<User>> {
        self.login_slashed(
            ctx,
            &php::wp_slash_value(username),
            &php::wp_slash_value(password),
        )
    }

    /// `login()` with already slashed credentials.
    pub fn login_slashed(
        &mut self,
        ctx: &Ctx,
        username: &Value,
        password: &Value,
    ) -> RfResult<Option<User>> {
        if !self.is_enabled {
            self.error = ixr_error(405, &t(ctx, "XML-RPC services are disabled on this site."));
            return Ok(None);
        }
        let user = if self.auth_failed {
            Err(rf_core::WpError::new("login_prevented", ""))
        } else if php::is_array(password) || php::is_marker(password) && !php::is_string(password)
        {
            // `wp_authenticate()`: `trim( $password )` on an array / object.
            let ty = php::class_of(password).unwrap_or("array");
            return Err(php_fatal_error(
                ctx,
                &format!(
                    "Uncaught TypeError: trim(): Argument #1 ($string) must be of type string, {ty} given"
                ),
            ));
        } else {
            rf_auth::wp_authenticate(ctx, &php::to_str(username), &php::to_str(password))
        };
        match user {
            Err(e) => {
                self.error = ixr_error(403, &t(ctx, "Incorrect username or password."));
                self.auth_failed = true;
                let ev = crate::compat::wp_error_value(&e);
                self.error = apply_filters(ctx, "xmlrpc_login_error", self.error.clone(), &[ev]);
                Ok(None)
            }
            Ok(u) => Ok(Some(rf_models::users::wp_set_current_user(ctx, u.id))),
        }
    }

    /// `wp_xmlrpc_server::login_pass_ok()`.
    pub fn login_pass_ok(
        &mut self,
        ctx: &Ctx,
        username: &Value,
        password: &Value,
    ) -> RfResult<bool> {
        Ok(self.login(ctx, username, password)?.is_some())
    }

    /// `wp_xmlrpc_server::minimum_args( $args, $count )`.
    pub fn minimum_args(&mut self, ctx: &Ctx, args: &Value, count: usize) -> bool {
        if !php::is_array(args) || php::count(args) < count {
            self.error = ixr_error(
                400,
                &t(ctx, "Insufficient arguments passed to this XML-RPC method."),
            );
            return false;
        }
        true
    }

    // -----------------------------------------------------------------------------------
    // Custom fields
    // -----------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::get_custom_fields( $post_id )`.
    pub fn get_custom_fields(&self, ctx: &Ctx, post_id: u64) -> RfResult<Value> {
        let mut out = Vec::new();
        for meta in crate::compat::has_meta(ctx, post_id)? {
            if !rf_models::capabilities::current_user_can(
                ctx,
                "edit_post_meta",
                &[json!(post_id), json!(meta.meta_key)],
            ) {
                continue;
            }
            out.push(json!({"id": meta.meta_id, "key": meta.meta_key, "value": meta.meta_value}));
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::set_custom_fields( $post_id, $fields )` (unslashed input).
    pub fn set_custom_fields(&self, ctx: &Ctx, post_id: u64, fields: &Value) -> RfResult<()> {
        use rf_models::capabilities::current_user_can;
        for meta in php_array_cast(ctx, fields)? {
            php_isset_offset(ctx, &meta)?;
            if php::isset(&meta, "id") {
                let id = php::int_cast(&php::index(&meta, "id"));
                let pmeta = if id > 0 {
                    rf_models::meta::get_metadata_by_mid(ctx, "post", id as u64)?
                } else {
                    None
                };
                let Some(pmeta) = pmeta else { continue };
                if pmeta.object_id != post_id {
                    continue;
                }
                if php::isset(&meta, "key") {
                    let key = php::to_str(&php::index(&meta, "key"));
                    if key != pmeta.meta_key {
                        continue;
                    }
                    let value = php::index(&meta, "value");
                    if current_user_can(ctx, "edit_post_meta", &[json!(post_id), json!(key)]) {
                        rf_models::meta::update_metadata_by_mid(
                            ctx, "post", id as u64, value, None,
                        )?;
                    }
                } else if current_user_can(
                    ctx,
                    "delete_post_meta",
                    &[json!(post_id), json!(pmeta.meta_key)],
                ) {
                    rf_models::meta::delete_metadata_by_mid(ctx, "post", id as u64)?;
                }
            } else {
                php_read_offset(ctx, &meta)?;
                let key = php::to_str(&php::index(&meta, "key"));
                if current_user_can(ctx, "add_post_meta", &[json!(post_id), json!(key)]) {
                    rf_models::meta::add_post_meta(
                        ctx,
                        post_id,
                        &key,
                        php::index(&meta, "value"),
                        false,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// `wp_xmlrpc_server::get_term_custom_fields( $term_id )`.
    pub fn get_term_custom_fields(&self, ctx: &Ctx, term_id: u64) -> RfResult<Value> {
        let mut out = Vec::new();
        for meta in rf_models::terms::has_term_meta(ctx, term_id)? {
            if !rf_models::capabilities::current_user_can(ctx, "edit_term_meta", &[json!(term_id)])
            {
                continue;
            }
            out.push(json!({"id": php::index(&meta, "meta_id"), "key": php::index(&meta, "meta_key"), "value": php::index(&meta, "meta_value")}));
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::set_term_custom_fields( $term_id, $fields )` (unslashed input).
    pub fn set_term_custom_fields(&self, ctx: &Ctx, term_id: u64, fields: &Value) -> RfResult<()> {
        use rf_models::capabilities::current_user_can;
        for meta in php_array_cast(ctx, fields)? {
            php_isset_offset(ctx, &meta)?;
            if php::isset(&meta, "id") {
                let id = php::int_cast(&php::index(&meta, "id"));
                let pmeta = if id > 0 {
                    rf_models::meta::get_metadata_by_mid(ctx, "term", id as u64)?
                } else {
                    None
                };
                if php::isset(&meta, "key") {
                    let key = php::to_str(&php::index(&meta, "key"));
                    if pmeta.as_ref().map(|m| m.meta_key.as_str()) != Some(key.as_str()) {
                        continue;
                    }
                    if current_user_can(ctx, "edit_term_meta", &[json!(term_id)]) {
                        rf_models::meta::update_metadata_by_mid(
                            ctx,
                            "term",
                            id as u64,
                            php::index(&meta, "value"),
                            None,
                        )?;
                    }
                } else if current_user_can(ctx, "delete_term_meta", &[json!(term_id)]) {
                    rf_models::meta::delete_metadata_by_mid(ctx, "term", id as u64)?;
                }
            } else if current_user_can(ctx, "add_term_meta", &[json!(term_id)]) {
                php_read_offset(ctx, &meta)?;
                let key = php::to_str(&php::index(&meta, "key"));
                let _ = rf_models::terms::add_term_meta(
                    ctx,
                    term_id,
                    &key,
                    php::index(&meta, "value"),
                    false,
                )?;
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------------
    // Dates
    // -----------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::_convert_date( $date )`.
    pub fn convert_date(ctx: &Ctx, date: &str) -> Value {
        if date == "0000-00-00 00:00:00" {
            return IxrDate::new("00000000T00:00:00Z").to_value();
        }
        IxrDate::new(&rf_l10n::mysql2date(ctx, "Ymd\\TH:i:s", date, false).unwrap_or_default())
            .to_value()
    }

    /// `wp_xmlrpc_server::_convert_date_gmt( $date_gmt, $date )`.
    pub fn convert_date_gmt(ctx: &Ctx, date_gmt: &str, date: &str) -> Value {
        if date != "0000-00-00 00:00:00" && date_gmt == "0000-00-00 00:00:00" {
            let local = rf_l10n::mysql2date(ctx, "Y-m-d H:i:s", date, false).unwrap_or_default();
            return IxrDate::new(&rf_l10n::get_gmt_from_date(ctx, &local, "Ymd\\TH:i:s"))
                .to_value();
        }
        Self::convert_date(ctx, date_gmt)
    }

    // -----------------------------------------------------------------------------------
    // IXR_Server
    // -----------------------------------------------------------------------------------

    /// `IXR_Server::setCallbacks()` on `$this->methods`.
    fn set_callbacks(&mut self) {
        self.callbacks = self.methods.clone();
        self.callbacks.insert(
            "system.getCapabilities".into(),
            json!("this:getCapabilities"),
        );
        self.callbacks
            .insert("system.listMethods".into(), json!("this:listMethods"));
        self.callbacks
            .insert("system.multicall".into(), json!("this:multiCall"));
    }

    /// `IXR_Server::hasMethod()`.
    pub fn has_method(&self, method: &str) -> bool {
        self.callbacks.contains_key(method)
    }

    /// `IXR_Server::call( $methodname, $args )`.
    pub fn call(&mut self, ctx: &Ctx, methodname: &str, args: Value) -> MethodResult {
        let Some(method) = self.callbacks.get(methodname).cloned() else {
            return Ok(ixr_error(
                -32601,
                &format!("server error. requested method {methodname} does not exist."),
            ));
        };
        if !php::is_array(&args) {
            // `count( $args )` on a non-countable (only reachable through system.multicall).
            let ty = php::type_name(&args);
            return Err(php_fatal_error(
                ctx,
                &format!(
                    "Uncaught TypeError: count(): Argument #1 ($value) must be of type Countable|array, {ty} given"
                ),
            ));
        }
        let args = if php::count(&args) == 1 {
            php::index(&args, "0")
        } else {
            args
        };
        if let Value::String(m) = &method
            && let Some(name) = m.strip_prefix("this:")
        {
            if let Some(class) = php::class_of(&args)
                && INDEXES_ARGS_FIRST.contains(&name)
            {
                // `$args[0]` on the single `IXR_Date` parameter.
                return Err(php_fatal_error(
                    ctx,
                    &format!("Uncaught Error: Cannot use object of type {class} as array"),
                ));
            }
            return match self.dispatch(ctx, name, args) {
                Some(r) => r,
                None => Ok(ixr_error(
                    -32601,
                    &format!("server error. requested class method \"{name}\" does not exist."),
                )),
            };
        }
        if let Value::Array(a) = &method {
            let mname = a.get(1).map(php::to_str).unwrap_or_default();
            return match ctx
                .reg::<XmlrpcFunctions>()
                .and_then(|f| f.functions.get(&mname))
                .cloned()
            {
                Some(cb) => cb(ctx, self, args),
                None => Ok(ixr_error(
                    -32601,
                    &format!("server error. requested object method \"{mname}\" does not exist."),
                )),
            };
        }
        let fname = php::to_str(&method);
        match ctx
            .reg::<XmlrpcFunctions>()
            .and_then(|f| f.functions.get(&fname))
            .cloned()
        {
            Some(cb) => cb(ctx, self, args),
            None => Ok(ixr_error(
                -32601,
                &format!("server error. requested function \"{fname}\" does not exist."),
            )),
        }
    }

    /// `IXR_Server::multiCall( $methodcalls )`. A call that PHP 8 cannot even index (a
    /// string, an `IXR_Date` / `IXR_Base64` object) is a fatal `TypeError` / `Error` there
    /// ([`php_fatal_error`]); other scalars index to `null`.
    pub fn multi_call(&mut self, ctx: &Ctx, methodcalls: &Value) -> MethodResult {
        let mut ret = Vec::new();
        for call in php::values(methodcalls) {
            if php::is_string(&call) {
                return Err(php_fatal_error(
                    ctx,
                    "Uncaught TypeError: Cannot access offset of type string on string",
                ));
            }
            if let Some(class) = php::class_of(&call) {
                return Err(php_fatal_error(
                    ctx,
                    &format!("Uncaught Error: Cannot use object of type {class} as array"),
                ));
            }
            let method = php::to_str(&php::index(&call, "methodName"));
            let params = php::index(&call, "params");
            let result = if method == "system.multicall" {
                ixr_error(-32600, "Recursive calls to system.multicall are forbidden")
            } else {
                self.call(ctx, &method, params)?
            };
            if is_ixr_error(&result) {
                ret.push(json!({"faultCode": result.get("code").cloned().unwrap_or(Value::Null), "faultString": result.get("message").cloned().unwrap_or(Value::Null)}));
            } else {
                ret.push(Value::Array(vec![result]));
            }
        }
        Ok(Value::Array(ret))
    }

    /// `IXR_Server::listMethods()`.
    pub fn list_methods(&self) -> Value {
        Value::Array(
            self.callbacks
                .keys()
                .rev()
                .map(|k| Value::from(k.as_str()))
                .collect(),
        )
    }

    /// `wp_xmlrpc_server::error( $error )` → `output( $error->getXml() )` (with the HTTP
    /// status when XML-RPC is disabled).
    pub fn error_response(&self, ctx: &Ctx, error: &IxrError) -> Response {
        let mut r = self.output(ctx, &error.get_xml());
        if !self.is_enabled
            && error.code > 0
            && error.code < 1000
            && !rf_core::http::status_desc(error.code as u16).is_empty()
        {
            r.status = error.code as u16;
        }
        r
    }

    /// `IXR_Server::output( $xml )`.
    pub fn output(&self, ctx: &Ctx, xml: &str) -> Response {
        let charset = rf_core::options::get_option_str(ctx, "blog_charset");
        let body = output_document(&charset, xml);
        let mut r = Response::text(
            body,
            if charset.is_empty() {
                "text/xml".to_string()
            } else {
                format!("text/xml; charset={charset}")
            }
            .as_str(),
        );
        r.set_header("Connection", "close");
        let date = chrono::DateTime::from_timestamp(ctx.time(), 0)
            .unwrap_or_default()
            .format("%a, %d %b %Y %H:%M:%S +0000")
            .to_string();
        r.set_header("Date", &date);
        r
    }

    /// `wp_xmlrpc_server::serve_request()` for a POST body: `IXR_Server::serve( $data )`.
    pub fn serve(&mut self, ctx: &Ctx, data: &[u8]) -> RfResult<Response> {
        self.set_callbacks();
        let Some(msg) = IxrMessage::parse(Some(ctx), data) else {
            return Ok(
                self.error_response(ctx, &IxrError::new(-32700, "parse error. not well formed"))
            );
        };
        if msg.message_type != "methodCall" {
            return Ok(self.error_response(
                ctx,
                &IxrError::new(-32600, "server error. invalid xml-rpc. not conforming to spec. Request must be a methodCall"),
            ));
        }
        let name = msg.method_name.clone();
        let params = Value::Array(msg.params.clone());
        self.message = Some(msg);
        let result = self.call(ctx, &name, params)?;
        if let Some(e) = IxrError::from_value(&result).filter(|_| is_ixr_error(&result)) {
            return Ok(self.error_response(ctx, &e));
        }
        let xml = method_response_xml(&value_xml(&result));
        Ok(self.output(ctx, &xml))
    }

    // -----------------------------------------------------------------------------------
    // Dispatch
    // -----------------------------------------------------------------------------------

    /// `$this->$method( $args )` for a `this:` callback. `None` when the class has no such
    /// method (PHP method names are case-insensitive).
    pub fn dispatch(&mut self, ctx: &Ctx, name: &str, args: Value) -> Option<MethodResult> {
        let r = match name.to_ascii_lowercase().as_str() {
            // IXR_Server
            "getcapabilities" => Ok(self.capabilities.clone()),
            "listmethods" => Ok(self.list_methods()),
            "multicall" => self.multi_call(ctx, &args),
            // demo
            "sayhello" => Ok(json!("Hello!")),
            "addtwonumbers" => Ok(self.add_two_numbers(ctx, &args)),
            // wp.*
            "wp_getusersblogs" => self.wp_get_users_blogs(ctx, args),
            "wp_newpost" => self.wp_new_post(ctx, args),
            "wp_editpost" => self.wp_edit_post(ctx, args),
            "wp_deletepost" => self.wp_delete_post(ctx, args),
            "wp_getpost" => self.wp_get_post(ctx, args),
            "wp_getposts" => self.wp_get_posts(ctx, args),
            "wp_newterm" => self.wp_new_term(ctx, args),
            "wp_editterm" => self.wp_edit_term(ctx, args),
            "wp_deleteterm" => self.wp_delete_term(ctx, args),
            "wp_getterm" => self.wp_get_term(ctx, args),
            "wp_getterms" => self.wp_get_terms(ctx, args),
            "wp_gettaxonomy" => self.wp_get_taxonomy(ctx, args),
            "wp_gettaxonomies" => self.wp_get_taxonomies(ctx, args),
            "wp_getuser" => self.wp_get_user(ctx, args),
            "wp_getusers" => self.wp_get_users(ctx, args),
            "wp_getprofile" => self.wp_get_profile(ctx, args),
            "wp_editprofile" => self.wp_edit_profile(ctx, args),
            "wp_getpage" => self.wp_get_page(ctx, args),
            "wp_getpages" => self.wp_get_pages(ctx, args),
            "wp_newpage" => self.wp_new_page(ctx, args),
            "wp_deletepage" => self.wp_delete_page(ctx, args),
            "wp_editpage" => self.wp_edit_page(ctx, args),
            "wp_getpagelist" => self.wp_get_page_list(ctx, args),
            "wp_getauthors" => self.wp_get_authors(ctx, args),
            "wp_gettags" => self.wp_get_tags(ctx, args),
            "wp_newcategory" => self.wp_new_category(ctx, args),
            "wp_deletecategory" => self.wp_delete_category(ctx, args),
            "wp_suggestcategories" => self.wp_suggest_categories(ctx, args),
            "wp_getcomment" => self.wp_get_comment(ctx, args),
            "wp_getcomments" => self.wp_get_comments(ctx, args),
            "wp_deletecomment" => self.wp_delete_comment(ctx, args),
            "wp_editcomment" => self.wp_edit_comment(ctx, args),
            "wp_newcomment" => self.wp_new_comment(ctx, args),
            "wp_getcommentstatuslist" => self.wp_get_comment_status_list(ctx, args),
            "wp_getcommentcount" => self.wp_get_comment_count(ctx, args),
            "wp_getpoststatuslist" => self.wp_get_post_status_list(ctx, args),
            "wp_getpagestatuslist" => self.wp_get_page_status_list(ctx, args),
            "wp_getpagetemplates" => self.wp_get_page_templates(ctx, args),
            "wp_getoptions" => self.wp_get_options(ctx, args),
            "_getoptions" => self.get_options(ctx, &args),
            "wp_setoptions" => self.wp_set_options(ctx, args),
            "wp_getmediaitem" => self.wp_get_media_item(ctx, args),
            "wp_getmedialibrary" => self.wp_get_media_library(ctx, args),
            "wp_getpostformats" => self.wp_get_post_formats(ctx, args),
            "wp_getposttype" => self.wp_get_post_type(ctx, args),
            "wp_getposttypes" => self.wp_get_post_types(ctx, args),
            "wp_getrevisions" => self.wp_get_revisions(ctx, args),
            "wp_restorerevision" => self.wp_restore_revision(ctx, args),
            // blogger.*
            "blogger_getusersblogs" => self.blogger_get_users_blogs(ctx, args),
            "blogger_getuserinfo" => self.blogger_get_user_info(ctx, args),
            "blogger_getpost" => self.blogger_get_post(ctx, args),
            "blogger_getrecentposts" => self.blogger_get_recent_posts(ctx, args),
            "blogger_gettemplate" | "blogger_settemplate" => Ok(ixr_error(
                403,
                &t(ctx, "Sorry, this method is not supported."),
            )),
            "blogger_newpost" => self.blogger_new_post(ctx, args),
            "blogger_editpost" => self.blogger_edit_post(ctx, args),
            "blogger_deletepost" => self.blogger_delete_post(ctx, args),
            // metaWeblog.*
            "mw_newpost" => self.mw_new_post(ctx, args),
            "mw_editpost" => self.mw_edit_post(ctx, args),
            "mw_getpost" => self.mw_get_post(ctx, args),
            "mw_getrecentposts" => self.mw_get_recent_posts(ctx, args),
            "mw_getcategories" => self.mw_get_categories(ctx, args),
            "mw_newmediaobject" => self.mw_new_media_object(ctx, args),
            // mt.*
            "mt_getrecentposttitles" => self.mt_get_recent_post_titles(ctx, args),
            "mt_getcategorylist" => self.mt_get_category_list(ctx, args),
            "mt_getpostcategories" => self.mt_get_post_categories(ctx, args),
            "mt_setpostcategories" => self.mt_set_post_categories(ctx, args),
            "mt_supportedmethods" => Ok(self.mt_supported_methods(ctx)),
            "mt_supportedtextfilters" => Ok(self.mt_supported_text_filters(ctx)),
            "mt_gettrackbackpings" => self.mt_get_trackback_pings(ctx, args),
            "mt_publishpost" => self.mt_publish_post(ctx, args),
            // pingback.*
            "pingback_ping" => self.pingback_ping(ctx, args),
            "pingback_extensions_getpingbacks" => self.pingback_extensions_get_pingbacks(ctx, args),
            _ => return None,
        };
        Some(r)
    }

    /// `wp_xmlrpc_server::addTwoNumbers( $args )`.
    pub fn add_two_numbers(&mut self, ctx: &Ctx, args: &Value) -> Value {
        let ok = php::is_array(args)
            && php::count(args) == 2
            && php::is_int(&php::at(args, 0))
            && php::is_int(&php::at(args, 1));
        if !ok {
            self.error = ixr_error(
                400,
                &t(
                    ctx,
                    "Invalid arguments passed to this XML-RPC method. Requires two integers.",
                ),
            );
            return self.error.clone();
        }
        let a = php::int_cast(&php::at(args, 0));
        let b = php::int_cast(&php::at(args, 1));
        match a.checked_add(b) {
            Some(s) => json!(s),
            None => json!(a as f64 + b as f64),
        }
    }

    /// `wp_xmlrpc_server::pingback_error( $code, $message )`.
    pub fn pingback_error(&self, ctx: &Ctx, code: i64, message: &str) -> Value {
        apply_filters(ctx, "xmlrpc_pingback_error", ixr_error(code, message), &[])
    }
}

/// Shorthand: `$args[$i]`.
pub(crate) fn arg(args: &Value, i: usize) -> Value {
    php::at(args, i)
}

/// Shorthand: `(string) $v`.
pub(crate) fn s(v: &Value) -> String {
    php::to_str(v)
}

/// `in_array( $needle, (array) $fields, true )` for string field lists.
pub(crate) fn has_field(fields: &Value, name: &str) -> bool {
    php::values(fields)
        .iter()
        .any(|f| matches!(f, Value::String(x) if x == name))
}

/// Login helper: `$user = $this->login( $u, $p ); if ( ! $user ) return $this->error;`.
macro_rules! login_or_return {
    ($self:ident, $ctx:ident, $u:expr, $p:expr) => {
        match $self.login($ctx, &$u, &$p)? {
            Some(u) => u,
            None => return Ok($self.error.clone()),
        }
    };
}
pub(crate) use login_or_return;

/// `if ( ! $this->minimum_args( $args, $n ) ) return $this->error;`.
macro_rules! min_args_or_return {
    ($self:ident, $ctx:ident, $args:expr, $n:expr) => {
        if !$self.minimum_args($ctx, &$args, $n) {
            return Ok($self.error.clone());
        }
    };
}
pub(crate) use min_args_or_return;
