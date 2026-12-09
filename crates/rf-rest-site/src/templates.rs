//! `WP_REST_Templates_Controller` (templates and template parts),
//! `WP_REST_Template_Revisions_Controller` and `WP_REST_Template_Autosaves_Controller`.
//!
//! The revisions / autosaves controllers reuse rf-rest's native `WP_REST_Revisions_Controller`
//! / `WP_REST_Autosaves_Controller` for queries, permissions and saving: the template ID in
//! the `parent` / `id` URL param is resolved to the template's `wp_id` first (PHP's
//! overridden `get_parent()`), then every item is prepared again through the templates
//! controller (PHP's overridden `prepare_item_for_response()`).

use crate::base::*;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::Post;
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::controllers::autosaves::AutosavesController;
use rf_rest::controllers::revisions::{ParentController, RevisionsController};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{CREATABLE, DELETABLE, EDITABLE, READABLE, RestArg, RouteArgs, args_from_value};
use rf_theme::block_templates::{TemplateQuery, WpBlockTemplate, get_block_file_template, get_block_template, get_block_templates};
use std::rc::Rc;

/// The template ID pattern of the routes.
pub const TEMPLATE_ID: &str = "([^\\/:<>\\*\\?\"\\|]+(?:\\/[^\\/:<>\\*\\?\"\\|]+)?)[\\/\\w%-]+";

/// `_sanitize_template_id( $id )`.
pub fn sanitize_template_id(id: &str) -> String {
    let id = rf_core::util::urldecode(id);
    let Some(last) = id.rfind('/') else { return id };
    if last > 0 && id.as_bytes()[last - 1] == b'/' {
        return id;
    }
    format!("{}/{}", &id[..last], &id[last..])
}

fn template_id_arg(ctx: &Ctx, key: &str) -> (String, RestArg) {
    let a = RestArg::new(json!({"description": t(ctx, "The id of a template"), "type": "string"}))
        .sanitize_with(|_, v, _, _| Ok(json!(sanitize_template_id(&to_php_string(v)))));
    (key.to_string(), a)
}

/// Request state: the template ID of a revisions / autosaves request whose URL param was
/// replaced by the template's `wp_id`.
#[derive(Default)]
struct TemplateIdStash(Option<String>);

/// `WP_REST_Templates_Controller`.
pub struct TemplatesController {
    pub post_type: String,
    pub namespace: String,
    pub rest_base: String,
    schema: SchemaCache,
}

impl RestController for TemplatesController {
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
        let mut schema = jschema(ctx, include_str!("schemas/template.json"));
        schema["title"] = json!(self.post_type);
        schema["properties"]["status"]["enum"] = json!(rf_models::post_types::get_post_stati(ctx, &json!({"internal": false}), "and"));
        let props = schema["properties"].as_object_mut().expect("properties");
        if self.post_type == "wp_template" {
            props.insert("is_custom".into(), json!({"description": t(ctx, "Whether a template is a custom template."), "type": "bool", "context": ["embed", "view", "edit"], "readonly": true}));
            props.insert("plugin".into(), json!({"type": "string", "description": t(ctx, "Plugin that registered the template."), "readonly": true, "context": ["view", "edit", "embed"]}));
        }
        if self.post_type == "wp_template_part" {
            props.insert("area".into(), json!({"description": t(ctx, "Where the template part is intended for use (header, footer, etc.)"), "type": "string", "context": ["embed", "view", "edit"]}));
        }
        schema
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        obj(json!({
            "context": self.get_context_param(ctx, json!({"default": "view"})),
            "wp_id": {"description": t(ctx, "Limit to the specified post id."), "type": "integer"},
            "area": {"description": t(ctx, "Limit to the specified template part area."), "type": "string"},
            "post_type": {"description": t(ctx, "Post type to get the templates for."), "type": "string"}
        }))
    }
}

fn opt(s: &Option<String>) -> String {
    s.clone().unwrap_or_default()
}

