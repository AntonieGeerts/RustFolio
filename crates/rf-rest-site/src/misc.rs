//! The smaller controllers: pattern directory, block directory, URL details, navigation
//! fallback, edit-site export, and the routes of icons, icon collections, view config and
//! abilities (the handlers live in their modules).
//!
//! Route definitions (endpoint args and schemas) come from `schemas/misc_routes.json`, a
//! snapshot of PHP's REST index for these routes; descriptions go through `__()`.

use crate::base::*;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfError, RfResult, Value, json};
use rf_models::Post;
use rf_rest::controller::RestController;
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{RestEndpoint, RouteArgs};
use std::sync::Arc;

type Cb = fn(&Ctx, &RestRequest) -> RfResult<RestResponse>;
type Perm = fn(&Ctx, &RestRequest) -> RfResult<bool>;

fn routes(ctx: &Ctx) -> Value {
    jschema(ctx, include_str!("schemas/misc_routes.json"))
}

/// The item schema of the route `path` in PHP's index.
pub(crate) fn route_schema(ctx: &Ctx, path: &str) -> Value {
    routes(ctx)[path]["schema"].clone()
}

/// Register `path` as PHP's index describes it, with one callback / permission pair per
/// endpoint.
fn register(ctx: &Ctx, defs: &Value, path: &str, handlers: &[(Cb, Perm)]) {
    let def = &defs[path];
    let ns = to_php_string(&def["namespace"]);
    let mut eps = Vec::new();
    for (i, e) in def["endpoints"].as_array().cloned().unwrap_or_default().into_iter().enumerate() {
        let (cb, perm) = handlers[i.min(handlers.len() - 1)];
        let methods: Vec<String> = e["methods"].as_array().map(|m| m.iter().map(to_php_string).collect()).unwrap_or_default();
        let mut ep = RestEndpoint::new(&methods.join(", ")).callback(cb).permission(perm);
        if let Value::Object(a) = &e["args"] {
            let mut a = a.clone();
            if def["class"] == json!("WP_REST_Abilities_V1_List_Controller") {
                // The index omits the args' callbacks.
                for k in ["category", "namespace"] {
                    if let Some(Value::Object(x)) = a.get_mut(k) {
                        x.insert("sanitize_callback".into(), json!("sanitize_key"));
                        x.insert("validate_callback".into(), json!("rest_validate_request_arg"));
                    }
                }
            }
            let mut a = args(Value::Object(a));
            if def["class"] == json!("WP_REST_Abilities_V1_Run_Controller")
                && let Some(x) = a.shift_remove("input")
            {
                a.insert("input".into(), x.sanitize_with(crate::abilities::sanitize_input_for_ability));
            }
            if def["class"] == json!("WP_REST_URL_Details_Controller")
                && let Some(x) = a.shift_remove("url")
            {
                let x = x
                    .validate_with(|ctx: &Ctx, v: &Value, _: &RestRequest, _: &str| Ok(json!(rf_core::http_api::wp_http_validate_url(ctx, &to_php_string(v)).is_some())))
                    .sanitize_with(|ctx: &Ctx, v: &Value, _: &RestRequest, _: &str| Ok(json!(rf_formatting::escape::sanitize_url(ctx, &to_php_string(v), None))));
                a.insert("url".into(), x);
            }
            ep = ep.args(a);
        }
        if let Some(b) = e.get("allow_batch") {
            ep = ep.allow_batch(b.clone());
        }
        eps.push(ep);
    }
    let mut ra = RouteArgs::new(eps);
    if let Some(s) = def.get("schema").cloned() {
        ra = ra.schema_rc(std::rc::Rc::new(move |_: &Ctx| s.clone()));
    }
    let rel = path.strip_prefix(&format!("/{ns}")).unwrap_or(path);
    route(ctx, &ns, rel, ra);
}

fn edit_posts_or_any(ctx: &Ctx, code: &str, msg: &str) -> RfResult<bool> {
    if can(ctx, "edit_posts") || can_edit_any_rest_post_type(ctx) {
        return Ok(true);
    }
    err(code, t(ctx, msg), auth_code(ctx))
}

// --- pattern directory -----------------------------------------------------------------

