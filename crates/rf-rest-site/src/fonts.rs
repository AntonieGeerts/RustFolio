//! `WP_REST_Font_Families_Controller`, `WP_REST_Font_Faces_Controller`,
//! `WP_REST_Font_Collections_Controller`, plus the parts of the font library they need
//! (`WP_Font_Utils`, `WP_Font_Library` / `WP_Font_Collection`).
//!
//! Families and faces extend the posts controller in PHP: collections are queried through
//! rf-rest's native `PostsController::get_items()` and every item is prepared again with
//! the font controller's own `prepare_item_for_response()`; create / update / delete follow
//! `WP_REST_Posts_Controller` with the font controllers' `prepare_item_for_database()`.

use crate::base::*;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::Post;
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::controllers::posts::PostsController;
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{CREATABLE, DELETABLE, EDITABLE, READABLE, RestArg, RouteArgs};
use rf_rest::util::post_hook_value;
use std::rc::Rc;

/// `LATEST_THEME_JSON_VERSION_SUPPORTED`.
pub const LATEST_THEME_JSON_VERSION_SUPPORTED: i64 = 3;

// ---------------------------------------------------------------------------------------
// WP_Font_Utils
// ---------------------------------------------------------------------------------------

fn maybe_add_quotes(item: &str) -> String {
    let item = item.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
    static GENERIC: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"^generic\([a-zA-Z\-]+\)$").unwrap());
    static PLAIN: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^[a-zA-Z\-]+$").unwrap());
    if !item.is_empty() && !GENERIC.is_match(item) && !PLAIN.is_match(item) {
        return format!("\"{}\"", item.trim_matches(['"', '\'']));
    }
    item.to_string()
}

/// `WP_Font_Utils::sanitize_font_family( $font_family )`.
pub fn sanitize_font_family(ctx: &Ctx, font_family: &Value) -> String {
    if !truthy(font_family) {
        return String::new();
    }
    let output = rf_formatting::sanitize::sanitize_text_field(ctx, &to_php_string(font_family));
    if output.contains(',') {
        return output.split(',').map(maybe_add_quotes).filter(|s| !s.is_empty() && s != "0").collect::<Vec<_>>().join(", ");
    }
    maybe_add_quotes(&output)
}

/// `WP_Font_Utils::get_font_face_slug( $settings )`.
pub fn get_font_face_slug(ctx: &Ctx, settings: &Value) -> String {
    let get = |k: &str, d: &str| settings.get(k).map(to_php_string).unwrap_or_else(|| d.to_string());
    let family = get("fontFamily", "").to_lowercase();
    let style = get("fontStyle", "normal").to_ascii_lowercase();
    let weight = get("fontWeight", "400").to_ascii_lowercase().replace("normal", "400").replace("bold", "700");
    let mut stretch = get("fontStretch", "100%").to_ascii_lowercase();
    for (a, b) in [
        ("ultra-condensed", "50%"),
        ("extra-condensed", "62.5%"),
        ("condensed", "75%"),
        ("semi-condensed", "87.5%"),
        ("normal", "100%"),
        ("semi-expanded", "112.5%"),
        ("expanded", "125%"),
        ("extra-expanded", "150%"),
        ("ultra-expanded", "200%"),
    ] {
        stretch = stretch.replace(a, b);
    }
    let range = get("unicodeRange", "U+0-10FFFF").to_ascii_uppercase();
    static WS: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r",\s+").unwrap());
    let ws = &*WS;
    let parts: Vec<String> = [family, style, weight, stretch, range]
        .iter()
        .map(|e| {
            let e = e.replace(['"', '\'', ';'], "");
            ws.replace_all(e.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']), ",").into_owned()
        })
        .collect();
    rf_formatting::sanitize::sanitize_text_field(ctx, &parts.join(";"))
}

fn sanitize_title(ctx: &Ctx, s: &str) -> String {
    rf_formatting::sanitize::sanitize_title(ctx, s, "", "save")
}

fn sanitize_url(ctx: &Ctx, s: &str) -> String {
    rf_formatting::escape::sanitize_url(ctx, s, None)
}

fn text(ctx: &Ctx, v: &Value) -> Value {
    if v.is_array() || v.is_object() {
        return json!("");
    }
    json!(rf_formatting::sanitize::sanitize_text_field(ctx, &to_php_string(v)))
}

// ---------------------------------------------------------------------------------------
// Shared posts-controller plumbing
// ---------------------------------------------------------------------------------------

/// Query params that the posts controller maps but the font controllers do not register;
/// PHP ignores them (`isset( $registered[ $param ] )`), so they are hidden from the
/// native collection query.
fn native_items(ctx: &Ctx, posts: &PostsController, registered: &Map<String, Value>, request: &RestRequest) -> RfResult<RestResponse> {
    let mut changes: Vec<(&str, Option<Value>)> = vec![("_fields", Some(json!("id")))];
    for k in ["author", "author_exclude", "ignore_sticky", "menu_order", "parent", "parent_exclude", "search", "search_columns", "slug", "status", "after", "before", "modified_after", "modified_before", "search_semantics", "categories", "tags", "sticky", "format", "tax_relation"] {
        if !registered.contains_key(k) && request.has_param(k) {
            changes.push((k, None));
        }
    }
    with_params(request, &changes, || posts.get_items(ctx, request))
}

fn reprepare_items(ctx: &Ctx, mut res: RestResponse, request: &RestRequest, prepare: impl Fn(&Post) -> RfResult<RestResponse>) -> RfResult<RestResponse> {
    if request.is_method("HEAD") {
        return Ok(res);
    }
    let mut out = Vec::new();
    for v in res.data.as_array().cloned().unwrap_or_default() {
        let id = v.get("id").map(rf_rest::util::absint).unwrap_or(0);
        if let Some(p) = rf_models::posts::get_post(ctx, id)? {
            out.push(rf_rest::controller::prepare_response_for_collection(ctx, &prepare(&p)?)?);
        }
    }
    res.data = Value::Array(out);
    Ok(res)
}