impl TemplatesController {
    /// `new WP_REST_Templates_Controller( $post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> TemplatesController {
        let pto = rf_models::post_types::get_post_type_object(ctx, post_type);
        let rest_base = pto.filter(|p| !p.rest_base.is_empty()).map(|p| p.rest_base.clone()).unwrap_or_else(|| post_type.to_string());
        let namespace = pto.filter(|p| !p.rest_namespace.is_empty()).map(|p| p.rest_namespace.clone()).unwrap_or_else(|| "wp/v2".into());
        TemplatesController { post_type: post_type.into(), namespace, rest_base, schema: SchemaCache::default() }
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let ns = self.namespace.clone();
        let base = self.rest_base.clone();
        let eps = vec![
            ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx)))),
            ep(self, CREATABLE, Self::create_item, Self::create_item_permissions_check).args(args(Value::Object(self.get_endpoint_args_for_item_schema(ctx, CREATABLE)))),
        ];
        route(ctx, &ns, &format!("/{base}"), RouteArgs::new(eps).schema_rc(public_schema_cb(self)));
        let e = ep(self, READABLE, Self::get_template_fallback, Self::get_item_permissions_check).args(args(json!({
            "slug": {"description": t(ctx, "The slug of the template to get the fallback for"), "type": "string", "required": true},
            "is_custom": {"description": t(ctx, "Indicates if a template is custom or part of the template hierarchy"), "type": "boolean"},
            "template_prefix": {"description": t(ctx, "The template prefix for the created template. This is used to extract the main template type, e.g. in `taxonomy-books` extracts the `taxonomy`"), "type": "string"}
        })));
        route(ctx, &ns, &format!("/{base}/lookup"), RouteArgs::new(vec![e]));
        let eps = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))}))),
            ep(self, EDITABLE, Self::update_item, Self::update_item_permissions_check).args(args(Value::Object(self.get_endpoint_args_for_item_schema(ctx, EDITABLE)))),
            ep(self, DELETABLE, Self::delete_item, Self::delete_item_permissions_check)
                .args(args(json!({"force": {"type": "boolean", "default": false, "description": t(ctx, "Whether to bypass Trash and force deletion.")}}))),
        ];
        let mut ra = RouteArgs::new(eps).schema_rc(public_schema_cb(self));
        let (k, a) = template_id_arg(ctx, "id");
        ra.args.insert(k, a);
        route(ctx, &ns, &format!("/{base}/(?P<id>{TEMPLATE_ID})"), ra);
    }

    /// `get_template_fallback( $request )`.
    pub fn get_template_fallback(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let slug = param(request, "slug");
        let mut hierarchy = rf_theme::block_templates::get_template_hierarchy(ctx, &slug, truthy(&request.get_param("is_custom")), &param(request, "template_prefix"));
        let mut fallback;
        loop {
            fallback = rf_theme::template_loader::resolve_block_template(ctx, &slug, &hierarchy, "");
            if !hierarchy.is_empty() {
                hierarchy.remove(0);
            }
            if hierarchy.is_empty() || fallback.as_ref().is_some_and(|f| !f.content.is_empty()) {
                break;
            }
        }
        match fallback {
            Some(t) => self.prepare_item_for_response(ctx, &t, request),
            None => Ok(RestResponse::new(json!({}))),
        }
    }

    fn permissions_check(&self, ctx: &Ctx) -> RfResult<bool> {
        if !can(ctx, "edit_theme_options") {
            return err("rest_cannot_manage_templates", t(ctx, "Sorry, you are not allowed to access the templates on this site."), auth_code(ctx));
        }
        Ok(true)
    }

    /// `get_items_permissions_check()` / `get_item_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        if can(ctx, "edit_posts") || can_edit_any_rest_post_type(ctx) {
            return Ok(true);
        }
        err("rest_cannot_manage_templates", t(ctx, "Sorry, you are not allowed to access the templates on this site."), auth_code(ctx))
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.get_items_permissions_check(ctx, r)
    }

    /// `create_item_permissions_check()`.
    pub fn create_item_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.permissions_check(ctx)
    }

    /// `update_item_permissions_check()`.
    pub fn update_item_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.permissions_check(ctx)
    }

    /// `delete_item_permissions_check()`.
    pub fn delete_item_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        self.permissions_check(ctx)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        let mut query = TemplateQuery::default();
        if request.isset("wp_id") {
            query.wp_id = Some(rf_rest::util::absint(&request.get_param("wp_id")));
        }
        if request.isset("area") {
            query.area = Some(param(request, "area"));
        }
        if request.isset("post_type") {
            query.post_type = Some(param(request, "post_type"));
        }
        let mut out = Vec::new();
        for t in get_block_templates(ctx, &query, &self.post_type) {
            let r = self.prepare_item_for_response(ctx, &t, request)?;
            out.push(self.prepare_response_for_collection(ctx, &r)?);
        }
        Ok(RestResponse::new(Value::Array(out)))
    }

    fn not_found<T>(ctx: &Ctx) -> RfResult<T> {
        err("rest_template_not_found", t(ctx, "No templates exist with that id."), 404)
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let id = param(request, "id");
        let source = param(request, "source");
        let template = if request.isset("source") && (source == "theme" || source == "plugin") {
            get_block_file_template(ctx, &id, &self.post_type)
        } else {
            get_block_template(ctx, &id, &self.post_type)
        };
        match template {
            Some(t) => self.prepare_item_for_response(ctx, &t, request),
            None => Self::not_found(ctx),
        }
    }

    fn insert_error(e: WpError, db_code: &str, status_other: u16) -> RfResult<RestResponse> {
        let mut e = e;
        let status = if e.get_error_code() == db_code { 500 } else { status_other };
        e.add_data(json!({"status": status}), None);
        wp_err(e)
    }

    /// `update_item()`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let id = param(request, "id");
        let Some(template) = get_block_template(ctx, &id, &self.post_type) else { return Self::not_found(ctx) };
        let mut post_before = match template.wp_id {
            Some(w) if w > 0 => rf_models::posts::get_post(ctx, w)?,
            _ => None,
        };
        if request.isset("source") && param(request, "source") == "theme" {
            if let Some(w) = template.wp_id {
                rf_models::posts::delete::wp_delete_post(ctx, w, true)?;
            }
            request.set_param("context", json!("edit"));
            let Some(template) = get_block_template(ctx, &id, &self.post_type) else { return Self::not_found(ctx) };
            return self.prepare_item_for_response(ctx, &template, request);
        }
        let changes = match self.prepare_item_for_database(ctx, request, Some(&id))? {
            Ok(c) => c,
            Err(e) => return wp_err(e),
        };
        let update = template.source == "custom";
        let slashed = slash_value(&Value::Object(changes));
        let result = if update {
            rf_models::posts::insert::wp_update_post(ctx, &slashed, false)?
        } else {
            post_before = None;
            rf_models::posts::insert::wp_insert_post(ctx, &slashed, false)?
        };
        if let Err(e) = result {
            return Self::insert_error(e, "db_update_error", 400);
        }
        let Some(template) = get_block_template(ctx, &id, &self.post_type) else { return Self::not_found(ctx) };
        if let Err(e) = self.update_additional_fields_for_object(ctx, &template.to_value(), request)? {
            return wp_err(e);
        }
        request.set_param("context", json!("edit"));
        let wp_id = template.wp_id.unwrap_or(0);
        let post = rf_models::posts::get_post(ctx, wp_id)?;
        do_action(ctx, &format!("rest_after_insert_{}", self.post_type), &[post.as_ref().map(|p| json!(p)).unwrap_or(Value::Null), request.summary_value(), json!(false)]);
        if post.is_some() {
            rf_models::posts::insert::wp_after_insert_post(ctx, wp_id, update, post_before.as_ref())?;
        }
        self.prepare_item_for_response(ctx, &template, request)
    }

    /// `create_item()`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let mut prepared = match self.prepare_item_for_database(ctx, request, None)? {
            Ok(c) => c,
            Err(e) => return wp_err(e),
        };
        prepared.insert("post_name".into(), request.get_param("slug"));
        let post_id = match rf_models::posts::insert::wp_insert_post(ctx, &slash_value(&Value::Object(prepared)), false)? {
            Ok(id) => id,
            Err(e) => return Self::insert_error(e, "db_insert_error", 400),
        };
        let query = TemplateQuery { wp_id: Some(post_id), ..Default::default() };
        let posts = get_block_templates(ctx, &query, &self.post_type);
        let Some(first) = posts.first() else {
            return err("rest_template_insert_error", t(ctx, "No templates exist with that id."), 400);
        };
        let id = opt(&first.id);
        let post = rf_models::posts::get_post(ctx, post_id)?;
        let Some(template) = get_block_template(ctx, &id, &self.post_type) else { return Self::not_found(ctx) };
        if let Err(e) = self.update_additional_fields_for_object(ctx, &template.to_value(), request)? {
            return wp_err(e);
        }
        do_action(ctx, &format!("rest_after_insert_{}", self.post_type), &[post.as_ref().map(|p| json!(p)).unwrap_or(Value::Null), request.summary_value(), json!(true)]);
        rf_models::posts::insert::wp_after_insert_post(ctx, post_id, false, None)?;
        let mut response = self.prepare_item_for_response(ctx, &template, request)?;
        response.set_status(201);
        response.header("Location", rest_url(ctx, &format!("{}/{}/{}", self.namespace, self.rest_base, opt(&template.id))), true);
        Ok(response)
    }

    /// `delete_item()`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let Some(mut template) = get_block_template(ctx, &param(request, "id"), &self.post_type) else { return Self::not_found(ctx) };
        if template.source != "custom" {
            return err("rest_invalid_template", t(ctx, "Templates based on theme files can't be removed."), 400);
        }
        let id = template.wp_id.unwrap_or(0);
        let force = truthy(&request.get_param("force"));
        request.set_param("context", json!("edit"));
        let (ok, response) = if force {
            let previous = self.prepare_item_for_response(ctx, &template, request)?;
            let result = rf_models::posts::delete::wp_delete_post(ctx, id, true)?;
            (result.is_some(), RestResponse::new(json!({"deleted": true, "previous": previous.get_data()})))
        } else {
            if template.status.as_deref() == Some("trash") {
                return err("rest_template_already_trashed", t(ctx, "The template has already been deleted."), 410);
            }
            let result = rf_models::posts::delete::wp_trash_post(ctx, id)?;
            template.status = Some("trash".into());
            (result.is_some(), self.prepare_item_for_response(ctx, &template, request)?)
        };
        if !ok {
            return err("rest_cannot_delete", t(ctx, "The template cannot be deleted."), 500);
        }
        Ok(response)
    }

    /// `prepare_item_for_database( $request )` (`$changes` as a map). `id` is the template
    /// ID of the request (`$request['id']`).
    pub fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest, id: Option<&str>) -> RfResult<Result<Map<String, Value>, WpError>> {
        let template = match id {
            Some(id) if !id.is_empty() => get_block_template(ctx, id, &self.post_type),
            _ => None,
        };
        let mut c = Map::new();
        let mut tax_input = Map::new();
        let mut meta_input: Option<Map<String, Value>> = None;
        match &template {
            None => {
                c.insert("post_type".into(), json!(self.post_type));
                c.insert("post_status".into(), json!("publish"));
                let theme = if request.isset("theme") { request.get_param("theme") } else { json!(rf_theme::get_stylesheet(ctx)) };
                tax_input.insert("wp_theme".into(), theme);
            }
            Some(t) if t.source != "custom" => {
                c.insert("post_name".into(), json!(opt(&t.slug)));
                c.insert("post_type".into(), json!(self.post_type));
                c.insert("post_status".into(), json!("publish"));
                tax_input.insert("wp_theme".into(), json!(opt(&t.theme)));
                meta_input = Some(obj(json!({"origin": t.source})));
            }
            Some(t) => {
                c.insert("post_name".into(), json!(opt(&t.slug)));
                c.insert("ID".into(), json!(t.wp_id.unwrap_or(0)));
                c.insert("post_status".into(), json!("publish"));
            }
        }
        let not_custom = template.as_ref().is_some_and(|t| t.source != "custom");
        if request.isset("content") {
            let content = request.get_param("content");
            if content.is_string() {
                c.insert("post_content".into(), content);
            } else if content.get("raw").is_some_and(|r| !r.is_null()) {
                c.insert("post_content".into(), content["raw"].clone());
            }
        } else if let Some(t) = template.as_ref().filter(|_| not_custom) {
            c.insert("post_content".into(), json!(t.content));
        }
        if request.isset("title") {
            let title = request.get_param("title");
            if title.is_string() {
                c.insert("post_title".into(), title);
            } else if title.get("raw").is_some_and(truthy) {
                c.insert("post_title".into(), title["raw"].clone());
            }
        } else if let Some(t) = template.as_ref().filter(|_| not_custom) {
            c.insert("post_title".into(), json!(t.title));
        }
        if request.isset("description") {
            c.insert("post_excerpt".into(), request.get_param("description"));
        } else if let Some(t) = template.as_ref().filter(|_| not_custom) {
            c.insert("post_excerpt".into(), json!(t.description));
        }
        if self.post_type == "wp_template" && request.isset("is_wp_suggestion") {
            meta_input = Some(obj(json!({"is_wp_suggestion": request.get_param("is_wp_suggestion")})));
        }
        if self.post_type == "wp_template_part" {
            let area = if request.isset("area") {
                Some(rf_theme::block_templates::_filter_block_template_part_area(ctx, &param(request, "area")))
            } else if let Some(a) = template.as_ref().filter(|_| not_custom).and_then(|t| t.area.clone()).filter(|a| !a.is_empty()) {
                Some(rf_theme::block_templates::_filter_block_template_part_area(ctx, &a))
            } else if template.as_ref().and_then(|t| t.area.clone()).unwrap_or_default().is_empty() {
                Some("uncategorized".to_string())
            } else {
                None
            };
            if let Some(a) = area {
                tax_input.insert("wp_template_part_area".into(), json!(a));
            }
        }
        if !tax_input.is_empty() {
            c.insert("tax_input".into(), Value::Object(tax_input));
        }
        if let Some(m) = meta_input {
            c.insert("meta_input".into(), Value::Object(m));
        }
        if request.not_empty("author") {
            let post_author = rf_rest::util::int(&request.get_param("author")).max(0) as u64;
            let current_author = template.as_ref().and_then(|t| t.author.as_ref()).map(rf_rest::util::int).unwrap_or(0).max(0) as u64;
            if ctx.current_user_id() != post_author && current_author != post_author && !rf_rest::controllers::posts::is_user_member_of_blog(ctx, post_author) {
                return Ok(Err(WpError::with_data("rest_invalid_author", t(ctx, "Invalid author ID."), json!({"status": 400}))));
            }
            c.insert("post_author".into(), json!(post_author));
        }
        let tag = format!("rest_pre_insert_{}", self.post_type);
        if has_filter(ctx, &tag) {
            let v = apply_filters(ctx, &tag, Value::Object(c), &[request.summary_value()]);
            if let Some(e) = WpError::from_value(&v) {
                return Ok(Err(e));
            }
            return Ok(Ok(obj(v)));
        }
        Ok(Ok(c))
    }

    /// The `original_source` field (`get_wp_templates_original_source_field()`).
    pub fn original_source(t: &WpBlockTemplate) -> &'static str {
        let ty = t.r#type.as_deref().unwrap_or("");
        if ty == "wp_template" || ty == "wp_template_part" {
            let origin = t.origin.clone().unwrap_or_default();
            if t.has_theme_file.unwrap_or(false) && (origin == "theme" || (origin.is_empty() && (t.source == "theme" || t.source == "custom"))) {
                return "theme";
            }
            if origin == "plugin" {
                return "plugin";
            }
            if !t.has_theme_file.unwrap_or(false) && t.source == "custom" && !t.author.as_ref().is_some_and(truthy) {
                return "site";
            }
        }
        "user"
    }

    /// The `author_text` field (`get_wp_templates_author_text_field()`).
    pub fn author_text(ctx: &Ctx, t: &WpBlockTemplate) -> String {
        match Self::original_source(t) {
            "theme" => {
                let theme = opt(&t.theme);
                let name = to_php_string(&rf_theme::themes::wp_get_theme(ctx, &theme, "").get(ctx, "Name"));
                if name.is_empty() { theme } else { name }
            }
            "plugin" => {
                let plugin = t.plugin.clone().unwrap_or_default();
                if !plugin.is_empty() {
                    for p in crate::plugins::get_plugins(ctx) {
                        let (file, data) = p;
                        if file.split('/').next() == Some(plugin.as_str()) && file != plugin {
                            let name = data.get("Name").map(to_php_string).unwrap_or_default();
                            if !name.is_empty() && rf_core::plugin::is_plugin_active(ctx, &file) {
                                return name;
                            }
                            break;
                        }
                    }
                }
                let basename = format!("{}.php", rf_formatting::sanitize::sanitize_text_field(ctx, &opt(&t.theme)));
                if let Some((_, data)) = crate::plugins::get_plugins(ctx).into_iter().find(|(f, _)| *f == basename)
                    && let Some(n) = data.get("Name")
                {
                    return to_php_string(n);
                }
                t.plugin.clone().unwrap_or_else(|| opt(&t.theme))
            }
            "site" => rf_core::bloginfo::get_bloginfo(ctx, "name", "raw"),
            _ => {
                let id = t.author.as_ref().map(to_php_string).unwrap_or_default();
                match rf_models::users::get_user_by(ctx, "id", &id).ok().flatten() {
                    Some(u) => u.display_name,
                    None => t_unknown(ctx),
                }
            }
        }
    }

    /// `prepare_item_for_response( $template, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, item: &WpBlockTemplate, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        let mut template = item.clone();
        let blocks = rf_blocks::parser::parse_blocks(&template.content);
        let blocks = rf_blocks::patterns::resolve_pattern_blocks(ctx, blocks);
        template.content = rf_blocks::serialize::serialize_blocks(&blocks);
        let fields = self.get_fields_for_response(ctx, request);
        let ty = template.r#type.clone().unwrap_or_default();
        let mut data = Map::new();
        let f = |k: &str| inc(&fields, k);
        if f("id") {
            data.insert("id".into(), json!(template.id));
        }
        if f("theme") {
            data.insert("theme".into(), json!(template.theme));
        }
        if f("content") {
            data.insert("content".into(), json!({}));
        }
        if f("content.raw") {
            set2(&mut data, "content", "raw", json!(template.content));
        }
        if f("content.block_version") {
            set2(&mut data, "content", "block_version", json!(rf_blocks::serialize::block_version(&template.content)));
        }
        if f("slug") {
            data.insert("slug".into(), json!(template.slug));
        }
        if f("source") {
            data.insert("source".into(), json!(template.source));
        }
        if f("origin") {
            data.insert("origin".into(), json!(template.origin));
        }
        if f("type") {
            data.insert("type".into(), json!(template.r#type));
        }
        if f("description") {
            data.insert("description".into(), json!(template.description));
        }
        if f("title") {
            data.insert("title".into(), json!({}));
        }
        if f("title.raw") {
            set2(&mut data, "title", "raw", json!(template.title));
        }
        if f("title.rendered") {
            let rendered = match template.wp_id.filter(|w| *w > 0) {
                Some(w) => apply_filters(ctx, "the_title", json!(template.title), &[json!(w)]),
                None => json!(template.title),
            };
            set2(&mut data, "title", "rendered", rendered);
        }
        if f("status") {
            data.insert("status".into(), json!(template.status));
        }
        if f("wp_id") {
            data.insert("wp_id".into(), json!(template.wp_id.unwrap_or(0)));
        }
        if f("has_theme_file") {
            data.insert("has_theme_file".into(), json!(template.has_theme_file.unwrap_or(false)));
        }
        if f("is_custom") && ty == "wp_template" {
            data.insert("is_custom".into(), json!(template.is_custom));
        }
        if f("author") {
            data.insert("author".into(), json!(template.author.as_ref().map(rf_rest::util::int).unwrap_or(0)));
        }
        if f("area") && ty == "wp_template_part" {
            data.insert("area".into(), json!(template.area));
        }
        if f("modified") {
            data.insert("modified".into(), rfc3339_or_null(ctx, &opt(&template.modified)));
        }
        if f("date") {
            data.insert("date".into(), rfc3339_or_null(ctx, &opt(&template.date)));
        }
        if f("author_text") {
            data.insert("author_text".into(), json!(Self::author_text(ctx, &template)));
        }
        if f("original_source") {
            data.insert("original_source".into(), json!(Self::original_source(&template)));
        }
        if f("plugin")
            && let Some(reg) = rf_theme::block_templates::get_registered_block_template_by_slug(ctx, &opt(&template.slug))
        {
            data.insert("plugin".into(), json!(reg.plugin));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if f("_links") || f("_embedded") {
            let links = self.prepare_links(ctx, &opt(&template.id))?;
            let self_href = links.get("self").and_then(|s| s.get("href")).map(to_php_string).unwrap_or_default();
            response.add_links(&links);
            if !self_href.is_empty() {
                for rel in self.get_available_actions(ctx) {
                    response.add_link(&rel, &self_href, Map::new());
                }
            }
        }
        Ok(response)
    }

    /// `prepare_links( $id )`.
    pub fn prepare_links(&self, ctx: &Ctx, id: &str) -> RfResult<Map<String, Value>> {
        let mut links = Map::new();
        links.insert("self".into(), link(rest_url(ctx, &format!("/{}/{}/{id}", self.namespace, self.rest_base))));
        links.insert("collection".into(), link(rest_url(ctx, &rf_rest::api::rest_get_route_for_post_type_items(ctx, &self.post_type))));
        links.insert("about".into(), link(rest_url(ctx, &format!("wp/v2/types/{}", self.post_type))));
        if rf_models::post_types::post_type_supports(ctx, &self.post_type, "revisions")
            && let Some(wp_id) = get_block_template(ctx, id, &self.post_type).and_then(|t| t.wp_id).filter(|w| *w > 0)
        {
            let (latest, count) = rf_models::revisions::wp_get_latest_revision_id_and_total_count(ctx, wp_id)?.unwrap_or((0, 0));
            let base = format!("/{}/{}/{id}/revisions", self.namespace, self.rest_base);
            links.insert("version-history".into(), json!({"href": rest_url(ctx, &base), "count": count}));
            if count > 0 {
                links.insert("predecessor-version".into(), json!({"href": rest_url(ctx, &format!("{base}/{latest}")), "id": latest}));
            }
        }
        Ok(links)
    }

    /// `get_available_actions()`.
    pub fn get_available_actions(&self, ctx: &Ctx) -> Vec<String> {
        let mut rels = Vec::new();
        if let Some(pt) = rf_models::post_types::get_post_type_object(ctx, &self.post_type)
            && can(ctx, pt.cap_of("publish_posts"))
        {
            rels.push("https://api.w.org/action-publish".to_string());
        }
        if can(ctx, "unfiltered_html") {
            rels.push("https://api.w.org/action-unfiltered-html".to_string());
        }
        rels
    }
}

/// `false !== mysql_to_rfc3339( $date ) ? ... : null`.
fn rfc3339_or_null(ctx: &Ctx, date: &str) -> Value {
    match rf_rest::util::mysql_to_rfc3339(ctx, date) {
        Value::Bool(false) => Value::Null,
        v => v,
    }
}

fn t_unknown(ctx: &Ctx) -> String {
    t(ctx, "Unknown author")
}

pub(crate) fn slash_value(v: &Value) -> Value {
    match v {
        Value::String(s) => json!(rf_formatting::escape::wp_slash(s)),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), slash_value(v))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(slash_value).collect()),
        o => o.clone(),
    }
}