fn pattern_directory_permissions(ctx: &Ctx, _: &RestRequest) -> RfResult<bool> {
    edit_posts_or_any(ctx, "rest_pattern_directory_cannot_view", "Sorry, you are not allowed to browse the local block pattern directory.")
}

/// `WP_REST_Pattern_Directory_Controller::get_items()`. Remote results are cached in the
/// same site transient as PHP; without network access the request error is returned.
fn pattern_directory_items(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let mut q = Map::new();
    for (k, v) in request.get_params(ctx) {
        if ["offset", "order", "orderby", "page", "per_page", "search", "slug"].contains(&k.as_str()) {
            q.insert(k, v);
        }
    }
    q.insert("locale".into(), json!(rf_l10n::get_user_locale(ctx, 0)));
    q.insert("wp-version".into(), json!(crate::wporg::wp_version()));
    q.insert("pattern-categories".into(), if request.isset("category") { request.get_param("category") } else { json!(false) });
    q.insert("pattern-keywords".into(), if request.isset("keyword") { request.get_param("keyword") } else { json!(false) });
    q.retain(|_, v| truthy(v));
    let mut key_args = q.clone();
    if let Some(slug) = key_args.get("slug").cloned() {
        let mut list: Vec<Value> = rf_rest::util::wp_parse_list(&slug).into_iter().collect();
        if list.is_empty() {
            key_args.shift_remove("slug");
        } else {
            list.sort_by_key(to_php_string);
            key_args.insert("slug".into(), Value::Array(list));
        }
    }
    let key = format!("wp_remote_block_patterns_{:x}", md5::compute(rf_core::php::serialize(&Value::Object(key_args))));
    let mut raw = rf_core::options::get_site_transient(ctx, &key);
    if !truthy(&raw) {
        let url = rf_rest::util::add_query_args(&q, "https://api.wordpress.org/patterns/1.0/");
        let mut ttl = 5;
        raw = match rf_core::http_api::wp_remote_get(ctx, &url, Default::default()) {
            Err(e) => json!({"__wp_error": e.get_error_code(), "message": e.get_error_message()}),
            Ok(r) => match serde_json::from_slice::<Value>(&r.body) {
                Ok(Value::Array(a)) => {
                    ttl = 3600;
                    Value::Array(a)
                }
                _ => json!({"__wp_error": "pattern_api_failed", "message": t(ctx, "An unexpected error occurred. Something may be wrong with WordPress.org or this server&#8217;s configuration. If you continue to have problems, please try the <a href=\"%s\">support forums</a>.").replacen("%s", &t(ctx, "https://wordpress.org/support/forums/"), 1)}),
            },
        };
        rf_core::options::set_site_transient(ctx, &key, raw.clone(), ttl)?;
    }
    if let Some(code) = raw.get("__wp_error") {
        return err(&to_php_string(code), to_php_string(&raw["message"]), 500);
    }
    if request.is_method("HEAD") {
        return Ok(RestResponse::new(json!([])));
    }
    let mut out = Vec::new();
    for p in raw.as_array().cloned().unwrap_or_default() {
        let item = json!({
            "id": rf_rest::util::absint(&p["id"]),
            "title": html_decode(&p.pointer("/title/rendered").cloned().unwrap_or_default()),
            "content": p.pointer("/pattern_content").cloned().unwrap_or(json!("")),
            "categories": p.pointer("/meta/wpop_category_slugs").or(p.get("category_slugs")).cloned().unwrap_or(json!([])),
            "keywords": p.pointer("/meta/wpop_keywords").or(p.get("keyword_slugs")).cloned().unwrap_or(json!([])),
            "description": p.pointer("/meta/wpop_description").cloned().unwrap_or(json!("")),
            "viewport_width": rf_rest::util::absint(p.pointer("/meta/wpop_viewport_width").unwrap_or(&Value::Null)),
            "block_types": p.pointer("/meta/wpop_block_types").cloned().unwrap_or(json!([]))
        });
        out.push(item);
    }
    Ok(RestResponse::new(Value::Array(out)))
}

fn html_decode(v: &Value) -> Value {
    json!(rf_formatting::entities::html_entity_decode(&to_php_string(v)))
}