/// The insert / update half of `WP_REST_Posts_Controller::create_item()` /
/// `update_item()` once `prepare_item_for_database()` has run.
fn save_post<C: RestController>(
    ctx: &Ctx,
    me: &C,
    post_type: &str,
    request: &RestRequest,
    prepared: Map<String, Value>,
    post_before: Option<Post>,
    prepare: impl Fn(&Post) -> RfResult<RestResponse>,
) -> RfResult<RestResponse> {
    let creating = post_before.is_none();
    let slashed = crate::templates::slash_value(&Value::Object(prepared));
    let result = if creating {
        rf_models::posts::insert::wp_insert_post(ctx, &slashed, false)?
    } else {
        rf_models::posts::insert::wp_update_post(ctx, &slashed, false)?
    };
    let post_id = match result {
        Ok(id) => id,
        Err(mut e) => {
            let db = if creating { "db_insert_error" } else { "db_update_error" };
            let status = if e.get_error_code() == db { 500 } else { 400 };
            e.add_data(json!({"status": status}), None);
            return wp_err(e);
        }
    };
    let post = rf_models::posts::get_post(ctx, post_id)?.unwrap_or_default();
    do_action(ctx, &format!("rest_insert_{post_type}"), &[post_hook_value(&post), request.summary_value(), json!(creating)]);
    let post = rf_models::posts::get_post(ctx, post_id)?.unwrap_or_default();
    if let Err(e) = me.update_additional_fields_for_object(ctx, &post_hook_value(&post), request)? {
        return wp_err(e);
    }
    request.set_param("context", json!("edit"));
    do_action(ctx, &format!("rest_after_insert_{post_type}"), &[post_hook_value(&post), request.summary_value(), json!(creating)]);
    rf_models::posts::insert::wp_after_insert_post(ctx, post_id, !creating, post_before.as_ref())?;
    let mut response = prepare(&post)?;
    if creating {
        response.set_status(201);
        response.header("Location", json!(rest_url(ctx, &rf_rest::api::rest_get_route_for_post(ctx, post_id))), true);
    }
    Ok(response)
}

/// `WP_REST_Posts_Controller::delete_item()` with `force=true`.
fn force_delete(ctx: &Ctx, posts: &PostsController, post: &Post, request: &RestRequest, prepare: impl Fn(&Post) -> RfResult<RestResponse>) -> RfResult<RestResponse> {
    if !posts.check_delete_permission(ctx, post) {
        return err("rest_user_cannot_delete_post", t(ctx, "Sorry, you are not allowed to delete this post."), auth_code(ctx));
    }
    request.set_param("context", json!("edit"));
    let previous = prepare(post)?;
    let result = rf_models::posts::wp_delete_post(ctx, post.id, true)?;
    let response = RestResponse::new(json!({"deleted": true, "previous": previous.data}));
    if result.is_none() {
        return err("rest_cannot_delete", t(ctx, "The post cannot be deleted."), 500);
    }
    do_action(ctx, &format!("rest_delete_{}", posts.post_type), &[post_hook_value(post), response.to_value(), request.summary_value()]);
    Ok(response)
}

fn trash_not_supported<T>(ctx: &Ctx) -> RfResult<T> {
    err("rest_trash_not_supported", t(ctx, "Font faces do not support trashing. Set \"%s\" to delete.").replacen("%s", "force=true", 1), 501)
}

fn font_collection_params(ctx: &Ctx, posts: &PostsController, drop: &[&str]) -> Map<String, Value> {
    let mut q = posts.get_collection_params(ctx);
    for k in drop {
        q.shift_remove(*k);
    }
    if let Some(Value::Object(o)) = q.get_mut("orderby") {
        o.insert("default".into(), json!("id"));
        o.insert("enum".into(), json!(["id", "include"]));
    }
    q
}

/// The `font_*_settings` property schema with its `required` list.
fn settings_schema(schema: &Value, key: &str) -> Value {
    schema.pointer(&format!("/properties/{key}")).cloned().unwrap_or(Value::Null)
}

fn decode_settings(v: &Value) -> Option<Value> {
    serde_json::from_str::<Value>(v.as_str()?).ok().filter(|v| !v.is_null())
}

// ---------------------------------------------------------------------------------------
// Font families
// ---------------------------------------------------------------------------------------

/// `WP_REST_Font_Families_Controller`.
pub struct FontFamiliesController {
    pub post_type: String,
    pub rest_base: String,
    pub namespace: String,
    posts: Rc<PostsController>,
    schema: SchemaCache,
}

impl RestController for FontFamiliesController {
    fn namespace(&self) -> String {
        self.namespace.clone()
    }
    fn rest_base(&self) -> String {
        self.rest_base.clone()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut s = jschema(ctx, include_str!("schemas/font_family.json"));
        s["title"] = json!(self.post_type);
        s
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let q = font_collection_params(ctx, &self.posts, &["after", "modified_after", "before", "modified_before", "search", "search_columns", "status"]);
        rf_rest::util::to_map(&apply_filters(ctx, "rest_wp_font_family_collection_params", Value::Object(q), &[]))
    }
}

fn new_posts_like(ctx: &Ctx, post_type: &str) -> (String, String, Rc<PostsController>) {
    let posts = Rc::new(PostsController::new(ctx, post_type));
    let pto = rf_models::post_types::get_post_type_object(ctx, post_type);
    let ns = pto.filter(|p| !p.rest_namespace.is_empty()).map(|p| p.rest_namespace.clone()).unwrap_or_else(|| "wp/v2".into());
    let base = pto.filter(|p| !p.rest_base.is_empty()).map(|p| p.rest_base.clone()).unwrap_or_else(|| post_type.to_string());
    (ns, base, posts)
}