/// `WP_REST_Templates_Controller` as the parent controller of the native revisions /
/// autosaves controllers.
pub struct TemplatesParent(pub Rc<TemplatesController>);

impl ParentController for TemplatesParent {
    fn get_item_schema(&self, ctx: &Ctx) -> Value {
        RestController::get_item_schema(&*self.0, ctx)
    }
    fn get_endpoint_args_for_item_schema(&self, ctx: &Ctx, method: &str) -> indexmap::IndexMap<String, RestArg> {
        args_from_value(&Value::Object(RestController::get_endpoint_args_for_item_schema(&*self.0, ctx, method)), None)
    }
    fn update_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.0.update_item_permissions_check(ctx, request)
    }
    fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Result<Map<String, Value>, WpError>> {
        let id = ctx.st::<TemplateIdStash>().borrow().0.clone().unwrap_or_else(|| param(request, "id"));
        self.0.prepare_item_for_database(ctx, request, Some(&id))
    }
}

// ---------------------------------------------------------------------------------------
// Revisions and autosaves
// ---------------------------------------------------------------------------------------

/// Resolve a template ID to its post (`WP_REST_Template_Revisions_Controller::get_parent()`).
fn template_parent(ctx: &Ctx, post_type: &str, id: &str) -> RfResult<Post> {
    let Some(template) = get_block_template(ctx, id, post_type) else {
        return err("rest_post_invalid_parent", t(ctx, "Invalid template parent ID."), 404);
    };
    let wp_id = template.wp_id.unwrap_or(0);
    if wp_id == 0 {
        return err("rest_invalid_template", t(ctx, "Templates based on theme files can't have revisions."), 400);
    }
    match rf_models::posts::get_post(ctx, wp_id)? {
        Some(p) => Ok(p),
        None => err("rest_post_invalid_parent", t(ctx, "Invalid template parent ID."), 404),
    }
}