// --- block directory -------------------------------------------------------------------

fn block_directory_permissions(ctx: &Ctx, _: &RestRequest) -> RfResult<bool> {
    if !can(ctx, "install_plugins") || !can(ctx, "activate_plugins") {
        return err("rest_block_directory_cannot_view", t(ctx, "Sorry, you are not allowed to browse the block directory."), auth_code(ctx));
    }
    Ok(true)
}

/// `WP_REST_Block_Directory_Controller::get_items()`.
fn block_directory_items(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let a = obj(json!({"block": request.get_param("term"), "per_page": request.get_param("per_page"), "page": request.get_param("page")}));
    match crate::wporg::plugins_api(ctx, "query_plugins", a) {
        Err(mut e) => {
            e.add_data(json!({"status": 500}), None);
            wp_err(e)
        }
        Ok(r) => {
            let plugins: Vec<Value> = r["plugins"].as_array().cloned().unwrap_or_default().into_iter().filter(|p| truthy(&p["blocks"])).collect();
            Ok(RestResponse::new(Value::Array(plugins)))
        }
    }
}

// --- URL details -----------------------------------------------------------------------

fn url_details_permissions(ctx: &Ctx, _: &RestRequest) -> RfResult<bool> {
    edit_posts_or_any(ctx, "rest_cannot_view_url_details", "Sorry, you are not allowed to process remote URLs.")
}

fn first_capture(re: &str, s: &str, group: usize) -> Option<String> {
    regex::Regex::new(re).ok()?.captures(s)?.get(group).map(|m| m.as_str().to_string())
}

fn make_absolute(url: &str, base: &str) -> String {
    if url.contains("://") || url.starts_with("data:") {
        return url.to_string();
    }
    if let Some(rest) = url.strip_prefix("//") {
        let scheme = base.split("://").next().unwrap_or("http");
        return format!("{scheme}://{rest}");
    }
    format!("{}{}", base.trim_end_matches('/'), if url.starts_with('/') { url.to_string() } else { format!("/{url}") })
}