impl FontFamiliesController {
    /// `new WP_REST_Font_Families_Controller( $post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> FontFamiliesController {
        let (namespace, rest_base, posts) = new_posts_like(ctx, post_type);
        FontFamiliesController { post_type: post_type.to_string(), rest_base, namespace, posts, schema: SchemaCache::default() }
    }

    fn write_args(self: &Rc<Self>, ctx: &Ctx) -> indexmap::IndexMap<String, RestArg> {
        let props = self.get_item_schema(ctx)["properties"].clone();
        let mut a = args(json!({
            "theme_json_version": props["theme_json_version"],
            "font_family_settings": {"description": t(ctx, "font-family declaration in theme.json format, encoded as a string."), "type": "string", "required": true}
        }));
        if let Some(x) = a.shift_remove("font_family_settings") {
            let (c1, c2) = (self.clone(), self.clone());
            let x = x
                .validate_with(move |ctx: &Ctx, v: &Value, r: &RestRequest, _: &str| match c1.validate_font_family_settings(ctx, v, r) {
                    Ok(()) => Ok(json!(true)),
                    Err(e) => wp_err(e),
                })
                .sanitize_with(move |ctx: &Ctx, v: &Value, _: &RestRequest, _: &str| Ok(c2.sanitize_font_family_settings(ctx, v)));
            a.insert("font_family_settings".into(), x);
        }
        a
    }

    /// `register_routes()` (posts controller).
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let (ns, base) = (self.namespace.clone(), self.rest_base.clone());
        let eps = vec![
            ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(self.posts.args(self.get_collection_params(ctx))),
            ep(self, CREATABLE, Self::create_item, Self::create_item_permissions_check).args(self.write_args(ctx)),
        ];
        route(ctx, &ns, &format!("/{base}"), RouteArgs::new(eps).schema_rc(public_schema_cb(self)).allow_batch(json!(false)));
        let eps = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))}))),
            ep(self, EDITABLE, Self::update_item, Self::update_item_permissions_check).args(self.write_args(ctx)),
            ep(self, DELETABLE, Self::delete_item, Self::delete_item_permissions_check)
                .args(args(json!({"force": {"type": "boolean", "default": false, "description": t(ctx, "Whether to bypass Trash and force deletion.")}}))),
        ];
        let ra = route_args(eps, json!({"id": {"description": t(ctx, "Unique identifier for the post."), "type": "integer"}}), Some(public_schema_cb(self)));
        route(ctx, &ns, &format!("/{base}/(?P<id>[\\d]+)"), ra.allow_batch(json!(false)));
    }

    fn get_post(&self, ctx: &Ctx, id: &Value) -> RfResult<Post> {
        match self.posts.get_post(ctx, id)? {
            Ok(p) => Ok(p),
            Err(e) => wp_err(e),
        }
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        let cap = rf_models::post_types::get_post_type_object(ctx, &self.post_type).map(|p| p.cap_of("read").to_string()).unwrap_or_default();
        if !can(ctx, &cap) {
            return err("rest_cannot_read", t(ctx, "Sorry, you are not allowed to access font families."), auth_code(ctx));
        }
        Ok(true)
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        let post = self.get_post(ctx, &r.get_param("id"))?;
        if !can_id(ctx, "read_post", post.id) {
            return err("rest_cannot_read", t(ctx, "Sorry, you are not allowed to access this font family."), auth_code(ctx));
        }
        Ok(true)
    }

    pub fn create_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.posts.create_item_permissions_check(ctx, r)
    }
    pub fn update_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.posts.update_item_permissions_check(ctx, r)
    }
    pub fn delete_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.posts.delete_item_permissions_check(ctx, r)
    }

    /// `validate_font_family_settings( $value, $request )`.
    pub fn validate_font_family_settings(&self, ctx: &Ctx, value: &Value, request: &RestRequest) -> Result<(), WpError> {
        rf_rest::schema::rest_validate_value_from_schema(ctx, value, &json!({"type": "string"}), "font_family_settings")?;
        let Some(settings) = decode_settings(value) else {
            return Err(wp_error("rest_invalid_param", t(ctx, "%s parameter must be a valid JSON string.").replacen("%s", "font_family_settings", 1), 400));
        };
        let mut schema = settings_schema(&self.get_item_schema(ctx), "font_family_settings");
        let required: Vec<String> = schema["required"].as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
        if request.isset("id") {
            if let Value::Object(o) = &mut schema {
                o.shift_remove("required");
            }
            if settings.get("slug").is_some_and(|v| !v.is_null()) {
                return Err(wp_error("rest_invalid_param", t(ctx, "%s cannot be updated.").replacen("%s", "font_family_settings[slug]", 1), 400));
            }
        }
        if let Err(mut e) = rf_rest::schema::rest_validate_value_from_schema(ctx, &settings, &schema, "font_family_settings") {
            e.add_data(json!({"status": 400}), None);
            return Err(e);
        }
        for key in required {
            if settings.get(&key).is_some_and(|v| !v.is_null() && !truthy(v)) {
                return Err(wp_error("rest_invalid_param", t(ctx, "%s cannot be empty.").replacen("%s", &format!("font_family_settings[ {key} ]"), 1), 400));
            }
        }
        Ok(())
    }

    /// `sanitize_font_family_settings( $value )`.
    pub fn sanitize_font_family_settings(&self, ctx: &Ctx, value: &Value) -> Value {
        let Some(Value::Object(mut settings)) = decode_settings(value) else { return Value::Null };
        for (k, v) in settings.iter_mut() {
            *v = match k.as_str() {
                "name" => text(ctx, v),
                "slug" => json!(sanitize_title(ctx, &to_php_string(v))),
                "fontFamily" => json!(sanitize_font_family(ctx, v)),
                "preview" => json!(sanitize_url(ctx, &to_php_string(v))),
                _ => v.clone(),
            };
        }
        Value::Object(settings)
    }

    /// `get_items( $request )` (posts controller).
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let res = native_items(ctx, &self.posts, &self.get_collection_params(ctx), request)?;
        reprepare_items(ctx, res, request, |p| self.prepare_item_for_response(ctx, p, request))
    }

    /// `get_item( $request )` (posts controller).
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let post = self.get_post(ctx, &request.get_param("id"))?;
        self.prepare_item_for_response(ctx, &post, request)
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let settings = request.get_param("font_family_settings");
        let slug = settings.get("slug").cloned().unwrap_or(Value::Null);
        let q = rf_rest::util::to_map(&json!({"post_type": self.post_type, "posts_per_page": 1, "name": slug, "update_post_meta_cache": false, "update_post_term_cache": false}));
        if !rf_rest::controllers::posts_query::query(ctx, &q)?.posts.is_empty() {
            return err("rest_duplicate_font_family", t(ctx, "A font family with slug \"%s\" already exists.").replacen("%s", &to_php_string(&slug), 1), 400);
        }
        if request.not_empty("id") {
            return err("rest_post_exists", t(ctx, "Cannot create existing post."), 400);
        }
        let prepared = match self.prepare_item_for_database(ctx, request)? {
            Ok(p) => p,
            Err(e) => return wp_err(e),
        };
        save_post(ctx, self, &self.post_type, request, prepared, None, |p| self.prepare_item_for_response(ctx, p, request))
    }

    /// `update_item( $request )` (posts controller).
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let before = self.get_post(ctx, &request.get_param("id"))?;
        let prepared = match self.prepare_item_for_database(ctx, request)? {
            Ok(p) => p,
            Err(e) => return wp_err(e),
        };
        save_post(ctx, self, &self.post_type, request, prepared, Some(before), |p| self.prepare_item_for_response(ctx, p, request))
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if !truthy(&request.get_param("force")) {
            return trash_not_supported(ctx);
        }
        let post = self.get_post(ctx, &request.get_param("id"))?;
        force_delete(ctx, &self.posts, &post, request, |p| self.prepare_item_for_response(ctx, p, request))
    }

    /// `prepare_item_for_database( $request )`.
    pub fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Result<Map<String, Value>, WpError>> {
        let mut prepared = Map::new();
        let mut settings = obj(request.get_param("font_family_settings"));
        if request.isset("id") {
            let existing = match self.posts.get_post(ctx, &request.get_param("id"))? {
                Ok(p) => p,
                Err(e) => return Ok(Err(e)),
            };
            prepared.insert("ID".into(), json!(existing.id));
            let mut merged = obj(self.get_settings_from_post(&existing));
            for (k, v) in settings {
                merged.insert(k, v);
            }
            settings = merged;
        }
        prepared.insert("post_type".into(), json!(self.post_type));
        prepared.insert("post_status".into(), json!("publish"));
        prepared.insert("post_title".into(), settings.get("name").cloned().unwrap_or(Value::Null));
        prepared.insert("post_name".into(), json!(sanitize_title(ctx, &to_php_string(settings.get("slug").unwrap_or(&Value::Null)))));
        settings.shift_remove("name");
        settings.shift_remove("slug");
        prepared.insert("post_content".into(), json!(rf_core::util::wp_json_encode(&map_or_list(settings))));
        Ok(Ok(prepared))
    }

    /// `get_settings_from_post( $post )`.
    pub fn get_settings_from_post(&self, post: &Post) -> Value {
        let s: Value = serde_json::from_str(&post.post_content).unwrap_or(Value::Null);
        let f = |k: &str| s.get(k).filter(|v| truthy(v)).cloned().unwrap_or(json!(""));
        json!({"name": post.post_title, "slug": post.post_name, "fontFamily": f("fontFamily"), "preview": f("preview")})
    }

    fn get_font_face_ids(ctx: &Ctx, family: u64) -> RfResult<Vec<u64>> {
        let q = rf_rest::util::to_map(&json!({"fields": "ids", "post_parent": family, "post_type": "wp_font_face", "posts_per_page": 99, "order": "ASC", "orderby": "id", "update_post_meta_cache": false, "update_post_term_cache": false}));
        let r = rf_rest::controllers::posts_query::query(ctx, &q)?;
        Ok(if r.ids.is_empty() { r.posts.iter().map(|p| p.id).collect() } else { r.ids })
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, item: &Post, request: &RestRequest) -> RfResult<RestResponse> {
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        if inc(&fields, "id") {
            data.insert("id".into(), json!(item.id));
        }
        if inc(&fields, "theme_json_version") {
            data.insert("theme_json_version".into(), json!(LATEST_THEME_JSON_VERSION_SUPPORTED));
        }
        if inc(&fields, "font_faces") {
            data.insert("font_faces".into(), json!(Self::get_font_face_ids(ctx, item.id)?));
        }
        if inc(&fields, "font_family_settings") {
            data.insert("font_family_settings".into(), self.get_settings_from_post(item));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") {
            let mut links = Map::new();
            links.insert("self".into(), link(rest_url(ctx, &rf_rest::api::rest_get_route_for_post(ctx, item.id))));
            links.insert("collection".into(), link(rest_url(ctx, &format!("{}/{}", self.namespace, self.rest_base))));
            let faces: Vec<Value> = Self::get_font_face_ids(ctx, item.id)?
                .into_iter()
                .map(|f| json!({"embeddable": true, "href": rest_url(ctx, &format!("{}/{}/{}/font-faces/{f}", self.namespace, self.rest_base, item.id))}))
                .collect();
            links.insert("font_faces".into(), Value::Array(faces));
            response.add_links(&links);
        }
        Ok(filter_response(ctx, "rest_prepare_wp_font_family", response, post_hook_value(item), request))
    }
}