/// Run `f` with the URL param `key` (a template ID) replaced by the template's post ID.
fn with_parent_id<T>(ctx: &Ctx, post_type: &str, request: &RestRequest, key: &str, f: impl FnOnce() -> RfResult<T>) -> RfResult<T> {
    let original = request.get_param(key);
    let parent = template_parent(ctx, post_type, &to_php_string(&original))?;
    request.set_param(key, json!(parent.id));
    ctx.st::<TemplateIdStash>().borrow_mut().0 = Some(to_php_string(&original));
    let r = f();
    ctx.st::<TemplateIdStash>().borrow_mut().0 = None;
    request.set_param(key, original);
    r
}

/// `WP_REST_Template_Revisions_Controller`.
pub struct TemplateRevisionsController {
    pub parent: Rc<TemplatesController>,
    pub native: Rc<RevisionsController>,
    schema: SchemaCache,
}

impl RestController for TemplateRevisionsController {
    fn namespace(&self) -> String {
        self.parent.namespace.clone()
    }
    fn rest_base(&self) -> String {
        "revisions".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut schema = RestController::get_item_schema(&*self.parent, ctx);
        schema["properties"]["parent"] = json!({"description": t(ctx, "The ID for the parent of the revision."), "type": "integer", "context": ["view", "edit", "embed"]});
        schema
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        self.native.get_collection_params(ctx)
    }
}