/// `WP_REST_URL_Details_Controller::parse_url_details()`.
fn url_details(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let url = param(request, "url").trim_end_matches(['/', '\\']).to_string();
    if url.is_empty() {
        return err("rest_invalid_url", t(ctx, "Invalid URL"), 404);
    }
    let key = format!("g_url_details_response_{:x}", md5::compute(&url));
    let cached = rf_core::options::get_site_transient(ctx, &key);
    let body = if truthy(&cached) {
        to_php_string(&cached)
    } else {
        let ua = format!("WP-URLDetails/{} (+{})", rf_core::bloginfo::get_bloginfo(ctx, "version", "raw"), rf_core::bloginfo::get_bloginfo(ctx, "url", "raw"));
        let args = rf_core::http_api::HttpArgs { user_agent: Some(ua), ..Default::default() };
        let res = rf_core::http_api::wp_safe_remote_get(ctx, &url, args);
        let Ok(r) = res.as_ref().map_err(|_| ()).and_then(|r| if r.code == 200 { Ok(r) } else { Err(()) }) else {
            return err("no_response", t(ctx, "URL not found. Response returned a non-200 status code for this URL."), 404);
        };
        let body = String::from_utf8_lossy(&r.body[..r.body.len().min(150 * 1024)]).into_owned();
        if body.is_empty() {
            return err("no_content", t(ctx, "Unable to retrieve body from response at this URL."), 404);
        }
        let ttl = rf_rest::util::int(&apply_filters(ctx, "rest_url_details_cache_expiration", json!(3600), &[]));
        rf_core::options::set_site_transient(ctx, &key, json!(body), ttl)?;
        body
    };
    let head = match body.find("<head") {
        None => body.clone(),
        Some(start) => match body.find("</head>").or_else(|| body.find("<body")) {
            None => body.clone(),
            Some(end) => format!("{}</head>", body.get(start..(start + end).min(body.len())).unwrap_or("")),
        },
    };
    let clean = |s: &str| rf_formatting::text::wp_strip_all_tags(&rf_formatting::entities::html_entity_decode(s), false);
    let title = first_capture(r"(?is)<title[^>]*>(.*?)<\s*/\s*title>", &head, 1).map(|s| clean(s.trim())).unwrap_or_default();
    let root = first_capture(r"^([a-zA-Z][a-zA-Z0-9+.-]*://[^/?#]+)", &url, 1).map(|r| format!("{r}/"));
    let icon = first_capture(r#"(?is)<link\s[^>]*?rel=["']?\s*(?:icon|shortcut icon|icon shortcut)\s*["']?[^>]*?/?>"#, &head, 0)
        .and_then(|el| first_capture(r#"(?is)href=["']?([^" '>]*)"#, &el, 1))
        .map(|i| i.trim().to_string())
        .filter(|i| !i.is_empty())
        .map(|i| if i.starts_with("data:") { i } else { root.as_deref().map(|r| make_absolute(&i, r)).unwrap_or(i) })
        .unwrap_or_default();
    let meta = |attr: &str, val: &str| -> String {
        let re = regex::Regex::new(r#"(?is)<meta\s[^>]*?content=["']?([^"'>]*)["']?[^>]*?/?>"#).unwrap();
        let m = regex::Regex::new(&format!(r#"(?is){attr}=["']?\s*{val}\s*["']?(?:\s|/|>)"#)).unwrap();
        re.captures_iter(&head).find(|c| m.is_match(&c[0])).map(|c| c[1].trim().to_string()).unwrap_or_default()
    };
    let description = meta("name", "(?:description|og:description)");
    let image = meta("property", "(?:og:image|og:image:url)");
    let image = if image.is_empty() { image } else { root.as_deref().map(|r| make_absolute(&image, r)).unwrap_or(image) };
    let data = json!({"title": title, "icon": icon, "description": if description.is_empty() { description } else { clean(&description) }, "image": image});
    let response = RestResponse::new(data);
    if !rf_core::hooks::has_filter(ctx, "rest_prepare_url_details") {
        return Ok(response);
    }
    let v = apply_filters(ctx, "rest_prepare_url_details", response.to_value(), &[json!(url), request.summary_value(), json!(body)]);
    Ok(RestResponse::from_value(v))
}

// --- navigation fallback ---------------------------------------------------------------

/// Slot for `WP_Navigation_Fallback::create_classic_menu_fallback()` (the classic menu to
/// block conversion lives in the navigation block crate). Returns the new post ID.
#[derive(Default)]
pub struct NavigationFallbackSlot {
    pub create_classic_menu_fallback: Option<Arc<dyn Fn(&Ctx) -> Option<u64> + Send + Sync>>,
}

/// `WP_Navigation_Fallback::get_fallback()`.
pub fn get_navigation_fallback(ctx: &Ctx) -> RfResult<Option<Post>> {
    let should_create = truthy(&apply_filters(ctx, "wp_navigation_should_create_fallback", json!(true), &[]));
    let q = obj(json!({"post_type": "wp_navigation", "no_found_rows": true, "update_post_meta_cache": false, "update_post_term_cache": false, "order": "DESC", "orderby": "date", "post_status": "publish", "posts_per_page": 1}));
    let recent = rf_rest::controllers::posts_query::query(ctx, &q)?.posts.into_iter().next();
    if recent.is_some() || !should_create {
        return Ok(recent);
    }
    let classic = ctx.reg::<NavigationFallbackSlot>().and_then(|s| s.create_classic_menu_fallback.clone());
    if let Some(id) = classic.and_then(|f| f(ctx)) {
        return rf_models::posts::get_post(ctx, id);
    }
    // create_default_fallback() (then get_most_recently_published_navigation()).
    let default_blocks = if rf_blocks::is_block_type_registered(ctx, "core/page-list") { "<!-- wp:page-list /-->" } else { "" };
    let post = json!({"post_content": default_blocks, "post_title": tx(ctx, "Navigation", "Title of a Navigation menu"), "post_name": "navigation", "post_status": "publish", "post_type": "wp_navigation"});
    match rf_models::posts::insert::wp_insert_post(ctx, &post, true)? {
        Ok(id) if id > 0 => rf_models::posts::get_post(ctx, id),
        _ => Ok(None),
    }
}

fn navigation_fallback_permissions(ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
    let pto = rf_models::post_types::get_post_type_object(ctx, "wp_navigation");
    let cap = |c: &str| pto.map(|p| p.cap_of(c).to_string()).unwrap_or_else(|| c.to_string());
    if !can(ctx, &cap("create_posts")) || !can(ctx, "edit_theme_options") || !can(ctx, "edit_posts") {
        return err("rest_cannot_create", t(ctx, "Sorry, you are not allowed to create Navigation Menus as this user."), auth_code(ctx));
    }
    if param(request, "context") == "edit" && !can(ctx, &cap("edit_posts")) {
        return err("rest_forbidden_context", t(ctx, "Sorry, you are not allowed to edit Navigation Menus as this user."), auth_code(ctx));
    }
    Ok(true)
}

fn navigation_fallback(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let Some(post) = get_navigation_fallback(ctx)? else {
        return err("no_fallback_menu", t(ctx, "No fallback menu found."), 404);
    };
    let me = NavigationFallbackController::default();
    let fields = me.get_fields_for_response(ctx, request);
    let mut data = Map::new();
    if inc(&fields, "id") {
        data.insert("id".into(), json!(post.id));
    }
    let data = me.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
    let data = me.filter_response_by_context(ctx, data, &context_of(request));
    let mut response = RestResponse::new(data);
    if inc(&fields, "_links") || inc(&fields, "_embedded") {
        let mut links = Map::new();
        links.insert("self".into(), json!({"href": rest_url(ctx, &rf_rest::api::rest_get_route_for_post(ctx, post.id)), "embeddable": true}));
        response.add_links(&links);
    }
    Ok(response)
}

/// `WP_REST_Navigation_Fallback_Controller` (schema and field helpers).
#[derive(Default)]
struct NavigationFallbackController {
    schema: rf_rest::controller::SchemaCache,
}

impl RestController for NavigationFallbackController {
    fn namespace(&self) -> String {
        "wp-block-editor/v1".into()
    }
    fn rest_base(&self) -> String {
        "navigation-fallback".into()
    }
    fn schema_cache(&self) -> &rf_rest::controller::SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        routes(ctx)["/wp-block-editor/v1/navigation-fallback"]["schema"].clone()
    }
}

// --- edit-site export ------------------------------------------------------------------

fn export_permissions(ctx: &Ctx, _: &RestRequest) -> RfResult<bool> {
    if can(ctx, "export") {
        return Ok(true);
    }
    err("rest_cannot_export_templates", t(ctx, "Sorry, you are not allowed to export templates and template parts."), auth_code(ctx))
}

/// `WP_REST_Edit_Site_Export_Controller::export()`: sends the zip and exits.
fn export(ctx: &Ctx, _: &RestRequest) -> RfResult<RestResponse> {
    let filename = match rf_theme::export::wp_generate_block_templates_export_file(ctx) {
        Ok(f) => f,
        Err(mut e) => {
            e.add_data(json!({"status": 500}), None);
            return wp_err(e);
        }
    };
    let theme = rf_theme::get_stylesheet(ctx);
    let theme = theme.rsplit('/').next().unwrap_or(&theme).to_string();
    let bytes = std::fs::read(&filename).unwrap_or_default();
    let _ = std::fs::remove_file(&filename);
    let mut res = rf_core::http::Response::new(200);
    res.set_header("Content-Type", "application/zip");
    res.set_header("Content-Disposition", &format!("attachment; filename={theme}.zip"));
    res.set_header("Content-Length", &bytes.len().to_string());
    res.body = bytes;
    Err(RfError::Halt(Box::new(res)))
}

// --- icons, icon collections, view config, abilities -----------------------------------

fn icons_permissions(ctx: &Ctx, _: &RestRequest) -> RfResult<bool> {
    edit_posts_or_any(ctx, "rest_cannot_view", "Sorry, you are not allowed to view the registered icons.")
}

fn icon_collections_permissions(ctx: &Ctx, _: &RestRequest) -> RfResult<bool> {
    edit_posts_or_any(ctx, "rest_cannot_view", "Sorry, you are not allowed to view the registered icon collections.")
}

fn read_permissions(ctx: &Ctx, _: &RestRequest) -> RfResult<bool> {
    Ok(can(ctx, "read"))
}

fn view_config_permissions(ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
    let (kind, name) = (param(request, "kind"), param(request, "name"));
    let cap = match kind.as_str() {
        "postType" => rf_models::post_types::get_post_type_object(ctx, &name).filter(|p| p.show_in_rest).map(|p| p.cap_of("edit_posts").to_string()),
        "taxonomy" => rf_models::taxonomies::get_taxonomy(ctx, &name).filter(|t| t.show_in_rest).map(|t| t.cap.get("manage_terms").cloned().unwrap_or_default()),
        "root" => Some("manage_options".to_string()),
        _ => Some("edit_posts".to_string()),
    };
    let Some(cap) = cap else {
        return err("rest_view_config_invalid_entity", t(ctx, "Invalid entity kind or name."), 404);
    };
    if !can(ctx, &cap) {
        return err("rest_cannot_read", t(ctx, "Sorry, you are not allowed to read view config."), auth_code(ctx));
    }
    Ok(true)
}

fn view_config_items(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    crate::view_config::get_items(ctx, request, &routes(ctx)["/wp/v2/view-config"]["schema"])
}

/// Register the routes of the controllers of this module (see `lib.rs` for the bridges).
pub fn register_class(ctx: &Ctx, class: &str) {
    let defs = routes(ctx);
    let paths: Vec<String> = defs.as_object().map(|o| o.iter().filter(|(_, d)| d["class"] == json!(class)).map(|(k, _)| k.clone()).collect()).unwrap_or_default();
    for path in paths {
        let h: (Cb, Perm) = match class {
            "WP_REST_Pattern_Directory_Controller" => (pattern_directory_items, pattern_directory_permissions),
            "WP_REST_Block_Directory_Controller" => (block_directory_items, block_directory_permissions),
            "WP_REST_URL_Details_Controller" => (url_details, url_details_permissions),
            "WP_REST_Navigation_Fallback_Controller" => (navigation_fallback, navigation_fallback_permissions),
            "WP_REST_Edit_Site_Export_Controller" => (export, export_permissions),
            "WP_REST_Icons_Controller" if path.ends_with("/icons") || path.contains("(?P<collection>") => (crate::icons::icons_get_items, icons_permissions),
            "WP_REST_Icons_Controller" => (crate::icons::icons_get_item, icons_permissions),
            "WP_REST_Icon_Collections_Controller" if path.ends_with("/icon-collections") => (crate::icons::icon_collections_get_items, icon_collections_permissions),
            "WP_REST_Icon_Collections_Controller" => (crate::icons::icon_collections_get_item, icon_collections_permissions),
            "WP_REST_View_Config_Controller" => (view_config_items, view_config_permissions),
            "WP_REST_Abilities_V1_Categories_Controller" if path.ends_with("/categories") => (crate::abilities::categories_get_items, read_permissions),
            "WP_REST_Abilities_V1_Categories_Controller" => (crate::abilities::categories_get_item, read_permissions),
            "WP_REST_Abilities_V1_List_Controller" if path.ends_with("/abilities") => (crate::abilities::abilities_get_items, read_permissions),
            "WP_REST_Abilities_V1_List_Controller" => (crate::abilities::abilities_get_item, read_permissions),
            "WP_REST_Abilities_V1_Run_Controller" => (crate::abilities::run_execute, crate::abilities::run_permissions),
            _ => continue,
        };
        register(ctx, &defs, &path, &[h]);
    }
}

/// The bridged classes registered by [`register_class`].
pub const CLASSES: &[&str] = &[
    "WP_REST_Pattern_Directory_Controller",
    "WP_REST_Block_Directory_Controller",
    "WP_REST_URL_Details_Controller",
    "WP_REST_Navigation_Fallback_Controller",
    "WP_REST_Edit_Site_Export_Controller",
    "WP_REST_Icons_Controller",
    "WP_REST_Icon_Collections_Controller",
    "WP_REST_View_Config_Controller",
    "WP_REST_Abilities_V1_Categories_Controller",
    "WP_REST_Abilities_V1_Run_Controller",
    "WP_REST_Abilities_V1_List_Controller",
];