// ---------------------------------------------------------------------------------------
// Font faces
// ---------------------------------------------------------------------------------------

/// `WP_REST_Font_Faces_Controller`.
pub struct FontFacesController {
    pub post_type: String,
    pub rest_base: String,
    pub namespace: String,
    posts: Rc<PostsController>,
    schema: SchemaCache,
}

impl RestController for FontFacesController {
    fn namespace(&self) -> String {
        self.namespace.clone()
    }
    fn rest_base(&self) -> String {
        self.rest_base.clone()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut s = jschema(ctx, include_str!("schemas/font_face.json"));
        s["title"] = json!(self.post_type);
        s
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let q = font_collection_params(ctx, &self.posts, &["after", "modified_after", "before", "modified_before", "search", "search_columns", "slug", "status"]);
        rf_rest::util::to_map(&apply_filters(ctx, "rest_wp_font_face_collection_params", Value::Object(q), &[]))
    }
}

impl FontFacesController {
    /// `new WP_REST_Font_Faces_Controller( $post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> FontFacesController {
        let (namespace, rest_base, posts) = new_posts_like(ctx, post_type);
        FontFacesController { post_type: post_type.to_string(), rest_base, namespace, posts, schema: SchemaCache::default() }
    }

    fn family_arg(ctx: &Ctx) -> Value {
        json!({"description": t(ctx, "The ID for the parent font family of the font face."), "type": "integer", "required": true})
    }

    /// `get_create_params()`.
    pub fn get_create_params(self: &Rc<Self>, ctx: &Ctx) -> indexmap::IndexMap<String, RestArg> {
        let props = self.get_item_schema(ctx)["properties"].clone();
        let mut a = args(json!({
            "theme_json_version": props["theme_json_version"],
            "font_face_settings": {"description": t(ctx, "font-face declaration in theme.json format, encoded as a string."), "type": "string", "required": true}
        }));
        if let Some(x) = a.shift_remove("font_face_settings") {
            let (c1, c2) = (self.clone(), self.clone());
            let x = x
                .validate_with(move |ctx: &Ctx, v: &Value, r: &RestRequest, _: &str| match c1.validate_create_font_face_settings(ctx, v, r) {
                    Ok(()) => Ok(json!(true)),
                    Err(e) => wp_err(e),
                })
                .sanitize_with(move |ctx: &Ctx, v: &Value, _: &RestRequest, _: &str| Ok(c2.sanitize_font_face_settings(ctx, v)));
            a.insert("font_face_settings".into(), x);
        }
        a
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let (ns, base) = (self.namespace.clone(), self.rest_base.clone());
        let eps = vec![
            ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(self.posts.args(self.get_collection_params(ctx))),
            ep(self, CREATABLE, Self::create_item, Self::create_item_permissions_check).args(self.get_create_params(ctx)),
        ];
        let ra = route_args(eps, json!({"font_family_id": Self::family_arg(ctx)}), Some(public_schema_cb(self)));
        route(ctx, &ns, &format!("/{base}"), ra);
        let eps = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))}))),
            ep(self, DELETABLE, Self::delete_item, Self::delete_item_permissions_check)
                .args(args(json!({"force": {"type": "boolean", "default": false, "description": t(ctx, "Whether to bypass Trash and force deletion.")}}))),
        ];
        let ra = route_args(
            eps,
            json!({"font_family_id": Self::family_arg(ctx), "id": {"description": t(ctx, "Unique identifier for the font face."), "type": "integer", "required": true}}),
            Some(public_schema_cb(self)),
        );
        route(ctx, &ns, &format!("/{base}/(?P<id>[\\d]+)"), ra);
    }

    fn get_post(&self, ctx: &Ctx, id: &Value) -> RfResult<Post> {
        match self.posts.get_post(ctx, id)? {
            Ok(p) => Ok(p),
            Err(e) => wp_err(e),
        }
    }

    /// `get_parent_font_family_post( $font_family_id )`.
    fn get_parent_font_family_post(&self, ctx: &Ctx, id: &Value) -> RfResult<Post> {
        let id = rf_rest::util::int(id);
        let e = || err("rest_post_invalid_parent", t(ctx, "Invalid post parent ID."), 404);
        if id <= 0 {
            return e();
        }
        match rf_models::posts::get_post(ctx, id as u64)? {
            Some(p) if p.id != 0 && p.post_type == "wp_font_family" => Ok(p),
            _ => e(),
        }
    }

    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        let cap = rf_models::post_types::get_post_type_object(ctx, &self.post_type).map(|p| p.cap_of("read").to_string()).unwrap_or_default();
        if !can(ctx, &cap) {
            return err("rest_cannot_read", t(ctx, "Sorry, you are not allowed to access font faces."), auth_code(ctx));
        }
        Ok(true)
    }
    pub fn get_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        let post = self.get_post(ctx, &r.get_param("id"))?;
        if !can_id(ctx, "read_post", post.id) {
            return err("rest_cannot_read", t(ctx, "Sorry, you are not allowed to access this font face."), auth_code(ctx));
        }
        Ok(true)
    }
    pub fn create_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.posts.create_item_permissions_check(ctx, r)
    }
    pub fn delete_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.posts.delete_item_permissions_check(ctx, r)
    }

    /// `validate_create_font_face_settings( $value, $request )`.
    pub fn validate_create_font_face_settings(&self, ctx: &Ctx, value: &Value, request: &RestRequest) -> Result<(), WpError> {
        rf_rest::schema::rest_validate_value_from_schema(ctx, value, &json!({"type": "string"}), "font_face_settings")?;
        let Some(settings) = decode_settings(value) else {
            return Err(wp_error("rest_invalid_param", t(ctx, "font_face_settings parameter must be a valid JSON string."), 400));
        };
        let schema = settings_schema(&self.get_item_schema(ctx), "font_face_settings");
        if let Err(mut e) = rf_rest::schema::rest_validate_value_from_schema(ctx, &settings, &schema, "font_face_settings") {
            e.add_data(json!({"status": 400}), None);
            return Err(e);
        }
        for key in schema["required"].as_array().cloned().unwrap_or_default() {
            let key = to_php_string(&key);
            if settings.get(&key).is_some_and(|v| !v.is_null() && !truthy(v)) {
                return Err(wp_error("rest_invalid_param", t(ctx, "%s cannot be empty.").replacen("%s", &format!("font_face_setting[ {key} ]"), 1), 400));
            }
        }
        let srcs: Vec<String> = match settings.get("src") {
            Some(Value::Array(a)) => a.iter().map(to_php_string).collect(),
            Some(v) => vec![to_php_string(v)],
            None => vec![String::new()],
        };
        let files: Vec<String> = request.get_file_params().iter().map(|f| f.field.clone()).collect();
        for src in &srcs {
            let src = src.trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
            if src.is_empty() || src == "0" {
                return Err(wp_error("rest_invalid_param", t(ctx, "%s values must be non-empty strings.").replacen("%s", "font_face_settings[src]", 1), 400));
            }
            if rf_core::http_api::wp_http_validate_url(ctx, src).is_none() && !files.iter().any(|f| f == src) {
                let msg = t(ctx, "%1$s value \"%2$s\" must be a valid URL or file reference.").replacen("%1$s", "font_face_settings[src]", 1).replacen("%2$s", src, 1);
                return Err(wp_error("rest_invalid_param", msg, 400));
            }
        }
        for f in &files {
            if !srcs.contains(f) {
                let msg = t(ctx, "File %1$s must be used in %2$s.").replacen("%1$s", f, 1).replacen("%2$s", "font_face_settings[src]", 1);
                return Err(wp_error("rest_invalid_param", msg, 400));
            }
        }
        Ok(())
    }

    fn sanitize_src(ctx: &Ctx, v: &Value) -> Value {
        let s = to_php_string(v);
        let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
        if rf_core::http_api::wp_http_validate_url(ctx, s).is_none() { json!(s) } else { json!(sanitize_url(ctx, s)) }
    }

    /// `sanitize_font_face_settings( $value )`.
    pub fn sanitize_font_face_settings(&self, ctx: &Ctx, value: &Value) -> Value {
        let Some(Value::Object(mut settings)) = decode_settings(value) else { return Value::Null };
        for (k, v) in settings.iter_mut() {
            *v = match k.as_str() {
                "fontFamily" => json!(sanitize_font_family(ctx, v)),
                "src" => match v {
                    Value::Array(a) => Value::Array(a.iter().map(|x| Self::sanitize_src(ctx, x)).collect()),
                    _ => Self::sanitize_src(ctx, v),
                },
                "preview" => json!(sanitize_url(ctx, &to_php_string(v))),
                _ => text(ctx, v),
            };
        }
        Value::Object(settings)
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        self.get_parent_font_family_post(ctx, &request.get_param("font_family_id"))?;
        let res = native_items(ctx, &self.posts, &self.get_collection_params(ctx), request)?;
        reprepare_items(ctx, res, request, |p| self.prepare_item_for_response(ctx, p, request))
    }

    fn check_parent(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Post> {
        let post = self.get_post(ctx, &request.get_param("id"))?;
        let family = self.get_parent_font_family_post(ctx, &request.get_param("font_family_id"))?;
        if family.id != post.post_parent {
            let msg = t(ctx, "The font face does not belong to the specified font family with id of \"%d\".").replacen("%d", &family.id.to_string(), 1);
            return err("rest_font_face_parent_id_mismatch", msg, 404);
        }
        Ok(post)
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let post = self.check_parent(ctx, request)?;
        self.prepare_item_for_response(ctx, &post, request)
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        self.get_parent_font_family_post(ctx, &request.get_param("font_family_id"))?;
        let settings = request.get_param("font_face_settings");
        let q = rf_rest::util::to_map(&json!({"post_type": self.post_type, "posts_per_page": 1, "title": get_font_face_slug(ctx, &settings), "update_post_meta_cache": false, "update_post_term_cache": false}));
        if !rf_rest::controllers::posts_query::query(ctx, &q)?.posts.is_empty() {
            return err("rest_duplicate_font_face", t(ctx, "A font face matching those settings already exists."), 400);
        }
        if !request.get_file_params().is_empty() {
            // Font file uploads are not ported (see the crate docs).
            return err("rest_font_upload_unknown_error", t(ctx, "Sorry, you are not allowed to upload this file type."), 500);
        }
        let mut settings = settings;
        let srcs = match settings.get("src") {
            Some(Value::String(s)) => vec![json!(s)],
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        if let Value::Object(o) = &mut settings {
            o.insert("src".into(), if srcs.len() == 1 { srcs[0].clone() } else { Value::Array(srcs) });
        }
        request.set_param("font_face_settings", settings);
        if request.not_empty("id") {
            return err("rest_post_exists", t(ctx, "Cannot create existing post."), 400);
        }
        let prepared = self.prepare_item_for_database(ctx, request);
        save_post(ctx, self, &self.post_type, request, prepared, None, |p| self.prepare_item_for_response(ctx, p, request))
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let post = self.check_parent(ctx, request)?;
        if !truthy(&request.get_param("force")) {
            return trash_not_supported(ctx);
        }
        force_delete(ctx, &self.posts, &post, request, |p| self.prepare_item_for_response(ctx, p, request))
    }

    /// `prepare_item_for_database( $request )`.
    pub fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> Map<String, Value> {
        let settings = request.get_param("font_face_settings");
        let title = get_font_face_slug(ctx, &settings);
        let mut p = Map::new();
        p.insert("post_type".into(), json!(self.post_type));
        p.insert("post_parent".into(), request.get_param("font_family_id"));
        p.insert("post_status".into(), json!("publish"));
        p.insert("post_title".into(), json!(title));
        p.insert("post_name".into(), json!(sanitize_title(ctx, &title)));
        p.insert("post_content".into(), json!(rf_core::util::wp_json_encode(&settings)));
        p
    }

    /// `get_settings_from_post( $post )`.
    pub fn get_settings_from_post(&self, ctx: &Ctx, post: &Post) -> Value {
        let settings: Value = serde_json::from_str(&post.post_content).unwrap_or(Value::Null);
        let settings = if settings.is_null() { json!({"fontFamily": "", "src": []}) } else { settings };
        let schema = self.get_item_schema(ctx);
        let props = schema.pointer("/properties/font_face_settings/properties").cloned().unwrap_or(Value::Null);
        match settings {
            Value::Object(m) => map_or_list(m.into_iter().filter(|(k, _)| props.get(k).is_some()).collect()),
            _ => empty_list(),
        }
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, item: &Post, request: &RestRequest) -> RfResult<RestResponse> {
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        if inc(&fields, "id") {
            data.insert("id".into(), json!(item.id));
        }
        if inc(&fields, "theme_json_version") {
            data.insert("theme_json_version".into(), json!(LATEST_THEME_JSON_VERSION_SUPPORTED));
        }
        if inc(&fields, "parent") {
            data.insert("parent".into(), json!(item.post_parent));
        }
        if inc(&fields, "font_face_settings") {
            data.insert("font_face_settings".into(), self.get_settings_from_post(ctx, item));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let fam = format!("{}/font-families/{}", self.namespace, item.post_parent);
            let mut links = Map::new();
            links.insert("self".into(), link(rest_url(ctx, &format!("{fam}/font-faces/{}", item.id))));
            links.insert("collection".into(), link(rest_url(ctx, &format!("{fam}/font-faces"))));
            links.insert("parent".into(), link(rest_url(ctx, &fam)));
            response.add_links(&links);
        }
        Ok(filter_response(ctx, "rest_prepare_wp_font_face", response, post_hook_value(item), request))
    }
}

// ---------------------------------------------------------------------------------------
// Font collections
// ---------------------------------------------------------------------------------------

/// A `WP_Font_Collection`.
#[derive(Clone, Debug)]
pub struct FontCollection {
    pub slug: String,
    /// The collection data (`name`, `description`, `categories`, and `font_families`
    /// unless `src` is set).
    pub data: Value,
    /// `font_families` given as a JSON file path or URL.
    pub src: Option<String>,
    loaded: Option<Result<Value, WpError>>,
}

/// `WP_Font_Library` (per request).
#[derive(Default)]
pub struct FontLibrary {
    init: bool,
    pub collections: indexmap::IndexMap<String, FontCollection>,
}

/// `wp_register_font_collection( $slug, $args )`.
pub fn wp_register_font_collection(ctx: &Ctx, slug: &str, args: Value) {
    ensure_default_collections(ctx);
    register_collection(ctx, slug, args);
}

fn register_collection(ctx: &Ctx, slug: &str, mut args: Value) {
    let src = match args.get("font_families") {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    if src.is_some()
        && let Value::Object(o) = &mut args
    {
        o.shift_remove("font_families");
    }
    let st = ctx.st::<FontLibrary>();
    st.borrow_mut().collections.insert(slug.to_string(), FontCollection { slug: slug.to_string(), data: args, src, loaded: None });
}

/// `wp_unregister_font_collection( $slug )`.
pub fn wp_unregister_font_collection(ctx: &Ctx, slug: &str) -> bool {
    ensure_default_collections(ctx);
    ctx.st::<FontLibrary>().borrow_mut().collections.shift_remove(slug).is_some()
}

/// `_wp_register_default_font_collections()` (on `init`).
fn ensure_default_collections(ctx: &Ctx) {
    let st = ctx.st::<FontLibrary>();
    if std::mem::replace(&mut st.borrow_mut().init, true) {
        return;
    }
    let cat = |n: &str, s: &str| json!({"name": tx(ctx, n, "font category"), "slug": s});
    register_collection(
        ctx,
        "google-fonts",
        json!({
            "name": tx(ctx, "Google Fonts", "font collection name"),
            "description": t(ctx, "Install from Google Fonts. Fonts are copied to and served from your site."),
            "font_families": "https://s.w.org/images/fonts/wp-7.1/collections/google-fonts-with-preview.json",
            "categories": [cat("Sans Serif", "sans-serif"), cat("Display", "display"), cat("Serif", "serif"), cat("Handwriting", "handwriting"), cat("Monospace", "monospace")]
        }),
    );
}

/// `WP_Font_Library::get_font_collections()`.
pub fn get_font_collections(ctx: &Ctx) -> Vec<FontCollection> {
    ensure_default_collections(ctx);
    ctx.st::<FontLibrary>().borrow().collections.values().cloned().collect()
}

/// `WP_Font_Collection::get_data()`. URL sources are read from the
/// `wp_font_collection_url_*` site transient only: there is no network access, so a
/// missing transient gives PHP's `font_collection_request_error`.
pub fn font_collection_data(ctx: &Ctx, slug: &str) -> Result<Value, WpError> {
    let Some(c) = ctx.st::<FontLibrary>().borrow().collections.get(slug).cloned() else {
        return Err(WpError::new("font_collection_not_found", "Font collection not found."));
    };
    if let Some(l) = &c.loaded {
        return l.clone();
    }
    let mut data = c.data.clone();
    if let Some(src) = &c.src {
        let loaded = load_from_json(ctx, &c, src);
        match loaded {
            Ok(v) => data = v,
            Err(e) => {
                if let Some(x) = ctx.st::<FontLibrary>().borrow_mut().collections.get_mut(slug) {
                    x.loaded = Some(Err(e.clone()));
                }
                return Err(e);
            }
        }
    }
    let mut out = obj(data);
    if !out.contains_key("description") {
        out.insert("description".into(), json!(""));
    }
    if !out.contains_key("categories") {
        out.insert("categories".into(), json!([]));
    }
    let out = Value::Object(out);
    if let Some(x) = ctx.st::<FontLibrary>().borrow_mut().collections.get_mut(slug) {
        x.loaded = Some(Ok(out.clone()));
    }
    Ok(out)
}

fn load_from_json(ctx: &Ctx, c: &FontCollection, src: &str) -> Result<Value, WpError> {
    let url = rf_core::http_api::wp_http_validate_url(ctx, src);
    let path = std::path::Path::new(src);
    let families = if let Some(url) = url {
        let key: String = format!("wp_font_collection_url_{url}").chars().take(167).collect();
        let data = rf_core::options::get_site_transient(ctx, &key);
        if data == Value::Bool(false) || data.is_null() {
            return Err(WpError::new("font_collection_request_error", t(ctx, "Error fetching the font collection data from \"%s\".").replacen("%s", &url, 1)));
        }
        data.get("font_families").cloned().unwrap_or(Value::Null)
    } else if path.exists() {
        let data: Value = std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        if !truthy(&data) {
            return Err(WpError::new("font_collection_decode_error", t(ctx, "Error decoding the font collection JSON file contents.")));
        }
        data.get("font_families").cloned().unwrap_or(Value::Null)
    } else {
        return Err(WpError::new("font_collection_json_missing", t(ctx, "Font collection JSON file is invalid or does not exist.")));
    };
    let mut out = Map::new();
    out.insert("name".into(), c.data.get("name").cloned().unwrap_or(Value::Null));
    out.insert("font_families".into(), families);
    for k in ["description", "categories"] {
        if let Some(v) = c.data.get(k).filter(|v| !v.is_null()) {
            out.insert(k.into(), v.clone());
        }
    }
    Ok(Value::Object(out))
}

/// `WP_REST_Font_Collections_Controller`.
#[derive(Default)]
pub struct FontCollectionsController {
    schema: SchemaCache,
}

impl RestController for FontCollectionsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "font-collections".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        jschema(ctx, include_str!("schemas/font_collection.json"))
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut q = rf_rest::controller::base_collection_params(self, ctx);
        q.insert("context".into(), self.get_context_param(ctx, json!({"default": "view"})));
        q.shift_remove("search");
        rf_rest::util::to_map(&apply_filters(ctx, "rest_font_collections_collection_params", Value::Object(q), &[]))
    }
}