/// Re-prepare a native revisions / autosaves response whose items carry an `id`.
fn reprepare(
    ctx: &Ctx,
    request: &RestRequest,
    native: impl FnOnce() -> RfResult<RestResponse>,
    mut prepare: impl FnMut(&Post) -> RfResult<RestResponse>,
    collection: bool,
) -> RfResult<RestResponse> {
    if request.is_method("HEAD") {
        return native();
    }
    let mut res = with_params(request, &[("_fields", Some(json!("id")))], native)?;
    let item = |v: &Value, prepare: &mut dyn FnMut(&Post) -> RfResult<RestResponse>| -> RfResult<Option<RestResponse>> {
        let id = v.get("id").map(rf_rest::util::absint).unwrap_or(0);
        match rf_models::posts::get_post(ctx, id)? {
            Some(p) => Ok(Some(prepare(&p)?)),
            None => Ok(None),
        }
    };
    if collection {
        let mut out = Vec::new();
        for v in res.data.as_array().cloned().unwrap_or_default() {
            if let Some(r) = item(&v, &mut prepare)? {
                out.push(rf_rest::controller::prepare_response_for_collection(ctx, &r)?);
            }
        }
        res.data = Value::Array(out);
        Ok(res)
    } else {
        let data = res.data.clone();
        match item(&data, &mut prepare)? {
            Some(mut r) => {
                r.set_status(res.status);
                for (k, v) in &res.headers {
                    r.header(k, v.clone(), true);
                }
                Ok(r)
            }
            None => Ok(res),
        }
    }
}

