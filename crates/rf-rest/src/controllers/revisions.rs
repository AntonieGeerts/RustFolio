//! `WP_REST_Revisions_Controller` (class-wp-rest-revisions-controller.php).

use crate::api::{
    rest_authorization_required_code, rest_get_route_for_post, rest_is_field_included,
};
use crate::controller::{RestController, SchemaCache, context_of, rest_error, wp_err};
use crate::fields::MetaFields;
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{
    DELETABLE, READABLE, RestArg, RestEndpoint, RouteArgs, SchemaCallback, args_from_value,
};
use crate::util::{int, post_hook_value, sprintf, tr};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::Post;
use rf_models::capabilities::current_user_can;
use std::rc::Rc;

use super::posts::PostsController;

/// What the revisions and autosaves controllers use of `$post_type_object->get_rest_controller()`.
///
/// Native for `WP_REST_Posts_Controller` and its natively ported subclasses; a parent
/// controller class served by a bridge (e.g. `WP_REST_Menu_Items_Controller`) is provided
/// through [`crate::bridges::RestBridges::parent_controllers`].
pub trait ParentController {
    /// `get_item_schema()`.
    fn get_item_schema(&self, ctx: &Ctx) -> Value;
    /// `get_endpoint_args_for_item_schema( $method )`, with the class' named callbacks resolved.
    fn get_endpoint_args_for_item_schema(
        &self,
        ctx: &Ctx,
        method: &str,
    ) -> IndexMap<String, RestArg>;
    /// `update_item_permissions_check( $request )`.
    fn update_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool>;
    /// `prepare_item_for_database( $request )` (the `stdClass` as a map, or a `WP_Error`).
    fn prepare_item_for_database(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<Result<Map<String, Value>, WpError>>;
}

/// The native parent controller.
pub struct NativeParent(pub Rc<PostsController>);

impl ParentController for NativeParent {
    fn get_item_schema(&self, ctx: &Ctx) -> Value {
        RestController::get_item_schema(&*self.0, ctx)
    }
    fn get_endpoint_args_for_item_schema(
        &self,
        ctx: &Ctx,
        method: &str,
    ) -> IndexMap<String, RestArg> {
        self.0
            .args(RestController::get_endpoint_args_for_item_schema(
                &*self.0, ctx, method,
            ))
    }
    fn update_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.0.update_item_permissions_check(ctx, request)
    }
    fn prepare_item_for_database(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<Result<Map<String, Value>, WpError>> {
        self.0.prepare_item_for_database(ctx, request)
    }
}

/// `$post_type_object->get_rest_controller()` (or `new WP_REST_Posts_Controller()`), as a
/// [`ParentController`]: a bridge registered for the post type's `rest_controller_class`
/// wins over the native posts controller.
pub fn parent_controller_for(ctx: &Ctx, post_type: &str) -> Rc<dyn ParentController> {
    let class = rf_models::post_types::get_post_type_object(ctx, post_type)
        .map(|p| p.rest_controller_class.clone())
        .unwrap_or_default();
    if let Some(f) = ctx
        .reg::<crate::bridges::RestBridges>()
        .and_then(|b| b.parent_controllers.get(&class).cloned())
    {
        return f(ctx, post_type);
    }
    let native = super::posts_controller_for(ctx, post_type)
        .unwrap_or_else(|| PostsController::new(ctx, post_type));
    Rc::new(NativeParent(Rc::new(native)))
}

/// `WP_REST_Revisions_Controller`.
pub struct RevisionsController {
    /// `$parent_post_type`.
    pub parent_post_type: String,
    /// `$parent_controller` (the parent post type's REST controller).
    pub parent_controller: Rc<dyn ParentController>,
    /// A native posts controller of the parent type (named arg callbacks of the collection).
    posts: Rc<PostsController>,
    /// `$parent_base`.
    pub parent_base: String,
    /// `$namespace`.
    pub namespace: String,
    /// `$meta` (`WP_REST_Post_Meta_Fields` of the parent post type).
    pub meta: MetaFields,
    schema: SchemaCache,
}

fn set_sub(data: &mut Map<String, Value>, key: &str, sub: &str, v: Value) {
    let e = data.entry(key.to_string()).or_insert_with(|| json!({}));
    if !e.is_object() {
        *e = json!({});
    }
    e[sub] = v;
}

impl RestController for RevisionsController {
    fn namespace(&self) -> String {
        self.namespace.clone()
    }
    fn rest_base(&self) -> String {
        "revisions".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        let mut schema = json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": format!("{}-revision", self.parent_post_type),
            "type": "object",
            "properties": {
                "author": {"description": t("The ID for the author of the revision."), "type": "integer", "context": ["view", "edit", "embed"]},
                "date": {"description": t("The date the revision was published, in the site's timezone."), "type": "string", "format": "date-time", "context": ["view", "edit", "embed"]},
                "date_gmt": {"description": t("The date the revision was published, as GMT."), "type": "string", "format": "date-time", "context": ["view", "edit"]},
                "guid": {"description": t("GUID for the revision, as it exists in the database."), "type": "string", "context": ["view", "edit"]},
                "id": {"description": t("Unique identifier for the revision."), "type": "integer", "context": ["view", "edit", "embed"]},
                "modified": {"description": t("The date the revision was last modified, in the site's timezone."), "type": "string", "format": "date-time", "context": ["view", "edit"]},
                "modified_gmt": {"description": t("The date the revision was last modified, as GMT."), "type": "string", "format": "date-time", "context": ["view", "edit"]},
                "parent": {"description": t("The ID for the parent of the revision."), "type": "integer", "context": ["view", "edit", "embed"]},
                "slug": {"description": t("An alphanumeric identifier for the revision unique to its type."), "type": "string", "context": ["view", "edit", "embed"]}
            }
        });
        let parent_schema = self.parent_controller.get_item_schema(ctx);
        for f in ["title", "content", "excerpt", "guid"] {
            if let Some(p) = parent_schema
                .pointer(&format!("/properties/{f}"))
                .filter(|v| truthy(v))
            {
                schema["properties"][f] = p.clone();
            }
        }
        schema["properties"]["meta"] = self.meta.get_field_schema(ctx);
        schema
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut q = crate::controller::base_collection_params(self, ctx);
        if let Some(Value::Object(c)) = q.get_mut("context") {
            c.insert("default".into(), json!("view"));
        }
        if let Some(Value::Object(p)) = q.get_mut("per_page") {
            p.shift_remove("default");
        }
        let t = |s: &str| tr(ctx, s);
        q.insert("exclude".into(), json!({"description": t("Ensure result set excludes specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        q.insert("include".into(), json!({"description": t("Limit result set to specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        q.insert("offset".into(), json!({"description": t("Offset the result set by a specific number of items."), "type": "integer"}));
        q.insert("order".into(), json!({"description": t("Order sort attribute ascending or descending."), "type": "string", "default": "desc", "enum": ["asc", "desc"]}));
        q.insert(
            "orderby".into(),
            json!({"description": t("Sort collection by object attribute."), "type": "string", "default": "date",
                   "enum": ["date", "id", "include", "relevance", "slug", "include_slugs", "title"]}),
        );
        q
    }
}

impl RevisionsController {
    /// `new WP_REST_Revisions_Controller( $parent_post_type )`.
    pub fn new(ctx: &Ctx, parent_post_type: &str) -> RevisionsController {
        let parent_controller = parent_controller_for(ctx, parent_post_type);
        let posts = Rc::new(PostsController::new(ctx, parent_post_type));
        let pto = rf_models::post_types::get_post_type_object(ctx, parent_post_type);
        let parent_base = pto
            .filter(|p| !p.rest_base.is_empty())
            .map(|p| p.rest_base.clone())
            .unwrap_or_else(|| parent_post_type.to_string());
        let namespace = pto
            .filter(|p| !p.rest_namespace.is_empty())
            .map(|p| p.rest_namespace.clone())
            .unwrap_or_else(|| "wp/v2".into());
        RevisionsController {
            parent_post_type: parent_post_type.to_string(),
            parent_controller,
            posts,
            parent_base,
            namespace,
            meta: MetaFields::post(parent_post_type),
            schema: SchemaCache::default(),
        }
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema_cb = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as SchemaCallback
        };
        let parent_arg = json!({"description": tr(ctx, "The ID for the parent of the revision."), "type": "integer"});
        let (c1, c2) = (self.clone(), self.clone());
        let ep = RestEndpoint::new(READABLE)
            .callback(move |ctx, r| c1.get_items(ctx, r))
            .permission(move |ctx, r| c2.get_items_permissions_check(ctx, r))
            .args(args_from_value(
                &Value::Object(self.get_collection_params(ctx)),
                Some(&self.posts.resolver()),
            ));
        let mut ra = RouteArgs::new(vec![ep]).schema_rc(schema_cb.clone());
        ra.args = args_from_value(&json!({"parent": parent_arg}), None);
        crate::api::register_rest_route(
            ctx,
            &self.namespace,
            &format!("/{}/(?P<parent>[\\d]+)/revisions", self.parent_base),
            ra,
            false,
        );

        let c = (self.clone(), self.clone(), self.clone(), self.clone());
        let eps = vec![
            RestEndpoint::new(READABLE)
                .callback(move |ctx, r| c.0.get_item(ctx, r))
                .permission(move |ctx, r| c.1.get_item_permissions_check(ctx, r))
                .args_value(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))})),
            RestEndpoint::new(DELETABLE)
                .callback(move |ctx, r| c.2.delete_item(ctx, r))
                .permission(move |ctx, r| c.3.delete_item_permissions_check(ctx, r))
                .args_value(json!({"force": {"type": "boolean", "default": false,
                    "description": tr(ctx, "Required to be true, as revisions do not support trashing.")}})),
        ];
        let mut ra = RouteArgs::new(eps).schema_rc(schema_cb);
        ra.args = args_from_value(
            &json!({"parent": parent_arg, "id": {"description": tr(ctx, "Unique identifier for the revision."), "type": "integer"}}),
            None,
        );
        crate::api::register_rest_route(
            ctx,
            &self.namespace,
            &format!(
                "/{}/(?P<parent>[\\d]+)/revisions/(?P<id>[\\d]+)",
                self.parent_base
            ),
            ra,
            false,
        );
    }

    /// `get_parent( $parent_post_id )`.
    pub fn get_parent(&self, ctx: &Ctx, parent_post_id: &Value) -> RfResult<Post> {
        let id = int(parent_post_id);
        let err = || {
            rest_error(
                "rest_post_invalid_parent",
                tr(ctx, "Invalid post parent ID."),
                404,
            )
        };
        if id <= 0 {
            return err();
        }
        match rf_models::posts::get_post(ctx, id as u64)? {
            Some(p) if p.id != 0 && p.post_type == self.parent_post_type => Ok(p),
            _ => err(),
        }
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let parent = self.get_parent(ctx, &request.get_param("parent"))?;
        if !current_user_can(ctx, "edit_post", &[json!(parent.id)]) {
            return rest_error(
                "rest_cannot_read",
                tr(
                    ctx,
                    "Sorry, you are not allowed to view revisions of this post.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `get_revision( $id )`.
    pub fn get_revision(&self, ctx: &Ctx, id: &Value) -> RfResult<Post> {
        let id = int(id);
        let err = || rest_error("rest_post_invalid_id", tr(ctx, "Invalid revision ID."), 404);
        if id <= 0 {
            return err();
        }
        match rf_models::posts::get_post(ctx, id as u64)? {
            Some(p) if p.id != 0 && p.post_type == "revision" => Ok(p),
            _ => err(),
        }
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let parent = self.get_parent(ctx, &request.get_param("parent"))?;
        let orderby = request.get_param("orderby");
        if truthy(&orderby)
            && orderby.as_str() == Some("relevance")
            && !truthy(&request.get_param("search"))
        {
            return rest_error(
                "rest_no_search_term_defined",
                tr(
                    ctx,
                    "You need to define a search term to order by relevance.",
                ),
                400,
            );
        }
        if truthy(&orderby)
            && orderby.as_str() == Some("include")
            && !truthy(&request.get_param("include"))
        {
            return rest_error(
                "rest_orderby_include_missing_include",
                tr(
                    ctx,
                    "You need to define an include parameter to order by include.",
                ),
                400,
            );
        }
        let is_head = request.is_method("HEAD");
        let (revisions, total, max_pages, page): (Vec<Post>, u64, u64, i64);
        if rf_models::revisions::wp_revisions_enabled(ctx, &parent) {
            let registered = self.get_collection_params(ctx);
            let mut args = Map::new();
            args.insert("post_parent".into(), json!(parent.id));
            args.insert("post_type".into(), json!("revision"));
            args.insert("post_status".into(), json!("inherit"));
            args.insert("posts_per_page".into(), json!(-1));
            args.insert("orderby".into(), json!("date ID"));
            args.insert("order".into(), json!("DESC"));
            args.insert("suppress_filters".into(), json!(true));
            for (api, wp) in [
                ("exclude", "post__not_in"),
                ("include", "post__in"),
                ("offset", "offset"),
                ("order", "order"),
                ("orderby", "orderby"),
                ("page", "paged"),
                ("per_page", "posts_per_page"),
                ("search", "s"),
            ] {
                if registered.contains_key(api) && request.isset(api) {
                    args.insert(wp.into(), request.get_param(api));
                }
            }
            if args.get("orderby").and_then(Value::as_str) == Some("date") {
                args.insert("orderby".into(), json!("date ID"));
            }
            if is_head {
                args.insert("fields".into(), json!("ids"));
                args.insert("update_post_term_cache".into(), json!(false));
                args.insert("update_post_meta_cache".into(), json!(false));
            }
            let filtered = apply_filters(
                ctx,
                "rest_revision_query",
                Value::Object(args),
                &[request.summary_value()],
            );
            let args = match filtered {
                Value::Object(m) => m,
                Value::Array(a) if a.is_empty() => Map::new(),
                Value::Array(a) => a
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| (i.to_string(), v))
                    .collect(),
                _ => Map::new(),
            };
            let mut query_args = self.prepare_items_query(ctx, args, request);
            let qr = super::posts_query::query(ctx, &query_args)?;
            let offset = query_args.get("offset").map(int).unwrap_or(0);
            page = query_args.get("paged").map(int).unwrap_or(0);
            let mut total_revisions = qr.found_posts;
            if total_revisions < 1 {
                query_args.shift_remove("paged");
                query_args.shift_remove("offset");
                query_args.insert("fields".into(), json!("ids"));
                query_args.insert("posts_per_page".into(), json!(1));
                query_args.insert("update_post_meta_cache".into(), json!(false));
                query_args.insert("update_post_term_cache".into(), json!(false));
                total_revisions = super::posts_query::query(ctx, &query_args)?.found_posts;
            }
            let mp = if qr.posts_per_page > 0 {
                total_revisions.div_ceil(qr.posts_per_page as u64)
            } else if total_revisions > 0 {
                1
            } else {
                0
            };
            if total_revisions > 0 {
                if offset >= total_revisions as i64 {
                    return rest_error(
                        "rest_revision_invalid_offset_number",
                        tr(
                            ctx,
                            "The offset number requested is larger than or equal to the number of available revisions.",
                        ),
                        400,
                    );
                } else if offset == 0 && page > mp as i64 {
                    return rest_error(
                        "rest_revision_invalid_page_number",
                        tr(
                            ctx,
                            "The page number requested is larger than the number of pages available.",
                        ),
                        400,
                    );
                }
            }
            revisions = if is_head {
                vec![]
            } else if qr.posts.is_empty() && !qr.ids.is_empty() {
                let mut v = Vec::new();
                for id in &qr.ids {
                    if let Some(p) = rf_models::posts::get_post(ctx, *id)? {
                        v.push(p);
                    }
                }
                v
            } else {
                qr.posts
            };
            total = total_revisions;
            max_pages = mp;
        } else {
            revisions = vec![];
            total = 0;
            max_pages = 0;
            page = int(&request.get_param("page"));
        }
        let mut response = if !is_head {
            let mut data = Vec::new();
            for r in &revisions {
                let item = self.prepare_item_for_response(ctx, r, request)?;
                data.push(self.prepare_response_for_collection(ctx, &item)?);
            }
            RestResponse::new(Value::Array(data))
        } else {
            RestResponse::new(json!([]))
        };
        response.header("X-WP-Total", json!(total), true);
        response.header("X-WP-TotalPages", json!(max_pages), true);
        let params = request.get_query_params();
        let base_path = rf_core::links::rest_url(
            ctx,
            &format!(
                "{}/{}/{}/revisions",
                self.namespace,
                self.parent_base,
                int(&request.get_param("parent"))
            ),
        );
        let base = crate::util::add_query_args(
            &crate::util::to_map(&crate::util::urlencode_deep(&Value::Object(params))),
            &base_path,
        );
        if page > 1 {
            let prev = (page - 1).min(max_pages as i64);
            response.link_header(
                "prev",
                &crate::util::add_query_arg("page", &prev.to_string(), &base),
                &[],
            );
        }
        if (max_pages as i64) > page {
            response.link_header(
                "next",
                &crate::util::add_query_arg("page", &(page + 1).to_string(), &base),
                &[],
            );
        }
        Ok(response)
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.get_items_permissions_check(ctx, request)
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let parent = self.get_parent(ctx, &request.get_param("parent"))?;
        let revision = self.get_revision(ctx, &request.get_param("id"))?;
        if parent.id != revision.post_parent {
            return rest_error(
                "rest_revision_parent_id_mismatch",
                sprintf(
                    &tr(
                        ctx,
                        "The revision does not belong to the specified parent with id of \"%d\"",
                    ),
                    &[&parent.id.to_string()],
                ),
                404,
            );
        }
        self.prepare_item_for_response(ctx, &revision, request)
    }

    /// `delete_item_permissions_check( $request )`.
    pub fn delete_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let parent = self.get_parent(ctx, &request.get_param("parent"))?;
        if !current_user_can(ctx, "delete_post", &[json!(parent.id)]) {
            return rest_error(
                "rest_cannot_delete",
                tr(
                    ctx,
                    "Sorry, you are not allowed to delete revisions of this post.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        let revision = self.get_revision(ctx, &request.get_param("id"))?;
        if !self.get_items_permissions_check(ctx, request)? {
            return Ok(false);
        }
        if !current_user_can(ctx, "delete_post", &[json!(revision.id)]) {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "Sorry, you are not allowed to delete this revision."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let revision = self.get_revision(ctx, &request.get_param("id"))?;
        let force = request.isset("force") && truthy(&request.get_param("force"));
        if !force {
            return rest_error(
                "rest_trash_not_supported",
                sprintf(
                    &tr(
                        ctx,
                        "Revisions do not support trashing. Set '%s' to delete.",
                    ),
                    &["force=true"],
                ),
                501,
            );
        }
        let previous = self.prepare_item_for_response(ctx, &revision, request)?;
        let result = rf_models::posts::wp_delete_post(
            ctx,
            crate::util::absint(&request.get_param("id")),
            true,
        )?;
        let result_v = result
            .as_ref()
            .map(post_hook_value)
            .unwrap_or(Value::Bool(false));
        do_action(
            ctx,
            "rest_delete_revision",
            &[result_v, request.summary_value()],
        );
        if result.is_none() {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "The post cannot be deleted."),
                500,
            );
        }
        Ok(RestResponse::new(
            json!({"deleted": true, "previous": previous.data}),
        ))
    }

    /// `prepare_items_query( $prepared_args, $request )`.
    pub fn prepare_items_query(
        &self,
        ctx: &Ctx,
        prepared: Map<String, Value>,
        request: &RestRequest,
    ) -> Map<String, Value> {
        let mut query_args = Map::new();
        for (key, value) in prepared {
            let tag = format!("rest_query_var-{key}");
            let v = if has_filter(ctx, &tag) {
                apply_filters(ctx, &tag, value, &[])
            } else {
                value
            };
            query_args.insert(key, v);
        }
        if query_args.contains_key("orderby") && request.isset("orderby") {
            let mapped = match request.param_str("orderby").as_str() {
                "id" => Some("ID"),
                "include" => Some("post__in"),
                "slug" => Some("post_name"),
                "include_slugs" => Some("post_name__in"),
                _ => None,
            };
            if let Some(m) = mapped {
                query_args.insert("orderby".into(), json!(m));
            }
        }
        query_args
    }

    /// `prepare_date_response( $date_gmt, $date )` (revisions variant: the zero GMT date
    /// always gives `null`).
    pub fn prepare_date_response(ctx: &Ctx, date_gmt: &str, date: Option<&str>) -> Value {
        if date_gmt == "0000-00-00 00:00:00" {
            return Value::Null;
        }
        crate::util::mysql_to_rfc3339(ctx, date.unwrap_or(date_gmt))
    }

    /// `prepare_excerpt_response( $excerpt, $post )`.
    pub fn prepare_excerpt_response(ctx: &Ctx, excerpt: &str) -> String {
        let e = apply_filters(ctx, "the_excerpt", json!(excerpt), &[]);
        if !truthy(&e) {
            String::new()
        } else {
            to_php_string(&e)
        }
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        crate::bridges::setup_postdata(ctx, Some(post));
        let r = self.prepare_item_inner(ctx, post, request);
        // restore_post_data(): no previous global post in a REST request → wp_reset_postdata().
        crate::bridges::setup_postdata(ctx, None);
        r
    }

    fn prepare_item_inner(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let filter = |mut r: RestResponse| -> RestResponse {
            if has_filter(ctx, "rest_prepare_revision") {
                let v = apply_filters(
                    ctx,
                    "rest_prepare_revision",
                    r.to_value(),
                    &[post_hook_value(post), request.summary_value()],
                );
                r.update_from_value(v);
            }
            r
        };
        if request.is_method("HEAD") {
            return Ok(filter(RestResponse::new(json!([]))));
        }
        let fields = self.get_fields_for_response(ctx, request);
        let has = |f: &str| fields.iter().any(|x| x == f);
        let inc = |f: &str| rest_is_field_included(f, &fields);
        let mut data = Map::new();
        if has("author") {
            data.insert("author".into(), json!(post.post_author));
        }
        if has("date") {
            data.insert(
                "date".into(),
                Self::prepare_date_response(ctx, &post.post_date_gmt, Some(&post.post_date)),
            );
        }
        if has("date_gmt") {
            data.insert(
                "date_gmt".into(),
                Self::prepare_date_response(ctx, &post.post_date_gmt, None),
            );
        }
        if has("id") {
            data.insert("id".into(), json!(post.id));
        }
        if has("modified") {
            data.insert(
                "modified".into(),
                Self::prepare_date_response(
                    ctx,
                    &post.post_modified_gmt,
                    Some(&post.post_modified),
                ),
            );
        }
        if has("modified_gmt") {
            data.insert(
                "modified_gmt".into(),
                Self::prepare_date_response(ctx, &post.post_modified_gmt, None),
            );
        }
        if has("parent") {
            data.insert("parent".into(), json!(post.post_parent));
        }
        if has("slug") {
            data.insert("slug".into(), json!(post.post_name));
        }
        if inc("guid") {
            data.insert("guid".into(), json!([]));
        }
        if inc("guid.rendered") {
            set_sub(
                &mut data,
                "guid",
                "rendered",
                json!(apply_filters_str(
                    ctx,
                    "get_the_guid",
                    post.guid.clone(),
                    &[json!(post.id)]
                )),
            );
        }
        if inc("guid.raw") {
            set_sub(&mut data, "guid", "raw", json!(post.guid));
        }
        if inc("title") {
            data.insert("title".into(), json!([]));
        }
        if inc("title.raw") {
            set_sub(&mut data, "title", "raw", json!(post.post_title));
        }
        if inc("title.rendered") {
            set_sub(
                &mut data,
                "title",
                "rendered",
                json!(crate::bridges::get_the_title(ctx, post)),
            );
        }
        if inc("content") {
            data.insert("content".into(), json!([]));
        }
        if inc("content.raw") {
            set_sub(&mut data, "content", "raw", json!(post.post_content));
        }
        if inc("content.rendered") {
            set_sub(
                &mut data,
                "content",
                "rendered",
                json!(apply_filters_str(
                    ctx,
                    "the_content",
                    post.post_content.clone(),
                    &[]
                )),
            );
        }
        if inc("excerpt") {
            data.insert("excerpt".into(), json!([]));
        }
        if inc("excerpt.raw") {
            set_sub(&mut data, "excerpt", "raw", json!(post.post_excerpt));
        }
        if inc("excerpt.rendered") {
            set_sub(
                &mut data,
                "excerpt",
                "rendered",
                json!(Self::prepare_excerpt_response(ctx, &post.post_excerpt)),
            );
        }
        if inc("meta") {
            data.insert("meta".into(), self.meta.get_value(ctx, post.id)?);
        }
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let parent = data
            .get("parent")
            .filter(|v| truthy(v))
            .map(crate::util::absint);
        let mut response = RestResponse::new(data);
        if let Some(p) = parent {
            response.add_link(
                "parent",
                &rf_core::links::rest_url(ctx, &rest_get_route_for_post(ctx, p)),
                Map::new(),
            );
        }
        Ok(filter(response))
    }
}

/// A `WP_Error` result as `Err` (helper for callers holding a `Result<_, WpError>`).
pub fn into_rf<T>(r: Result<T, WpError>) -> RfResult<T> {
    match r {
        Ok(v) => Ok(v),
        Err(e) => wp_err(e),
    }
}