impl FontCollectionsController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx))));
        route(ctx, "wp/v2", "/font-collections", RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self)));
        let e = ep(self, READABLE, Self::get_item, Self::get_items_permissions_check).args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))})));
        route(ctx, "wp/v2", "/font-collections/(?P<slug>[\\/\\w-]+)", RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self)));
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        if can(ctx, "edit_theme_options") {
            return Ok(true);
        }
        err("rest_cannot_read", t(ctx, "Sorry, you are not allowed to access font collections."), auth_code(ctx))
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let all = get_font_collections(ctx);
        let page = rf_rest::util::int(&request.get_param("page"));
        let per_page = rf_rest::util::int(&request.get_param("per_page")).max(1);
        let total = all.len() as i64;
        let max_pages = (total + per_page - 1) / per_page;
        if page > max_pages && total > 0 {
            return err("rest_post_invalid_page_number", t(ctx, "The page number requested is larger than the number of pages available."), 400);
        }
        let is_head = request.is_method("HEAD");
        let mut items = Vec::new();
        for c in all.iter().skip(((page - 1).max(0) * per_page) as usize).take(per_page as usize) {
            let Ok(item) = self.prepare_item_for_response(ctx, c, request)? else { continue };
            if is_head {
                continue;
            }
            items.push(self.prepare_response_for_collection(ctx, &item)?);
        }
        let mut response = RestResponse::new(Value::Array(items));
        response.header("X-WP-Total", json!(total), true);
        response.header("X-WP-TotalPages", json!(max_pages), true);
        let base = rf_rest::util::add_query_args(
            &rf_rest::util::to_map(&rf_rest::util::urlencode_deep(&Value::Object(request.get_query_params()))),
            &rest_url(ctx, "wp/v2/font-collections"),
        );
        if page > 1 {
            let prev = (page - 1).min(max_pages);
            response.link_header("prev", &rf_rest::util::add_query_arg("page", &prev.to_string(), &base), &[]);
        }
        if max_pages > page {
            response.link_header("next", &rf_rest::util::add_query_arg("page", &(page + 1).to_string(), &base), &[]);
        }
        Ok(response)
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let slug = param(request, "slug");
        let Some(c) = get_font_collections(ctx).into_iter().find(|c| c.slug == slug) else {
            return err("rest_font_collection_not_found", t(ctx, "Font collection not found."), 404);
        };
        match self.prepare_item_for_response(ctx, &c, request)? {
            Ok(r) => Ok(r),
            Err(e) => wp_err(e),
        }
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, item: &FontCollection, request: &RestRequest) -> RfResult<Result<RestResponse, WpError>> {
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        if inc(&fields, "slug") {
            data.insert("slug".into(), json!(item.slug));
        }
        let data_fields = ["name", "description", "font_families", "categories"];
        let head = || {
            let r = RestResponse::new(json!([]));
            filter_hook(ctx, r, item, request)
        };
        if fields.iter().any(|f| data_fields.contains(&f.as_str())) {
            let cd = match font_collection_data(ctx, &item.slug) {
                Ok(v) => v,
                Err(mut e) => {
                    e.add_data(json!({"status": 500}), None);
                    return Ok(Err(e));
                }
            };
            if request.is_method("HEAD") {
                return Ok(Ok(head()));
            }
            for f in data_fields {
                if inc(&fields, f) {
                    data.insert(f.into(), cd.get(f).cloned().unwrap_or(Value::Null));
                }
            }
        }
        if request.is_method("HEAD") {
            return Ok(Ok(head()));
        }
        let mut response = RestResponse::new(Value::Object(data));
        if inc(&fields, "_links") {
            let mut links = Map::new();
            links.insert("self".into(), link(rest_url(ctx, &format!("wp/v2/font-collections/{}", item.slug))));
            links.insert("collection".into(), link(rest_url(ctx, "wp/v2/font-collections")));
            response.add_links(&links);
        }
        let d = self.add_additional_fields_to_object(ctx, response.data.clone(), request)?;
        response.data = self.filter_response_by_context(ctx, d, &context_of(request));
        Ok(Ok(filter_hook(ctx, response, item, request)))
    }
}

fn filter_hook(ctx: &Ctx, response: RestResponse, item: &FontCollection, request: &RestRequest) -> RestResponse {
    if !has_filter(ctx, "rest_prepare_font_collection") {
        return response;
    }
    filter_response(ctx, "rest_prepare_font_collection", response, json!({"slug": item.slug}), request)
}