impl TemplateRevisionsController {
    /// `new WP_REST_Template_Revisions_Controller( $parent_post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> TemplateRevisionsController {
        TemplateRevisionsController {
            parent: Rc::new(TemplatesController::new(ctx, post_type)),
            native: Rc::new(RevisionsController::new(ctx, post_type)),
            schema: SchemaCache::default(),
        }
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let ns = self.namespace();
        let base = self.parent.rest_base.clone();
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx))));
        let mut ra = RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self));
        let (k, a) = template_id_arg(ctx, "parent");
        ra.args.insert(k, a);
        route(ctx, &ns, &format!("/{base}/(?P<parent>{TEMPLATE_ID})/revisions"), ra);
        let eps = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))}))),
            ep(self, DELETABLE, Self::delete_item, Self::delete_item_permissions_check).args(args(
                json!({"force": {"type": "boolean", "default": false, "description": t(ctx, "Required to be true, as revisions do not support trashing.")}}),
            )),
        ];
        let mut ra = RouteArgs::new(eps).schema_rc(public_schema_cb(self));
        let (k, a) = template_id_arg(ctx, "parent");
        ra.args.insert(k, a);
        ra.args.insert("id".into(), RestArg::new(json!({"description": t(ctx, "Unique identifier for the revision."), "type": "integer"})));
        route(ctx, &ns, &format!("/{base}/(?P<parent>{TEMPLATE_ID})/revisions/(?P<id>[\\d]+)"), ra);
    }

    fn pt(&self) -> &str {
        &self.parent.post_type
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        with_parent_id(ctx, self.pt(), request, "parent", || self.native.get_items_permissions_check(ctx, request))
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.get_items_permissions_check(ctx, request)
    }

    /// `delete_item_permissions_check()`.
    pub fn delete_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let parent = template_parent(ctx, self.pt(), &param(request, "parent"))?;
        if !can_id(ctx, "delete_post", parent.id) {
            return err("rest_cannot_delete", t(ctx, "Sorry, you are not allowed to delete revisions of this post."), auth_code(ctx));
        }
        self.native.get_revision(ctx, &request.get_param("id"))?;
        if !can(ctx, "edit_theme_options") {
            return err("rest_cannot_delete", t(ctx, "Sorry, you are not allowed to delete this revision."), auth_code(ctx));
        }
        Ok(true)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let mut res = reprepare(
            ctx,
            request,
            || with_parent_id(ctx, self.pt(), request, "parent", || self.native.get_items(ctx, request)),
            |p| self.prepare_item_for_response(ctx, p, request),
            true,
        )?;
        // PHP builds the pagination base with `%d` of the template ID (0).
        if let Some(Value::String(l)) = res.headers.get("Link").cloned()
            && let Ok(parent) = template_parent(ctx, self.pt(), &param(request, "parent"))
        {
            let from = format!("/{}/{}/revisions", self.parent.rest_base, parent.id);
            let to = format!("/{}/0/revisions", self.parent.rest_base);
            res.header("Link", json!(l.replace(&from, &to).replace(&rf_core::util::urlencode(&from), &rf_core::util::urlencode(&to))), true);
        }
        Ok(res)
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        reprepare(
            ctx,
            request,
            || with_parent_id(ctx, self.pt(), request, "parent", || self.native.get_item(ctx, request)),
            |p| self.prepare_item_for_response(ctx, p, request),
            false,
        )
    }

    /// `delete_item()`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let revision = self.native.get_revision(ctx, &request.get_param("id"))?;
        let previous = if truthy(&request.get_param("force")) { Some(self.prepare_item_for_response(ctx, &revision, request)?) } else { None };
        let mut res = with_parent_id(ctx, self.pt(), request, "parent", || self.native.delete_item(ctx, request))?;
        if let Some(p) = previous {
            res.data = json!({"deleted": true, "previous": p.get_data()});
        }
        Ok(res)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, item: &Post, request: &RestRequest) -> RfResult<RestResponse> {
        prepare_template_revision(ctx, self, &self.parent, item, request, "revisions")
    }
}

fn prepare_template_revision<C: RestController>(ctx: &Ctx, me: &C, parent: &TemplatesController, item: &Post, request: &RestRequest, rest_base: &str) -> RfResult<RestResponse> {
    let template = rf_theme::block_templates::_build_block_template_result_from_post(ctx, item).unwrap_or_default();
    let response = parent.prepare_item_for_response(ctx, &template, request)?;
    if request.is_method("HEAD") {
        return Ok(response);
    }
    let fields = me.get_fields_for_response(ctx, request);
    let mut data = obj(response.get_data().clone());
    if fields.iter().any(|f| f == "parent") {
        data.insert("parent".into(), json!(item.post_parent));
    }
    let data = me.filter_response_by_context(ctx, Value::Object(data), &context_of(request));
    let mut response = RestResponse::new(data);
    if inc(&fields, "_links") || inc(&fields, "_embedded") {
        let id = opt(&template.id);
        let mut links = Map::new();
        links.insert("self".into(), link(rest_url(ctx, &format!("/{}/{}/{id}/{rest_base}/{}", parent.namespace, parent.rest_base, template.wp_id.unwrap_or(0)))));
        links.insert("parent".into(), link(rest_url(ctx, &format!("/{}/{}/{id}", parent.namespace, parent.rest_base))));
        response.add_links(&links);
    }
    Ok(response)
}

/// `WP_REST_Template_Autosaves_Controller`.
pub struct TemplateAutosavesController {
    pub parent: Rc<TemplatesController>,
    pub revisions: Rc<TemplateRevisionsController>,
    pub native: Rc<AutosavesController>,
    schema: SchemaCache,
}

impl RestController for TemplateAutosavesController {
    fn namespace(&self) -> String {
        self.parent.namespace.clone()
    }
    fn rest_base(&self) -> String {
        "autosaves".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        RestController::get_item_schema(&*self.revisions, ctx)
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        self.native.get_collection_params(ctx)
    }
}

impl TemplateAutosavesController {
    /// `new WP_REST_Template_Autosaves_Controller( $parent_post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> TemplateAutosavesController {
        TemplateAutosavesController {
            parent: Rc::new(TemplatesController::new(ctx, post_type)),
            revisions: Rc::new(TemplateRevisionsController::new(ctx, post_type)),
            native: Rc::new(AutosavesController::new(ctx, post_type)),
            schema: SchemaCache::default(),
        }
    }

    fn pt(&self) -> &str {
        &self.parent.post_type
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let ns = self.namespace();
        let base = self.parent.rest_base.clone();
        let eps = vec![
            ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx)))),
            ep(self, CREATABLE, Self::create_item, Self::create_item_permissions_check).args(args(Value::Object(RestController::get_endpoint_args_for_item_schema(&*self.parent, ctx, EDITABLE)))),
        ];
        let mut ra = RouteArgs::new(eps).schema_rc(public_schema_cb(self));
        let (k, a) = template_id_arg(ctx, "id");
        ra.args.insert(k, a);
        route(ctx, &ns, &format!("/{base}/(?P<id>{TEMPLATE_ID})/autosaves"), ra);
        let e = ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))})));
        let mut ra = RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self));
        let (k, a) = template_id_arg(ctx, "parent");
        ra.args.insert(k, a);
        ra.args.insert("id".into(), RestArg::new(json!({"description": t(ctx, "The ID for the autosave."), "type": "integer"})));
        route(ctx, &ns, &format!("/{base}/(?P<parent>{TEMPLATE_ID})/autosaves/(?P<id>[\\d]+)"), ra);
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        with_parent_id(ctx, self.pt(), request, "id", || self.native.get_items_permissions_check(ctx, request))
    }

    /// `create_item_permissions_check()`.
    pub fn create_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if !request.not_empty("id") {
            return err("rest_post_invalid_id", t(ctx, "Invalid item ID."), 404);
        }
        self.parent.update_item_permissions_check(ctx, request)
    }

    /// `get_item_permissions_check()` (`$this->revisions_controller`'s).
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.revisions.get_item_permissions_check(ctx, request)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        reprepare(
            ctx,
            request,
            || with_parent_id(ctx, self.pt(), request, "id", || self.native.get_items(ctx, request)),
            |p| self.prepare_item_for_response(ctx, p, request),
            true,
        )
    }

    /// `create_item()`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        reprepare(
            ctx,
            request,
            || with_parent_id(ctx, self.pt(), request, "id", || self.native.create_item(ctx, request)),
            |p| self.prepare_item_for_response(ctx, p, request),
            false,
        )
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let parent = template_parent(ctx, self.pt(), &param(request, "parent"))?;
        let Some(autosave) = rf_models::revisions::wp_get_post_autosave(ctx, parent.id, 0)? else {
            return err("rest_post_no_autosave", t(ctx, "There is no autosave revision for this template."), 404);
        };
        self.prepare_item_for_response(ctx, &autosave, request)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, item: &Post, request: &RestRequest) -> RfResult<RestResponse> {
        prepare_template_revision(ctx, self, &self.parent, item, request, "autosaves")
    }
}
