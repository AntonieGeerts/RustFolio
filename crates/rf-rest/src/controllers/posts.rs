//! `WP_REST_Posts_Controller` (class-wp-rest-posts-controller.php), also used (through
//! [`PostsVariant`]) for `WP_REST_Attachments_Controller` and `WP_REST_Blocks_Controller`.

use crate::api::{
    rest_authorization_required_code, rest_get_route_for_post, rest_get_route_for_post_type_items,
    rest_is_field_included,
};
use crate::controller::{
    RestController, SchemaCache, add_pagination, context_of, rest_error, wp_err,
};
use crate::fields::MetaFields;
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{
    CREATABLE, DELETABLE, EDITABLE, READABLE, RestArg, RestEndpoint, RouteArgs, args_from_value,
};
use crate::util::{array_values, int, post_hook_value, sprintf, to_map, tr, wp_parse_slug_list};
use indexmap::IndexMap;
use rf_core::hooks::{add_filter, apply_filters, do_action, has_filter, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfError, RfResult, Value, WpError, json};
use rf_models::Post;
use rf_models::capabilities::current_user_can;
use std::collections::HashSet;
use std::rc::Rc;

/// Which controller class this instance implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostsVariant {
    /// `WP_REST_Posts_Controller`.
    Posts,
    /// `WP_REST_Attachments_Controller`.
    Attachments,
    /// `WP_REST_Blocks_Controller`.
    Blocks,
}

/// Post IDs whose password check passed in this request (`$password_check_passed`).
#[derive(Default)]
pub struct PasswordCheckPassed(pub HashSet<u64>);

/// `WP_REST_Posts_Controller`.
pub struct PostsController {
    pub post_type: String,
    pub namespace: String,
    pub rest_base: String,
    pub meta: MetaFields,
    pub allow_batch: Value,
    pub variant: PostsVariant,
    schema: SchemaCache,
}

fn pt<'a>(ctx: &'a Ctx, name: &str) -> &'a rf_models::types::PostType {
    rf_models::post_types::get_post_type_object(ctx, name).expect("registered post type")
}

/// Taxonomies of a post type that are shown in REST
/// (`wp_list_filter( get_object_taxonomies( $type, 'objects' ), array( 'show_in_rest' => true ) )`).
pub fn rest_taxonomies(ctx: &Ctx, post_type: &str) -> Vec<Rc<rf_models::types::Taxonomy>> {
    rf_models::taxonomies::get_object_taxonomies_objects(ctx, &[post_type])
        .into_iter()
        .filter(|t| t.show_in_rest)
        .collect()
}

/// `! empty( $tax->rest_base ) ? $tax->rest_base : $tax->name`.
pub fn tax_base(t: &rf_models::types::Taxonomy) -> String {
    if t.rest_base.is_empty() {
        t.name.clone()
    } else {
        t.rest_base.clone()
    }
}

impl RestController for PostsController {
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
        match self.variant {
            PostsVariant::Attachments => crate::controllers::attachments::item_schema(self, ctx),
            PostsVariant::Blocks => crate::controllers::blocks::item_schema(self, ctx),
            PostsVariant::Posts => self.posts_item_schema(ctx),
        }
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        match self.variant {
            PostsVariant::Attachments => {
                crate::controllers::attachments::collection_params(self, ctx)
            }
            _ => self.posts_collection_params(ctx),
        }
    }
    fn filter_response_by_context(&self, ctx: &Ctx, data: Value, context: &str) -> Value {
        let schema = self.get_item_schema(ctx);
        let data = crate::schema::rest_filter_response_by_context(ctx, data, &schema, context);
        match self.variant {
            PostsVariant::Blocks => crate::controllers::blocks::filter_response_by_context(data),
            _ => data,
        }
    }
    fn get_endpoint_args_for_item_schema(&self, ctx: &Ctx, method: &str) -> Map<String, Value> {
        let mut args =
            crate::schema::rest_get_endpoint_args_for_schema(&self.get_item_schema(ctx), method);
        if self.variant == PostsVariant::Attachments && method == CREATABLE {
            crate::controllers::attachments::creatable_extra_args(ctx, &mut args);
        }
        args
    }
}

impl PostsController {
    /// `new WP_REST_Posts_Controller( $post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> PostsController {
        Self::with_variant(ctx, post_type, PostsVariant::Posts)
    }

    /// A controller of the given class for `post_type`.
    pub fn with_variant(ctx: &Ctx, post_type: &str, variant: PostsVariant) -> PostsController {
        let obj = pt(ctx, post_type);
        PostsController {
            post_type: post_type.to_string(),
            namespace: if obj.rest_namespace.is_empty() {
                "wp/v2".into()
            } else {
                obj.rest_namespace.clone()
            },
            rest_base: if obj.rest_base.is_empty() {
                obj.name.clone()
            } else {
                obj.rest_base.clone()
            },
            meta: MetaFields::post(post_type),
            allow_batch: json!({"v1": true}),
            variant,
            schema: SchemaCache::default(),
        }
    }

    /// Resolve the controller's named arg callbacks.
    pub fn resolver(self: &Rc<Self>) -> impl Fn(&str) -> Option<crate::server::ArgCallback> {
        let me = self.clone();
        move |name: &str| -> Option<crate::server::ArgCallback> {
            let c = me.clone();
            Some(match name {
                "WP_REST_Posts_Controller::sanitize_slug" => {
                    Rc::new(move |ctx, v, _, _| Ok(json!(c.sanitize_slug(ctx, &to_php_string(v)))))
                }
                "WP_REST_Posts_Controller::check_status" => {
                    Rc::new(move |ctx, v, r, p| c.check_status(ctx, v, r, p))
                }
                "WP_REST_Posts_Controller::check_template" => {
                    Rc::new(move |ctx, v, r, _| c.check_template(ctx, v, r))
                }
                "WP_REST_Posts_Controller::sanitize_post_statuses" => {
                    Rc::new(move |ctx, v, r, p| c.sanitize_post_statuses(ctx, v, r, p))
                }
                "WP_REST_Meta_Fields::check_meta_is_array" => {
                    Rc::new(|_, v, _, _| Ok(MetaFields::check_meta_is_array(v)))
                }
                "WP_REST_Attachments_Controller::validate_url" => {
                    Rc::new(crate::controllers::attachments::validate_url)
                }
                _ => return None,
            })
        }
    }

    /// `args_from_value()` with this controller's named callbacks.
    pub fn args(self: &Rc<Self>, v: Map<String, Value>) -> IndexMap<String, RestArg> {
        let r = self.resolver();
        args_from_value(&Value::Object(v), Some(&r))
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema_cb = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as crate::server::SchemaCallback
        };
        let mut eps = Vec::new();
        {
            let c1 = self.clone();
            let c2 = self.clone();
            eps.push(
                RestEndpoint::new(READABLE)
                    .callback(move |ctx, r| c1.get_items(ctx, r))
                    .permission(move |ctx, r| c2.get_items_permissions_check(ctx, r))
                    .args(self.args(self.get_collection_params(ctx))),
            );
        }
        if self.variant != PostsVariant::Attachments
            || crate::controllers::attachments::registers_create(ctx)
        {
            let c1 = self.clone();
            let c2 = self.clone();
            eps.push(
                RestEndpoint::new(CREATABLE)
                    .callback(move |ctx, r| c1.dispatch_create(ctx, r))
                    .permission(move |ctx, r| c2.dispatch_create_permissions(ctx, r))
                    .args(self.args(self.get_endpoint_args_for_item_schema(ctx, CREATABLE))),
            );
        }
        let mut ra = RouteArgs::new(eps).schema_rc(schema_cb.clone());
        if self.variant != PostsVariant::Attachments {
            ra = ra.allow_batch(self.allow_batch.clone());
        }
        crate::api::register_rest_route(
            ctx,
            &self.namespace,
            &format!("/{}", self.rest_base),
            ra,
            false,
        );

        let schema = self.get_item_schema(ctx);
        let mut get_item_args = Map::new();
        get_item_args.insert(
            "context".into(),
            self.get_context_param(ctx, json!({"default": "view"})),
        );
        if schema.pointer("/properties/excerpt").is_some() {
            get_item_args.insert(
                "excerpt_length".into(),
                json!({"description": tr(ctx, "Override the default excerpt length."), "type": "integer"}),
            );
        }
        if schema.pointer("/properties/password").is_some() {
            get_item_args.insert(
                "password".into(),
                json!({"description": tr(ctx, "The password for the post if it is password protected."), "type": "string"}),
            );
        }
        let c = (
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
        );
        let mut eps = vec![
            RestEndpoint::new(READABLE)
                .callback(move |ctx, r| c.0.get_item(ctx, r))
                .permission(move |ctx, r| c.1.get_item_permissions_check(ctx, r))
                .args(self.args(get_item_args)),
            RestEndpoint::new(EDITABLE)
                .callback(move |ctx, r| c.2.dispatch_update(ctx, r))
                .permission(move |ctx, r| c.3.update_item_permissions_check(ctx, r))
                .args(self.args(self.get_endpoint_args_for_item_schema(ctx, EDITABLE))),
            RestEndpoint::new(DELETABLE)
                .callback(move |ctx, r| c.4.delete_item(ctx, r))
                .permission(move |ctx, r| c.5.delete_item_permissions_check(ctx, r))
                .args_value(json!({"force": {"type": "boolean", "default": false, "description": tr(ctx, "Whether to bypass Trash and force deletion.")}})),
        ];
        let _ = &mut eps;
        let mut ra = RouteArgs::new(eps).schema_rc(schema_cb);
        ra.args = args_from_value(
            &json!({"id": {"description": tr(ctx, "Unique identifier for the post."), "type": "integer"}}),
            None,
        );
        if self.variant != PostsVariant::Attachments {
            ra = ra.allow_batch(self.allow_batch.clone());
        }
        crate::api::register_rest_route(
            ctx,
            &self.namespace,
            &format!("/{}/(?P<id>[\\d]+)", self.rest_base),
            ra,
            false,
        );
        if self.variant == PostsVariant::Attachments {
            crate::controllers::attachments::register_extra_routes(self, ctx);
        }
    }

    fn dispatch_create(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<RestResponse> {
        match self.variant {
            PostsVariant::Attachments => crate::controllers::attachments::create_item(self, ctx, r),
            _ => self.create_item(ctx, r),
        }
    }

    fn dispatch_update(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<RestResponse> {
        if self.variant != PostsVariant::Attachments {
            return self.update_item(ctx, r);
        }
        if let Some(e) = crate::controllers::attachments::before_update(ctx, r)? {
            return wp_err(e);
        }
        let before = rf_models::posts::get_post(ctx, crate::util::absint(&r.get_param("id")))?;
        let response = self.update_item(ctx, r)?;
        crate::controllers::attachments::after_parent_update(self, ctx, r, before, response)
    }

    fn dispatch_create_permissions(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        match self.variant {
            PostsVariant::Attachments => {
                crate::controllers::attachments::create_item_permissions_check(self, ctx, r)
            }
            _ => self.create_item_permissions_check(ctx, r),
        }
    }

    // -----------------------------------------------------------------------------------
    // Permissions
    // -----------------------------------------------------------------------------------

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let p = pt(ctx, &self.post_type);
        if request.param_str("context") == "edit"
            && !current_user_can(ctx, p.cap_of("edit_posts"), &[])
        {
            return rest_error(
                "rest_forbidden_context",
                tr(
                    ctx,
                    "Sorry, you are not allowed to edit posts in this post type.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// Install the `post_password_required` filter (`check_password_required`).
    pub fn add_password_filter(ctx: &Ctx) {
        add_filter(
            ctx,
            "post_password_required",
            "WP_REST_Posts_Controller::check_password_required",
            10,
            |ctx, v, args| {
                Value::Bool(Self::check_password_required(ctx, truthy(&v), args.first()))
            },
        );
    }

    /// Remove the `post_password_required` filter.
    pub fn remove_password_filter(ctx: &Ctx) {
        remove_filter(
            ctx,
            "post_password_required",
            "WP_REST_Posts_Controller::check_password_required",
            Some(10),
        );
    }

    /// `check_password_required( $required, $post )`.
    pub fn check_password_required(ctx: &Ctx, required: bool, post: Option<&Value>) -> bool {
        if !required {
            return required;
        }
        let id = match post {
            Some(Value::Object(m)) => m.get("ID").map(crate::util::absint).unwrap_or(0),
            Some(v) => crate::util::absint(v),
            None => 0,
        };
        if id == 0 || rf_models::posts::get_post(ctx, id).ok().flatten().is_none() {
            return required;
        }
        if ctx.st::<PasswordCheckPassed>().borrow().0.contains(&id) {
            return false;
        }
        !current_user_can(ctx, "edit_post", &[json!(id)])
    }

    /// `get_post( $id )`.
    pub fn get_post(&self, ctx: &Ctx, id: &Value) -> RfResult<Result<Post, WpError>> {
        let err = WpError::with_data(
            "rest_post_invalid_id",
            tr(ctx, "Invalid post ID."),
            json!({"status": 404}),
        );
        let id = int(id);
        if id <= 0 {
            return Ok(Err(err));
        }
        match rf_models::posts::get_post(ctx, id as u64)? {
            Some(p) if p.id != 0 && p.post_type == self.post_type => Ok(Ok(p)),
            _ => Ok(Err(err)),
        }
    }

    fn get_post_or_err(&self, ctx: &Ctx, id: &Value) -> RfResult<Post> {
        match self.get_post(ctx, id)? {
            Ok(p) => Ok(p),
            Err(e) => wp_err(e),
        }
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let post = self.get_post_or_err(ctx, &request.get_param("id"))?;
        if request.param_str("context") == "edit" && !self.check_update_permission(ctx, &post) {
            return rest_error(
                "rest_forbidden_context",
                tr(ctx, "Sorry, you are not allowed to edit this post."),
                rest_authorization_required_code(ctx),
            );
        }
        if let Some(pw) = request
            .get_query_params()
            .get("password")
            .filter(|v| truthy(v))
            && !crate::util::hash_equals(&post.post_password, &to_php_string(pw))
        {
            return rest_error(
                "rest_post_incorrect_password",
                tr(ctx, "Incorrect post password."),
                403,
            );
        }
        if request.param_str("context") == "edit" {
            Self::add_password_filter(ctx);
        }
        Ok(self.check_read_permission(ctx, &post))
    }

    /// `can_access_password_content( $post, $request )`.
    pub fn can_access_password_content(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
    ) -> bool {
        if post.post_password.is_empty() {
            return false;
        }
        if request.param_str("context") == "edit"
            && current_user_can(ctx, "edit_post", &[json!(post.id)])
        {
            return true;
        }
        let pw = request.get_param("password");
        if !truthy(&pw) {
            return false;
        }
        crate::util::hash_equals(&post.post_password, &to_php_string(&pw))
    }

    /// `create_item_permissions_check( $request )`.
    pub fn create_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        if truthy(&request.get_param("id")) {
            return rest_error(
                "rest_post_exists",
                tr(ctx, "Cannot create existing post."),
                400,
            );
        }
        let p = pt(ctx, &self.post_type);
        let code = rest_authorization_required_code(ctx);
        let author = request.get_param("author");
        if truthy(&author)
            && !Self::is_current_user(ctx, &author)
            && !current_user_can(ctx, p.cap_of("edit_others_posts"), &[])
        {
            return rest_error(
                "rest_cannot_edit_others",
                tr(
                    ctx,
                    "Sorry, you are not allowed to create posts as this user.",
                ),
                code,
            );
        }
        if truthy(&request.get_param("sticky"))
            && (!current_user_can(ctx, p.cap_of("edit_others_posts"), &[])
                || !current_user_can(ctx, p.cap_of("publish_posts"), &[]))
        {
            return rest_error(
                "rest_cannot_assign_sticky",
                tr(ctx, "Sorry, you are not allowed to make posts sticky."),
                code,
            );
        }
        if !current_user_can(ctx, p.cap_of("create_posts"), &[]) {
            return rest_error(
                "rest_cannot_create",
                tr(
                    ctx,
                    "Sorry, you are not allowed to create posts as this user.",
                ),
                code,
            );
        }
        if !self.check_assign_terms_permission(ctx, request)? {
            return rest_error(
                "rest_cannot_assign_term",
                tr(
                    ctx,
                    "Sorry, you are not allowed to assign the provided terms.",
                ),
                code,
            );
        }
        Ok(true)
    }

    /// `get_current_user_id() !== $request['author']` with PHP strict comparison (the
    /// sanitized param is an int).
    fn is_current_user(ctx: &Ctx, author: &Value) -> bool {
        matches!(author, Value::Number(n) if n.as_u64() == Some(ctx.current_user_id()))
    }

    /// `update_item_permissions_check( $request )`.
    pub fn update_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let post = self.get_post_or_err(ctx, &request.get_param("id"))?;
        let p = pt(ctx, &self.post_type);
        let code = rest_authorization_required_code(ctx);
        if !self.check_update_permission(ctx, &post) {
            return rest_error(
                "rest_cannot_edit",
                tr(ctx, "Sorry, you are not allowed to edit this post."),
                code,
            );
        }
        let author = request.get_param("author");
        if truthy(&author)
            && !Self::is_current_user(ctx, &author)
            && !current_user_can(ctx, p.cap_of("edit_others_posts"), &[])
        {
            return rest_error(
                "rest_cannot_edit_others",
                tr(
                    ctx,
                    "Sorry, you are not allowed to update posts as this user.",
                ),
                code,
            );
        }
        if request.isset("sticky")
            && rf_models::posts::is_sticky(ctx, post.id) != truthy(&request.get_param("sticky"))
            && (!current_user_can(ctx, p.cap_of("edit_others_posts"), &[])
                || !current_user_can(ctx, p.cap_of("publish_posts"), &[]))
        {
            return rest_error(
                "rest_cannot_assign_sticky",
                tr(ctx, "Sorry, you are not allowed to make posts sticky."),
                code,
            );
        }
        if !self.check_assign_terms_permission(ctx, request)? {
            return rest_error(
                "rest_cannot_assign_term",
                tr(
                    ctx,
                    "Sorry, you are not allowed to assign the provided terms.",
                ),
                code,
            );
        }
        Ok(true)
    }

    /// `delete_item_permissions_check( $request )`.
    pub fn delete_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let post = self.get_post_or_err(ctx, &request.get_param("id"))?;
        if !self.check_delete_permission(ctx, &post) {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "Sorry, you are not allowed to delete this post."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `check_assign_terms_permission( $request )`.
    pub fn check_assign_terms_permission(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        for t in rest_taxonomies(ctx, &self.post_type) {
            let base = tax_base(&t);
            if !request.isset(&base) {
                continue;
            }
            for term_id in crate::util::to_array_values(&request.get_param(&base)) {
                let id = crate::util::absint(&term_id);
                if rf_models::terms::get_term(ctx, id, &t.name)?.is_none() {
                    continue;
                }
                if !current_user_can(ctx, "assign_term", &[json!(int(&term_id))]) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// `check_is_post_type_allowed( $post_type )`.
    pub fn check_is_post_type_allowed(&self, ctx: &Ctx, post_type: &str) -> bool {
        rf_models::post_types::get_post_type_object(ctx, post_type).is_some_and(|p| p.show_in_rest)
    }

    /// `check_read_permission( $post )`.
    pub fn check_read_permission(&self, ctx: &Ctx, post: &Post) -> bool {
        if self.variant == PostsVariant::Blocks
            && !current_user_can(ctx, "read_post", &[json!(post.id)])
        {
            return false;
        }
        if !self.check_is_post_type_allowed(ctx, &post.post_type) {
            return false;
        }
        if post.post_status == "publish" || current_user_can(ctx, "read_post", &[json!(post.id)]) {
            return true;
        }
        if rf_models::post_types::get_post_status_object(ctx, &post.post_status)
            .is_some_and(|s| s.public)
        {
            return true;
        }
        if post.post_status == "inherit"
            && post.post_parent > 0
            && let Ok(Some(parent)) = rf_models::posts::get_post(ctx, post.post_parent)
        {
            return self.check_read_permission(ctx, &parent);
        }
        post.post_status == "inherit"
    }

    /// `check_update_permission( $post )`.
    pub fn check_update_permission(&self, ctx: &Ctx, post: &Post) -> bool {
        self.check_is_post_type_allowed(ctx, &post.post_type)
            && current_user_can(ctx, "edit_post", &[json!(post.id)])
    }

    /// `check_create_permission( $post )`.
    pub fn check_create_permission(&self, ctx: &Ctx, post: &Post) -> bool {
        if !self.check_is_post_type_allowed(ctx, &post.post_type) {
            return false;
        }
        current_user_can(ctx, pt(ctx, &post.post_type).cap_of("create_posts"), &[])
    }

    /// `check_delete_permission( $post )`.
    pub fn check_delete_permission(&self, ctx: &Ctx, post: &Post) -> bool {
        self.check_is_post_type_allowed(ctx, &post.post_type)
            && current_user_can(ctx, "delete_post", &[json!(post.id)])
    }

    // -----------------------------------------------------------------------------------
    // Collection
    // -----------------------------------------------------------------------------------

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let orderby = request.param_str("orderby");
        if orderby == "relevance" && !request.not_empty("search") {
            return rest_error(
                "rest_no_search_term_defined",
                tr(
                    ctx,
                    "You need to define a search term to order by relevance.",
                ),
                400,
            );
        }
        if orderby == "include" && !request.not_empty("include") {
            return rest_error(
                "rest_orderby_include_missing_include",
                tr(
                    ctx,
                    "You need to define an include parameter to order by include.",
                ),
                400,
            );
        }
        let registered = self.get_collection_params(ctx);
        let mut args = Map::new();
        let mappings = [
            ("author", "author__in"),
            ("author_exclude", "author__not_in"),
            ("exclude", "post__not_in"),
            ("include", "post__in"),
            ("ignore_sticky", "ignore_sticky_posts"),
            ("menu_order", "menu_order"),
            ("offset", "offset"),
            ("order", "order"),
            ("orderby", "orderby"),
            ("page", "paged"),
            ("parent", "post_parent__in"),
            ("parent_exclude", "post_parent__not_in"),
            ("search", "s"),
            ("search_columns", "search_columns"),
            ("slug", "post_name__in"),
            ("status", "post_status"),
        ];
        let mappings: Vec<(&str, &str)> = match self.variant {
            PostsVariant::Attachments => mappings.to_vec(),
            _ => mappings.to_vec(),
        };
        for (api, wp) in mappings {
            if registered.contains_key(api) && request.isset(api) {
                args.insert(wp.into(), request.get_param(api));
            }
        }
        let mut date_query: Vec<Value> = Vec::new();
        for (param, key, column) in [
            ("before", "before", "post_date"),
            ("modified_before", "before", "post_modified"),
            ("after", "after", "post_date"),
            ("modified_after", "after", "post_modified"),
        ] {
            if registered.contains_key(param) && request.isset(param) {
                let mut m = Map::new();
                m.insert(key.into(), request.get_param(param));
                m.insert("column".into(), json!(column));
                date_query.push(Value::Object(m));
            }
        }
        args.insert("date_query".into(), Value::Array(date_query));
        if registered.contains_key("per_page") {
            args.insert("posts_per_page".into(), request.get_param("per_page"));
        }
        if registered.contains_key("sticky") && request.isset("sticky") {
            let sticky = rf_core::options::get_option(ctx, "sticky_posts");
            let sticky: Vec<Value> = if crate::util::is_array(&sticky) {
                array_values(&sticky)
            } else {
                vec![]
            };
            if truthy(&request.get_param("sticky")) {
                let post_in = args.get("post__in").cloned().unwrap_or(Value::Null);
                let mut list: Vec<Value> = if truthy(&post_in) {
                    let pin: Vec<String> =
                        array_values(&post_in).iter().map(to_php_string).collect();
                    sticky
                        .iter()
                        .filter(|s| pin.contains(&to_php_string(s)))
                        .cloned()
                        .collect()
                } else {
                    sticky.clone()
                };
                if list.is_empty() {
                    list = vec![json!(0)];
                }
                args.insert("post__in".into(), Value::Array(list));
            } else if !sticky.is_empty() {
                let mut not_in = args
                    .get("post__not_in")
                    .map(array_values)
                    .unwrap_or_default();
                not_in.extend(sticky);
                args.insert("post__not_in".into(), Value::Array(not_in));
            }
        }
        if args.get("post__in").is_some_and(truthy) {
            args.shift_remove("ignore_sticky_posts");
        }
        if registered.contains_key("search_semantics")
            && request.param_str("search_semantics") == "exact"
        {
            args.insert("exact".into(), json!(true));
        }
        let mut args = self.prepare_tax_query(ctx, args, request);
        if registered.contains_key("format") && request.isset("format") {
            let mut formats: Vec<String> = array_values(&request.get_param("format"))
                .iter()
                .map(to_php_string)
                .collect();
            let mut fq: Vec<(String, Value)> = vec![("relation".into(), json!("OR"))];
            let mut idx = 0;
            if let Some(pos) = formats.iter().position(|f| f == "standard") {
                fq.push((
                    idx.to_string(),
                    json!({"taxonomy": "post_format", "field": "slug", "operator": "NOT EXISTS"}),
                ));
                idx += 1;
                formats.remove(pos);
            }
            if !formats.is_empty() {
                let terms: Vec<String> =
                    formats.iter().map(|f| format!("post-format-{f}")).collect();
                fq.push((idx.to_string(), json!({"taxonomy": "post_format", "field": "slug", "terms": terms, "operator": "IN"})));
            }
            let fq = Value::Object(fq.into_iter().collect());
            match args.get_mut("tax_query") {
                Some(Value::Object(tq)) => {
                    let n = tq.keys().filter(|k| crate::util::is_php_int_key(k)).count();
                    tq.insert(n.to_string(), json!({"relation": "AND", "0": fq}));
                }
                _ => {
                    args.insert("tax_query".into(), fq);
                }
            }
        }
        if self.variant == PostsVariant::Attachments {
            args = crate::controllers::attachments::extend_query_args(self, ctx, args, request);
        }
        args.insert("post_type".into(), json!(self.post_type));
        let is_head = request.is_method("HEAD");
        if is_head {
            args.insert("fields".into(), json!("ids"));
            args.insert("update_post_term_cache".into(), json!(false));
            args.insert("update_post_meta_cache".into(), json!(false));
        }
        let mut argsv = Value::Object(args);
        let tag = format!("rest_{}_query", self.post_type);
        if has_filter(ctx, &tag) {
            argsv = apply_filters(ctx, &tag, argsv, &[request.summary_value()]);
        }
        let args = if argsv.is_object() {
            to_map(&argsv)
        } else {
            Map::new()
        };
        let query_args = self.prepare_items_query(ctx, args, request);
        let result = crate::controllers::posts_query::query(ctx, &query_args)?;
        let edit = request.param_str("context") == "edit";
        if edit {
            Self::add_password_filter(ctx);
        }
        let mut posts: Vec<Value> = Vec::new();
        if !is_head {
            // update_post_author_caches() + update_post_parent_caches(): one query each
            // instead of one user (+ meta) / parent lookup per post.
            prime_author_and_parent_caches(ctx, &result.posts)?;
            for post in &result.posts {
                let permission = if edit {
                    self.check_update_permission(ctx, post)
                } else {
                    self.check_read_permission(ctx, post)
                };
                if !permission {
                    continue;
                }
                let data = self.prepare_item_for_response(ctx, post, request)?;
                posts.push(self.prepare_response_for_collection(ctx, &data)?);
            }
        }
        if edit {
            Self::remove_password_filter(ctx);
        }
        let page = query_args.get("paged").map(int).unwrap_or(0);
        let mut total = result.found_posts;
        if total < 1 && page > 1 {
            let mut q = query_args.clone();
            q.shift_remove("paged");
            q.insert("fields".into(), json!("ids"));
            q.insert("posts_per_page".into(), json!(1));
            total = crate::controllers::posts_query::query(ctx, &q)?.found_posts;
        }
        let ppp = result.posts_per_page.max(1);
        let max_pages = if result.posts_per_page <= 0 {
            if total > 0 { 1 } else { 0 }
        } else {
            total.div_ceil(ppp as u64)
        };
        if page as u64 > max_pages && total > 0 {
            return rest_error(
                "rest_post_invalid_page_number",
                tr(
                    ctx,
                    "The page number requested is larger than the number of pages available.",
                ),
                400,
            );
        }
        let mut response = RestResponse::new(if is_head {
            json!([])
        } else {
            Value::Array(posts)
        });
        let route = rest_get_route_for_post_type_items(ctx, &self.post_type);
        add_pagination(
            ctx,
            &mut response,
            request,
            &route,
            total,
            max_pages,
            page.max(0) as u64,
        );
        Ok(response)
    }

    /// `prepare_items_query( $prepared_args, $request )`.
    pub fn prepare_items_query(
        &self,
        ctx: &Ctx,
        prepared: Map<String, Value>,
        request: &RestRequest,
    ) -> Map<String, Value> {
        let mut q = Map::new();
        for (k, v) in prepared {
            let tag = format!("rest_query_var-{k}");
            let v = if has_filter(ctx, &tag) {
                apply_filters(ctx, &tag, v, &[])
            } else {
                v
            };
            q.insert(k, v);
        }
        if self.post_type != "post"
            || !q.contains_key("ignore_sticky_posts")
            || q.get("ignore_sticky_posts").is_some_and(Value::is_null)
        {
            q.insert("ignore_sticky_posts".into(), json!(true));
        }
        if q.contains_key("orderby") && request.isset("orderby") {
            let mapped = match request.param_str("orderby").as_str() {
                "id" => Some("ID"),
                "include" => Some("post__in"),
                "slug" => Some("post_name"),
                "include_slugs" => Some("post_name__in"),
                _ => None,
            };
            if let Some(m) = mapped {
                q.insert("orderby".into(), json!(m));
            }
        }
        if self.variant == PostsVariant::Attachments {
            return crate::controllers::attachments::prepare_items_query(self, ctx, q, request);
        }
        q
    }

    /// `prepare_tax_query( $args, $request )`.
    pub fn prepare_tax_query(
        &self,
        ctx: &Ctx,
        mut args: Map<String, Value>,
        request: &RestRequest,
    ) -> Map<String, Value> {
        let relation = request.get_param("tax_relation");
        let mut tq: Vec<(String, Value)> = Vec::new();
        let mut has = false;
        if truthy(&relation) {
            tq.push(("relation".into(), relation));
            has = true;
        }
        let mut idx = 0usize;
        for t in rest_taxonomies(ctx, &self.post_type) {
            let base = tax_base(&t);
            let include = request.get_param(&base);
            let exclude = request.get_param(&format!("{base}_exclude"));
            for (v, is_inc) in [(include, true), (exclude, false)] {
                if !truthy(&v) {
                    continue;
                }
                let mut terms = Value::Array(vec![]);
                let mut include_children = false;
                let mut operator = if is_inc { "IN" } else { "NOT IN" };
                if crate::schema::rest_is_array(&v) {
                    terms = v.clone();
                } else if crate::schema::rest_is_object(&v) {
                    terms = v
                        .get("terms")
                        .filter(|x| truthy(x))
                        .cloned()
                        .unwrap_or(json!([]));
                    include_children = v.get("include_children").is_some_and(truthy);
                    if is_inc && v.get("operator").and_then(Value::as_str) == Some("AND") {
                        operator = "AND";
                    }
                }
                if truthy(&terms) {
                    tq.push((
                        idx.to_string(),
                        json!({"taxonomy": t.name, "field": "term_id", "terms": terms, "include_children": include_children, "operator": operator}),
                    ));
                    idx += 1;
                    has = true;
                }
            }
        }
        if has {
            args.insert("tax_query".into(), Value::Object(tq.into_iter().collect()));
        }
        args
    }

    // -----------------------------------------------------------------------------------
    // Single item
    // -----------------------------------------------------------------------------------

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let post = self.get_post_or_err(ctx, &request.get_param("id"))?;
        let mut response = self.prepare_item_for_response(ctx, &post, request)?;
        if rf_models::post_types::is_post_type_viewable(ctx, &post.post_type) {
            let link = rf_models::posts::get_permalink(ctx, &post)?;
            response.link_header("alternate", &link, &[("type", "text/html")]);
        }
        Ok(response)
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if truthy(&request.get_param("id")) {
            return rest_error(
                "rest_post_exists",
                tr(ctx, "Cannot create existing post."),
                400,
            );
        }
        let mut prepared = match self.prepare_item_for_database(ctx, request)? {
            Ok(p) => p,
            Err(e) => return wp_err(e),
        };
        prepared.insert("post_type".into(), json!(self.post_type));
        let status = prepared
            .get("post_status")
            .map(to_php_string)
            .unwrap_or_default();
        if prepared.get("post_name").is_some_and(truthy)
            && (status == "draft" || status == "pending")
        {
            let name = rf_models::posts::wp_unique_post_slug(
                ctx,
                &to_php_string(&prepared["post_name"]),
                0,
                "publish",
                &self.post_type,
                prepared
                    .get("post_parent")
                    .map(crate::util::absint)
                    .unwrap_or(0),
            )?;
            prepared.insert("post_name".into(), json!(name));
        }
        let post_id = match rf_models::posts::wp_insert_post(ctx, &Value::Object(prepared), false)?
        {
            Ok(id) => id,
            Err(mut e) => {
                let st = if e.get_error_code() == "db_insert_error" {
                    500
                } else {
                    400
                };
                crate::util::wp_error_add_data(&mut e, json!({"status": st}), None);
                return wp_err(e);
            }
        };
        self.after_save(ctx, request, post_id, true, None)
    }

    /// The shared tail of `create_item()` / `update_item()`.
    fn after_save(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
        post_id: u64,
        creating: bool,
        post_before: Option<Post>,
    ) -> RfResult<RestResponse> {
        let post = rf_models::posts::get_post(ctx, post_id)?.unwrap_or_default();
        do_action(
            ctx,
            &format!("rest_insert_{}", self.post_type),
            &[
                post_hook_value(&post),
                request.summary_value(),
                json!(creating),
            ],
        );
        let schema = self.get_item_schema(ctx);
        let has_prop = |n: &str| {
            schema
                .pointer(&format!("/properties/{n}"))
                .is_some_and(truthy)
        };
        if creating {
            if has_prop("sticky") {
                if truthy(&request.get_param("sticky")) {
                    rf_models::posts::stick_post(ctx, post_id)?;
                } else {
                    rf_models::posts::unstick_post(ctx, post_id)?;
                }
            }
            if has_prop("featured_media") && request.isset("featured_media") {
                let _ = self.dispatch_featured_media(
                    ctx,
                    &request.get_param("featured_media"),
                    post_id,
                )?;
            }
            if has_prop("format") && request.not_empty("format") {
                let _ =
                    rf_models::posts::set_post_format(ctx, post_id, &request.param_str("format"))?;
            }
            if has_prop("template") && request.isset("template") {
                self.handle_template(ctx, &request.param_str("template"), post_id, true)?;
            }
        } else {
            if has_prop("format") && request.not_empty("format") {
                let _ =
                    rf_models::posts::set_post_format(ctx, post_id, &request.param_str("format"))?;
            }
            if has_prop("featured_media") && request.isset("featured_media") {
                let _ = self.dispatch_featured_media(
                    ctx,
                    &request.get_param("featured_media"),
                    post_id,
                )?;
            }
            if has_prop("sticky") && request.isset("sticky") {
                if truthy(&request.get_param("sticky")) {
                    rf_models::posts::stick_post(ctx, post_id)?;
                } else {
                    rf_models::posts::unstick_post(ctx, post_id)?;
                }
            }
            if has_prop("template") && request.isset("template") {
                self.handle_template(ctx, &request.param_str("template"), post_id, false)?;
            }
        }
        if let Err(e) = self.handle_terms(ctx, post_id, request)? {
            return wp_err(e);
        }
        if has_prop("meta")
            && request.isset("meta")
            && let Err(e) = self
                .meta
                .update_value(ctx, &request.get_param("meta"), post_id)?
        {
            return wp_err(e);
        }
        let post = rf_models::posts::get_post(ctx, post_id)?.unwrap_or_default();
        if let Err(e) =
            self.update_additional_fields_for_object(ctx, &post_hook_value(&post), request)?
        {
            return wp_err(e);
        }
        request.set_param("context", json!("edit"));
        if self.variant == PostsVariant::Attachments && !creating {
            return self.prepare_item_for_response(ctx, &post, request);
        }
        do_action(
            ctx,
            &format!("rest_after_insert_{}", self.post_type),
            &[
                post_hook_value(&post),
                request.summary_value(),
                json!(creating),
            ],
        );
        rf_models::posts::wp_after_insert_post(ctx, post_id, !creating, post_before.as_ref())?;
        let mut response = self.prepare_item_for_response(ctx, &post, request)?;
        if creating {
            response.set_status(201);
            response.header(
                "Location",
                rf_core::links::rest_url(ctx, &rest_get_route_for_post(ctx, post_id)),
                true,
            );
        }
        Ok(response)
    }

    /// `update_item( $request )`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let valid = self.get_post_or_err(ctx, &request.get_param("id"))?;
        let post_before = rf_models::posts::get_post(ctx, valid.id)?;
        let mut post = match self.prepare_item_for_database(ctx, request)? {
            Ok(p) => p,
            Err(e) => return wp_err(e),
        };
        let status = match post.get("post_status").filter(|v| truthy(v)) {
            Some(s) => to_php_string(s),
            None => post_before
                .as_ref()
                .map(|p| p.post_status.clone())
                .unwrap_or_default(),
        };
        if post.get("post_name").is_some_and(truthy) && (status == "draft" || status == "pending") {
            let parent = post
                .get("post_parent")
                .filter(|v| truthy(v))
                .map(crate::util::absint)
                .unwrap_or(0);
            let name = rf_models::posts::wp_unique_post_slug(
                ctx,
                &to_php_string(&post["post_name"]),
                post.get("ID").map(crate::util::absint).unwrap_or(0),
                "publish",
                &post.get("post_type").map(to_php_string).unwrap_or_default(),
                parent,
            )?;
            post.insert("post_name".into(), json!(name));
        }
        let post_id = match rf_models::posts::wp_update_post(ctx, &Value::Object(post), false)? {
            Ok(id) => id,
            Err(mut e) => {
                let st = if e.get_error_code() == "db_update_error" {
                    500
                } else {
                    400
                };
                crate::util::wp_error_add_data(&mut e, json!({"status": st}), None);
                return wp_err(e);
            }
        };
        self.after_save(ctx, request, post_id, false, post_before)
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let post = self.get_post_or_err(ctx, &request.get_param("id"))?;
        let id = post.id;
        let force = truthy(&request.get_param("force"));
        let empty_trash_days = rf_models::posts::delete::empty_trash_days(ctx);
        let mut supports_trash = empty_trash_days > 0;
        if post.post_type == "attachment" {
            supports_trash = supports_trash && ctx.cfg().constant_bool("MEDIA_TRASH", false);
        }
        let tag = format!("rest_{}_trashable", self.post_type);
        if has_filter(ctx, &tag) {
            supports_trash = truthy(&apply_filters(
                ctx,
                &tag,
                json!(supports_trash),
                &[post_hook_value(&post)],
            ));
        }
        if !self.check_delete_permission(ctx, &post) {
            return rest_error(
                "rest_user_cannot_delete_post",
                tr(ctx, "Sorry, you are not allowed to delete this post."),
                rest_authorization_required_code(ctx),
            );
        }
        request.set_param("context", json!("edit"));
        let (result, response, post_after) = if force {
            let previous = self.prepare_item_for_response(ctx, &post, request)?;
            let result = rf_models::posts::wp_delete_post(ctx, id, true)?;
            let response = RestResponse::new(json!({"deleted": true, "previous": previous.data}));
            (result.is_some(), response, post.clone())
        } else {
            if !supports_trash {
                return rest_error(
                    "rest_trash_not_supported",
                    sprintf(
                        &tr(
                            ctx,
                            "The post does not support trashing. Set '%s' to delete.",
                        ),
                        &["force=true"],
                    ),
                    501,
                );
            }
            if post.post_status == "trash" {
                return rest_error(
                    "rest_already_trashed",
                    tr(ctx, "The post has already been deleted."),
                    410,
                );
            }
            let result = rf_models::posts::wp_trash_post(ctx, id)?;
            let p = rf_models::posts::get_post(ctx, id)?.unwrap_or_else(|| post.clone());
            let response = self.prepare_item_for_response(ctx, &p, request)?;
            (result.is_some(), response, p)
        };
        if !result {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "The post cannot be deleted."),
                500,
            );
        }
        do_action(
            ctx,
            &format!("rest_delete_{}", self.post_type),
            &[
                post_hook_value(&post_after),
                response.to_value(),
                request.summary_value(),
            ],
        );
        Ok(response)
    }

    // -----------------------------------------------------------------------------------
    // Preparation
    // -----------------------------------------------------------------------------------

    /// `prepare_date_response( $date_gmt, $date )`.
    pub fn prepare_date_response(ctx: &Ctx, date_gmt: &str, date: Option<&str>) -> Value {
        if let Some(d) = date {
            return crate::util::mysql_to_rfc3339(ctx, d);
        }
        if date_gmt == "0000-00-00 00:00:00" {
            return Value::Null;
        }
        crate::util::mysql_to_rfc3339(ctx, date_gmt)
    }

    /// `prepare_item_for_database( $request )`: the prepared post as a map (PHP
    /// `stdClass`), or a `WP_Error`.
    pub fn prepare_item_for_database(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<Result<Map<String, Value>, WpError>> {
        let mut p = Map::new();
        let mut current_status = String::new();
        let mut existing: Option<Post> = None;
        if request.isset("id") {
            match self.get_post(ctx, &request.get_param("id"))? {
                Ok(e) => {
                    p.insert("ID".into(), json!(e.id));
                    current_status = e.post_status.clone();
                    existing = Some(e);
                }
                Err(e) => return Ok(Err(e)),
            }
        }
        let schema = self.get_item_schema(ctx);
        let has_prop = |n: &str| {
            schema
                .pointer(&format!("/properties/{n}"))
                .is_some_and(truthy)
        };
        for (prop, col) in [
            ("title", "post_title"),
            ("content", "post_content"),
            ("excerpt", "post_excerpt"),
        ] {
            if has_prop(prop) && request.isset(prop) {
                let v = request.get_param(prop);
                if let Value::String(s) = &v {
                    p.insert(col.into(), json!(s));
                } else if prop == "title" {
                    if let Some(raw) = v.get("raw").filter(|x| truthy(x)) {
                        p.insert(col.into(), raw.clone());
                    }
                } else if let Some(raw) = v.get("raw").filter(|x| !x.is_null()) {
                    p.insert(col.into(), raw.clone());
                }
            }
        }
        let post_type = if !request.not_empty("id") {
            self.post_type.clone()
        } else {
            rf_models::posts::get_post_type(ctx, crate::util::absint(&request.get_param("id")))?
                .unwrap_or_default()
        };
        p.insert("post_type".into(), json!(post_type));
        if has_prop("status") && request.isset("status") {
            let st = request.param_str("status");
            if current_status.is_empty() || current_status != st {
                match self.handle_status_param(ctx, &st, &post_type) {
                    Ok(s) => {
                        p.insert("post_status".into(), json!(s));
                    }
                    Err(e) => return Ok(Err(e)),
                }
            }
        }
        if has_prop("date") && request.not_empty("date") {
            let current = existing.as_ref().map(|e| e.post_date.clone());
            if let Some((local, utc)) =
                crate::api::rest_get_date_with_gmt(ctx, &request.param_str("date"), false)
                && current.as_deref() != Some(local.as_str())
            {
                p.insert("post_date".into(), json!(local));
                p.insert("post_date_gmt".into(), json!(utc));
                p.insert("edit_date".into(), json!(true));
            }
        } else if has_prop("date_gmt") && request.not_empty("date_gmt") {
            let current = existing.as_ref().map(|e| e.post_date_gmt.clone());
            if let Some((local, utc)) =
                crate::api::rest_get_date_with_gmt(ctx, &request.param_str("date_gmt"), true)
                && current.as_deref() != Some(utc.as_str())
            {
                p.insert("post_date".into(), json!(local));
                p.insert("post_date_gmt".into(), json!(utc));
                p.insert("edit_date".into(), json!(true));
            }
        }
        if (has_prop("date_gmt")
            && request.has_param("date_gmt")
            && request.get_param("date_gmt").is_null())
            || (has_prop("date")
                && request.has_param("date")
                && request.get_param("date").is_null())
        {
            p.insert("post_date_gmt".into(), Value::Null);
            p.insert("post_date".into(), Value::Null);
        }
        if has_prop("slug") && request.isset("slug") {
            p.insert("post_name".into(), request.get_param("slug"));
        }
        if has_prop("author") && request.not_empty("author") {
            let author = int(&request.get_param("author"));
            let current_author = existing.as_ref().map(|e| e.post_author as i64).unwrap_or(0);
            if ctx.current_user_id() as i64 != author
                && current_author != author
                && !is_user_member_of_blog(ctx, author.max(0) as u64)
            {
                return Ok(Err(WpError::with_data(
                    "rest_invalid_author",
                    tr(ctx, "Invalid author ID."),
                    json!({"status": 400}),
                )));
            }
            p.insert("post_author".into(), json!(author));
        }
        if has_prop("password") && request.isset("password") {
            let pw = request.param_str("password");
            p.insert("post_password".into(), request.get_param("password"));
            if !pw.is_empty() {
                if has_prop("sticky") && request.not_empty("sticky") {
                    return Ok(Err(WpError::with_data(
                        "rest_invalid_field",
                        tr(ctx, "A post can not be sticky and have a password."),
                        json!({"status": 400}),
                    )));
                }
                if let Some(e) = &existing
                    && rf_models::posts::is_sticky(ctx, e.id)
                {
                    return Ok(Err(WpError::with_data(
                        "rest_invalid_field",
                        tr(ctx, "A sticky post can not be password protected."),
                        json!({"status": 400}),
                    )));
                }
            }
        }
        if has_prop("sticky")
            && request.not_empty("sticky")
            && let Some(e) = &existing
            && rf_models::posts::post_password_required(ctx, e.id)?
        {
            return Ok(Err(WpError::with_data(
                "rest_invalid_field",
                tr(ctx, "A password protected post can not be set to sticky."),
                json!({"status": 400}),
            )));
        }
        if has_prop("parent") && request.isset("parent") {
            let parent = int(&request.get_param("parent"));
            if parent == 0 {
                p.insert("post_parent".into(), json!(0));
            } else {
                match rf_models::posts::get_post(ctx, parent.max(0) as u64)? {
                    Some(pp) => {
                        p.insert("post_parent".into(), json!(pp.id));
                    }
                    None => {
                        return Ok(Err(WpError::with_data(
                            "rest_post_invalid_id",
                            tr(ctx, "Invalid post parent ID."),
                            json!({"status": 400}),
                        )));
                    }
                }
            }
        }
        if has_prop("menu_order") && request.isset("menu_order") {
            p.insert(
                "menu_order".into(),
                json!(int(&request.get_param("menu_order"))),
            );
        }
        if has_prop("comment_status") && request.not_empty("comment_status") {
            p.insert("comment_status".into(), request.get_param("comment_status"));
        }
        if has_prop("ping_status") && request.not_empty("ping_status") {
            p.insert("ping_status".into(), request.get_param("ping_status"));
        }
        if has_prop("template") {
            p.insert("page_template".into(), Value::Null);
        }
        if self.variant == PostsVariant::Attachments {
            p = crate::controllers::attachments::prepare_item_for_database(self, ctx, p, request);
        }
        let mut pv = Value::Object(p);
        let mut content_like = json!(["post", "page", "wp_block", "wp_navigation"]);
        if has_filter(ctx, "rest_block_hooks_post_types") {
            content_like = apply_filters(
                ctx,
                "rest_block_hooks_post_types",
                content_like,
                &[json!(self.post_type), pv.clone()],
            );
        }
        if crate::util::in_list(&self.post_type, &array_values(&content_like)) {
            pv = rf_blocks::block_hooks::update_ignored_hooked_blocks_postmeta(ctx, pv);
        }
        let tag = format!("rest_pre_insert_{}", self.post_type);
        if has_filter(ctx, &tag) {
            pv = apply_filters(ctx, &tag, pv, &[request.summary_value()]);
            if let Some(e) = rf_auth::users::wp_error_from_value(&pv) {
                return Ok(Err(e));
            }
        }
        Ok(Ok(to_map(&pv)))
    }

    /// `check_status( $status, $request, $param )`.
    pub fn check_status(
        &self,
        ctx: &Ctx,
        status: &Value,
        request: &RestRequest,
        param: &str,
    ) -> RfResult<Value> {
        if truthy(&request.get_param("id"))
            && let Ok(post) = self.get_post(ctx, &request.get_param("id"))?
            && Value::String(post.post_status.clone()) == *status
        {
            return Ok(json!(true));
        }
        let args = request.arg_schema(param).unwrap_or_default();
        match crate::schema::rest_validate_value_from_schema_map(ctx, status, &args, param) {
            Ok(()) => Ok(json!(true)),
            Err(e) => wp_err(e),
        }
    }

    /// `handle_status_param( $post_status, $post_type )`.
    pub fn handle_status_param(
        &self,
        ctx: &Ctx,
        status: &str,
        post_type: &str,
    ) -> Result<String, WpError> {
        let p = pt(ctx, post_type);
        let code = rest_authorization_required_code(ctx);
        match status {
            "draft" | "pending" => {}
            "private" => {
                if !current_user_can(ctx, p.cap_of("publish_posts"), &[]) {
                    return Err(WpError::with_data(
                        "rest_cannot_publish",
                        tr(
                            ctx,
                            "Sorry, you are not allowed to create private posts in this post type.",
                        ),
                        json!({"status": code}),
                    ));
                }
            }
            "publish" | "future" => {
                if !current_user_can(ctx, p.cap_of("publish_posts"), &[]) {
                    return Err(WpError::with_data(
                        "rest_cannot_publish",
                        tr(
                            ctx,
                            "Sorry, you are not allowed to publish posts in this post type.",
                        ),
                        json!({"status": code}),
                    ));
                }
            }
            _ => {
                if rf_models::post_types::get_post_status_object(ctx, status).is_none() {
                    return Ok("draft".into());
                }
            }
        }
        Ok(status.to_string())
    }

    /// `handle_featured_media( $featured_media, $post_id )`.
    pub fn handle_featured_media(
        &self,
        ctx: &Ctx,
        featured: &Value,
        post_id: u64,
    ) -> RfResult<Result<bool, WpError>> {
        let f = int(featured);
        if f != 0 {
            if rf_models::attachments::set_post_thumbnail(ctx, post_id, f.max(0) as u64)? {
                return Ok(Ok(true));
            }
            return Ok(Err(WpError::with_data(
                "rest_invalid_featured_media",
                tr(ctx, "Invalid featured media ID."),
                json!({"status": 400}),
            )));
        }
        Ok(Ok(rf_models::attachments::delete_post_thumbnail(
            ctx, post_id,
        )?))
    }

    fn dispatch_featured_media(
        &self,
        ctx: &Ctx,
        featured: &Value,
        post_id: u64,
    ) -> RfResult<Result<bool, WpError>> {
        match self.variant {
            PostsVariant::Attachments => {
                crate::controllers::attachments::handle_featured_media(self, ctx, featured, post_id)
            }
            _ => self.handle_featured_media(ctx, featured, post_id),
        }
    }

    /// `check_template( $template, $request )`.
    pub fn check_template(
        &self,
        ctx: &Ctx,
        template: &Value,
        request: &RestRequest,
    ) -> RfResult<Value> {
        if !truthy(template) {
            return Ok(json!(true));
        }
        let t = to_php_string(template);
        let (post, current) = if truthy(&request.get_param("id")) {
            let id = crate::util::absint(&request.get_param("id"));
            (
                rf_models::posts::get_post(ctx, id)?,
                get_page_template_slug(ctx, id)?,
            )
        } else {
            (None, String::new())
        };
        if t == current {
            return Ok(json!(true));
        }
        let allowed = crate::bridges::get_page_templates(ctx, post.as_ref(), &self.post_type);
        if allowed.contains_key(&t) {
            return Ok(json!(true));
        }
        let keys: Vec<String> = allowed.keys().cloned().collect();
        wp_err(WpError::new(
            "rest_invalid_param",
            sprintf(
                &tr(ctx, "%1$s is not one of %2$s."),
                &["template", &keys.join(", ")],
            ),
        ))
    }

    /// `handle_template( $template, $post_id, $validate )`.
    pub fn handle_template(
        &self,
        ctx: &Ctx,
        template: &str,
        post_id: u64,
        validate: bool,
    ) -> RfResult<()> {
        let mut template = template.to_string();
        if validate {
            let post = rf_models::posts::get_post(ctx, post_id)?;
            let pt_name = post
                .as_ref()
                .map(|p| p.post_type.clone())
                .unwrap_or_else(|| "page".into());
            if !crate::bridges::get_page_templates(ctx, post.as_ref(), &pt_name)
                .contains_key(&template)
            {
                template.clear();
            }
        }
        rf_models::meta::update_post_meta(
            ctx,
            post_id,
            "_wp_page_template",
            json!(template),
            &json!(""),
        )?;
        Ok(())
    }

    /// `handle_terms( $post_id, $request )`.
    pub fn handle_terms(
        &self,
        ctx: &Ctx,
        post_id: u64,
        request: &RestRequest,
    ) -> RfResult<Result<(), WpError>> {
        for t in rest_taxonomies(ctx, &self.post_type) {
            let base = tax_base(&t);
            if !request.isset(&base) {
                continue;
            }
            let terms = crate::util::to_array_values(&request.get_param(&base));
            if let Err(e) =
                rf_models::terms::wp_set_object_terms(ctx, post_id, &terms, &t.name, false)?
            {
                return Ok(Err(e));
            }
        }
        Ok(Ok(()))
    }

    /// `protected_title_format()` filter callback installer.
    fn with_raw_title_format<T>(ctx: &Ctx, f: impl FnOnce() -> T) -> T {
        add_filter(
            ctx,
            "protected_title_format",
            "WP_REST_Posts_Controller::protected_title_format",
            10,
            |_, _, _| json!("%s"),
        );
        add_filter(
            ctx,
            "private_title_format",
            "WP_REST_Posts_Controller::protected_title_format",
            10,
            |_, _, _| json!("%s"),
        );
        let r = f();
        remove_filter(
            ctx,
            "protected_title_format",
            "WP_REST_Posts_Controller::protected_title_format",
            Some(10),
        );
        remove_filter(
            ctx,
            "private_title_format",
            "WP_REST_Posts_Controller::protected_title_format",
            Some(10),
        );
        r
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        crate::bridges::setup_postdata(ctx, Some(post));
        let tag = format!("rest_prepare_{}", self.post_type);
        if request.is_method("HEAD") {
            let mut response = RestResponse::new(json!([]));
            if has_filter(ctx, &tag) {
                let v = apply_filters(
                    ctx,
                    &tag,
                    response.to_value(),
                    &[post_hook_value(post), request.summary_value()],
                );
                response.update_from_value(v);
            }
            return Ok(response);
        }
        let fields = self.get_fields_for_response(ctx, request);
        let inc = |f: &str| rest_is_field_included(f, &fields);
        let mut data = Map::new();
        if self.variant == PostsVariant::Attachments {
            return crate::controllers::attachments::prepare_item_for_response(
                self, ctx, post, request, &fields,
            );
        }
        self.prepare_common_fields(ctx, post, request, &fields, &mut data)?;
        let _ = inc;
        self.finish_response(ctx, post, request, &fields, data)
    }

    /// The fields shared by posts and attachments (`id` … `class_list`).
    pub fn prepare_common_fields(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
        fields: &[String],
        data: &mut Map<String, Value>,
    ) -> RfResult<()> {
        let inc = |f: &str| rest_is_field_included(f, fields);
        if inc("id") {
            data.insert("id".into(), json!(post.id));
        }
        if inc("date") {
            data.insert(
                "date".into(),
                Self::prepare_date_response(ctx, &post.post_date_gmt, Some(&post.post_date)),
            );
        }
        if inc("date_gmt") {
            let gmt = if post.post_date_gmt == "0000-00-00 00:00:00" {
                rf_l10n::get_gmt_from_date(ctx, &post.post_date, "Y-m-d H:i:s")
            } else {
                post.post_date_gmt.clone()
            };
            data.insert(
                "date_gmt".into(),
                Self::prepare_date_response(ctx, &gmt, None),
            );
        }
        if inc("guid") {
            let rendered = rf_core::hooks::apply_filters_str(
                ctx,
                "get_the_guid",
                post.guid.clone(),
                &[json!(post.id)],
            );
            data.insert(
                "guid".into(),
                json!({"rendered": rendered, "raw": post.guid}),
            );
        }
        if inc("modified") {
            data.insert(
                "modified".into(),
                Self::prepare_date_response(
                    ctx,
                    &post.post_modified_gmt,
                    Some(&post.post_modified),
                ),
            );
        }
        if inc("modified_gmt") {
            let gmt = if post.post_modified_gmt == "0000-00-00 00:00:00" {
                let ts = rf_l10n::strtotime(&post.post_modified, ctx.time()).unwrap_or(0);
                let off = crate::util::float(&rf_core::options::get_option(ctx, "gmt_offset"));
                crate::api::gmdate_mysql(ts - (off * 3600.0) as i64)
            } else {
                post.post_modified_gmt.clone()
            };
            data.insert(
                "modified_gmt".into(),
                Self::prepare_date_response(ctx, &gmt, None),
            );
        }
        if inc("password") {
            data.insert("password".into(), json!(post.post_password));
        }
        if inc("slug") {
            data.insert("slug".into(), json!(post.post_name));
        }
        if inc("status") {
            data.insert("status".into(), json!(post.post_status));
        }
        if inc("type") {
            data.insert("type".into(), json!(post.post_type));
        }
        if inc("link") {
            data.insert(
                "link".into(),
                json!(rf_models::posts::get_permalink(ctx, post)?),
            );
        }
        if inc("title") {
            data.insert("title".into(), json!({}));
        }
        if inc("title.raw") {
            set_sub(data, "title", "raw", json!(post.post_title));
        }
        if inc("title.rendered") {
            let t = Self::with_raw_title_format(ctx, || crate::bridges::get_the_title(ctx, post));
            set_sub(data, "title", "rendered", json!(t));
        }
        let mut has_password_filter = false;
        if self.can_access_password_content(ctx, post, request) {
            ctx.st::<PasswordCheckPassed>()
                .borrow_mut()
                .0
                .insert(post.id);
            Self::add_password_filter(ctx);
            has_password_filter = true;
        }
        if self.variant != PostsVariant::Attachments {
            if inc("content") {
                data.insert("content".into(), json!({}));
            }
            if inc("content.raw") {
                set_sub(data, "content", "raw", json!(post.post_content));
            }
            if inc("content.rendered") {
                let r = if rf_models::posts::post_password_required(ctx, post.id)? {
                    String::new()
                } else {
                    rf_core::hooks::apply_filters_str(
                        ctx,
                        "the_content",
                        post.post_content.clone(),
                        &[],
                    )
                };
                set_sub(data, "content", "rendered", json!(r));
            }
            if inc("content.protected") {
                set_sub(
                    data,
                    "content",
                    "protected",
                    json!(!post.post_password.is_empty()),
                );
            }
            if inc("content.block_version") {
                set_sub(
                    data,
                    "content",
                    "block_version",
                    json!(rf_blocks::block_version(&post.post_content)),
                );
            }
            if inc("excerpt") {
                let mut override_id = None;
                if request.isset("excerpt_length") {
                    let len = request.get_param("excerpt_length");
                    let id = "WP_REST_Posts_Controller::override_excerpt_length";
                    add_filter(ctx, "excerpt_length", id, i32::MAX, move |_, _, _| {
                        len.clone()
                    });
                    override_id = Some(id);
                }
                let excerpt = apply_filters(
                    ctx,
                    "get_the_excerpt",
                    json!(post.post_excerpt),
                    &[post_hook_value(post)],
                );
                let excerpt = to_php_string(&apply_filters(ctx, "the_excerpt", excerpt, &[]));
                let rendered = if rf_models::posts::post_password_required(ctx, post.id)? {
                    String::new()
                } else {
                    excerpt
                };
                data.insert(
                    "excerpt".into(),
                    json!({"raw": post.post_excerpt, "rendered": rendered, "protected": !post.post_password.is_empty()}),
                );
                if let Some(id) = override_id {
                    remove_filter(ctx, "excerpt_length", id, Some(i32::MAX));
                }
            }
        }
        if has_password_filter {
            Self::remove_password_filter(ctx);
        }
        if inc("author") {
            data.insert("author".into(), json!(post.post_author));
        }
        if inc("featured_media") {
            let f = rf_models::attachments::get_post_thumbnail_id(ctx, post.id)?.unwrap_or(0);
            data.insert("featured_media".into(), json!(f));
        }
        if inc("parent") {
            data.insert("parent".into(), json!(post.post_parent));
        }
        if inc("menu_order") {
            data.insert("menu_order".into(), json!(post.menu_order));
        }
        if inc("comment_status") {
            data.insert("comment_status".into(), json!(post.comment_status));
        }
        if inc("ping_status") {
            data.insert("ping_status".into(), json!(post.ping_status));
        }
        if inc("sticky") {
            data.insert(
                "sticky".into(),
                json!(rf_models::posts::is_sticky(ctx, post.id)),
            );
        }
        if inc("template") {
            data.insert(
                "template".into(),
                json!(get_page_template_slug(ctx, post.id)?),
            );
        }
        if inc("format") {
            let f = rf_models::posts::get_post_format(ctx, post.id)?
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| "standard".into());
            data.insert("format".into(), json!(f));
        }
        if inc("meta") {
            data.insert("meta".into(), self.meta.get_value(ctx, post.id)?);
        }
        for t in rest_taxonomies(ctx, &self.post_type) {
            let base = tax_base(&t);
            if inc(&base) {
                let ids: Vec<u64> = match rf_models::terms::get_the_terms(ctx, post.id, &t.name)? {
                    Ok(Some(terms)) => terms.iter().map(|t| t.term_id).collect(),
                    _ => vec![],
                };
                data.insert(base, json!(ids));
            }
        }
        let pto = pt(ctx, &post.post_type);
        if rf_models::post_types::is_post_type_object_viewable(ctx, pto) && pto.public {
            let want_tpl = inc("permalink_template");
            let want_slug = inc("generated_slug");
            if want_tpl || want_slug {
                let (tpl, slug) = crate::bridges::get_sample_permalink(ctx, post);
                if want_tpl {
                    data.insert("permalink_template".into(), json!(tpl));
                }
                if want_slug {
                    data.insert("generated_slug".into(), json!(slug));
                }
            }
            if inc("class_list") {
                data.insert("class_list".into(), json!(get_post_class(ctx, post)?));
            }
        }
        Ok(())
    }

    /// The tail of `prepare_item_for_response()`: additional fields, context filtering,
    /// links, block hooks and `rest_prepare_{$post_type}`.
    pub fn finish_response(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
        fields: &[String],
        data: Map<String, Value>,
    ) -> RfResult<RestResponse> {
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let mut response = RestResponse::new(data);
        if rest_is_field_included("_links", fields) || rest_is_field_included("_embedded", fields) {
            let links = self.prepare_links(ctx, post)?;
            response.add_links(&links);
            if let Some(href) = links
                .get("self")
                .and_then(|s| s.get("href"))
                .filter(|v| truthy(v))
            {
                let href = to_php_string(href);
                for rel in self.get_available_actions(ctx, post, request) {
                    response.add_link(&rel, &href, Map::new());
                }
            }
        }
        let mut content_like = json!(["post", "page", "wp_block", "wp_navigation"]);
        if has_filter(ctx, "rest_block_hooks_post_types") {
            content_like = apply_filters(
                ctx,
                "rest_block_hooks_post_types",
                content_like,
                &[json!(self.post_type), post_hook_value(post)],
            );
        }
        if crate::util::in_list(&self.post_type, &array_values(&content_like)) {
            insert_hooked_blocks_into_rest_response(ctx, &mut response, post);
        }
        let tag = format!("rest_prepare_{}", self.post_type);
        if has_filter(ctx, &tag) {
            let v = apply_filters(
                ctx,
                &tag,
                response.to_value(),
                &[post_hook_value(post), request.summary_value()],
            );
            response.update_from_value(v);
        }
        Ok(response)
    }

    /// `prepare_links( $post )` (as the PHP `$links` array).
    pub fn prepare_links(&self, ctx: &Ctx, post: &Post) -> RfResult<Map<String, Value>> {
        let mut links = Map::new();
        links.insert(
            "self".into(),
            json!({"href": rf_core::links::rest_url(ctx, &rest_get_route_for_post(ctx, post.id))}),
        );
        links.insert(
            "collection".into(),
            json!({"href": rf_core::links::rest_url(ctx, &rest_get_route_for_post_type_items(ctx, &self.post_type))}),
        );
        links.insert("about".into(), json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/types/{}", self.post_type))}));
        let builtin = post.post_type == "post" || post.post_type == "page";
        let supports = |f: &str| rf_models::post_types::post_type_supports(ctx, &post.post_type, f);
        if (builtin || supports("author")) && post.post_author != 0 {
            links.insert(
                "author".into(),
                json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/users/{}", post.post_author)), "embeddable": true}),
            );
        }
        if builtin || supports("comments") {
            let url = crate::util::add_query_arg(
                "post",
                &post.id.to_string(),
                &rf_core::links::rest_url(ctx, "wp/v2/comments"),
            );
            links.insert("replies".into(), json!({"href": url, "embeddable": true}));
        }
        if builtin || supports("revisions") {
            let rev =
                rf_models::revisions::wp_get_latest_revision_id_and_total_count(ctx, post.id)?;
            let (latest, count) = rev.unwrap_or((0, 0));
            let base = format!(
                "/{}/{}/{}/revisions",
                self.namespace, self.rest_base, post.id
            );
            links.insert(
                "version-history".into(),
                json!({"href": rf_core::links::rest_url(ctx, &base), "count": count}),
            );
            if count > 0 {
                links.insert(
                    "predecessor-version".into(),
                    json!({"href": rf_core::links::rest_url(ctx, &format!("{base}/{latest}")), "id": latest}),
                );
            }
        }
        let pto = pt(ctx, &post.post_type);
        if pto.hierarchical && post.post_parent != 0 {
            links.insert(
                "up".into(),
                json!({"href": rf_core::links::rest_url(ctx, &rest_get_route_for_post(ctx, post.post_parent)), "embeddable": true}),
            );
        }
        let featured = rf_models::attachments::get_post_thumbnail_id(ctx, post.id)?.unwrap_or(0);
        if featured > 0 {
            let fid = featured as u64;
            let status = rf_models::posts::get_post_status(ctx, fid)?.unwrap_or_default();
            if status == "publish" || current_user_can(ctx, "read_post", &[json!(fid)]) {
                links.insert(
                    "https://api.w.org/featuredmedia".into(),
                    json!({"href": rf_core::links::rest_url(ctx, &rest_get_route_for_post(ctx, fid)), "embeddable": true}),
                );
            }
        }
        if !["attachment", "nav_menu_item", "revision"].contains(&post.post_type.as_str()) {
            let url = crate::util::add_query_arg(
                "parent",
                &post.id.to_string(),
                &rf_core::links::rest_url(
                    ctx,
                    &rest_get_route_for_post_type_items(ctx, "attachment"),
                ),
            );
            links.insert("https://api.w.org/attachment".into(), json!({"href": url}));
        }
        let taxonomies = rf_models::taxonomies::get_object_taxonomies(ctx, &[&post.post_type]);
        if !taxonomies.is_empty() {
            let mut list = Vec::new();
            for tax in taxonomies {
                let route = crate::api::rest_get_route_for_taxonomy_items(ctx, &tax);
                if route.is_empty() {
                    continue;
                }
                let url = crate::util::add_query_arg(
                    "post",
                    &post.id.to_string(),
                    &rf_core::links::rest_url(ctx, &route),
                );
                list.push(json!({"href": url, "taxonomy": tax, "embeddable": true}));
            }
            links.insert("https://api.w.org/term".into(), Value::Array(list));
        }
        if self.variant == PostsVariant::Attachments {
            crate::controllers::attachments::extra_links(ctx, post, &mut links)?;
        }
        Ok(links)
    }

    /// `get_available_actions( $post, $request )`.
    pub fn get_available_actions(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
    ) -> Vec<String> {
        if request.param_str("context") != "edit" {
            return vec![];
        }
        let mut rels = Vec::new();
        let p = pt(ctx, &post.post_type);
        if self.post_type != "attachment" && current_user_can(ctx, p.cap_of("publish_posts"), &[]) {
            rels.push("https://api.w.org/action-publish".to_string());
        }
        if current_user_can(ctx, "unfiltered_html", &[]) {
            rels.push("https://api.w.org/action-unfiltered-html".into());
        }
        if p.name == "post"
            && current_user_can(ctx, p.cap_of("edit_others_posts"), &[])
            && current_user_can(ctx, p.cap_of("publish_posts"), &[])
        {
            rels.push("https://api.w.org/action-sticky".into());
        }
        if rf_models::post_types::post_type_supports(ctx, &p.name, "author")
            && current_user_can(ctx, p.cap_of("edit_others_posts"), &[])
        {
            rels.push("https://api.w.org/action-assign-author".into());
        }
        for t in rest_taxonomies(ctx, &self.post_type) {
            let base = tax_base(&t);
            let cap = |k: &str| t.cap.get(k).cloned().unwrap_or_default();
            let create_cap = if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &t.name) {
                cap("edit_terms")
            } else {
                cap("assign_terms")
            };
            if current_user_can(ctx, &create_cap, &[]) {
                rels.push(format!("https://api.w.org/action-create-{base}"));
            }
            if current_user_can(ctx, &cap("assign_terms"), &[]) {
                rels.push(format!("https://api.w.org/action-assign-{base}"));
            }
        }
        rels
    }

    // -----------------------------------------------------------------------------------
    // Schema & params
    // -----------------------------------------------------------------------------------

    pub(crate) fn posts_item_schema(&self, ctx: &Ctx) -> Value {
        let statuses: Vec<String> =
            rf_models::post_types::get_post_stati(ctx, &json!({"internal": false}), "and");
        let mut props = Map::new();
        props.insert("date".into(), json!({"description": tr(ctx, "The date the post was published, in the site's timezone."), "type": ["string", "null"], "format": "date-time", "context": ["view", "edit", "embed"]}));
        props.insert("date_gmt".into(), json!({"description": tr(ctx, "The date the post was published, as GMT."), "type": ["string", "null"], "format": "date-time", "context": ["view", "edit"]}));
        props.insert("guid".into(), json!({"description": tr(ctx, "The globally unique identifier for the post."), "type": "object", "context": ["view", "edit"], "readonly": true, "properties": {
            "raw": {"description": tr(ctx, "GUID for the post, as it exists in the database."), "type": "string", "context": ["edit"], "readonly": true},
            "rendered": {"description": tr(ctx, "GUID for the post, transformed for display."), "type": "string", "context": ["view", "edit"], "readonly": true}
        }}));
        props.insert("id".into(), json!({"description": tr(ctx, "Unique identifier for the post."), "type": "integer", "context": ["view", "edit", "embed"], "readonly": true}));
        props.insert("link".into(), json!({"description": tr(ctx, "URL to the post."), "type": "string", "format": "uri", "context": ["view", "edit", "embed"], "readonly": true}));
        props.insert("modified".into(), json!({"description": tr(ctx, "The date the post was last modified, in the site's timezone."), "type": "string", "format": "date-time", "context": ["view", "edit"], "readonly": true}));
        props.insert("modified_gmt".into(), json!({"description": tr(ctx, "The date the post was last modified, as GMT."), "type": "string", "format": "date-time", "context": ["view", "edit"], "readonly": true}));
        props.insert("slug".into(), json!({"description": tr(ctx, "An alphanumeric identifier for the post unique to its type."), "type": "string", "context": ["view", "edit", "embed"], "arg_options": {"sanitize_callback": "WP_REST_Posts_Controller::sanitize_slug"}}));
        props.insert("status".into(), json!({"description": tr(ctx, "A named status for the post."), "type": "string", "enum": statuses, "context": ["view", "edit"], "arg_options": {"validate_callback": "WP_REST_Posts_Controller::check_status"}}));
        props.insert("type".into(), json!({"description": tr(ctx, "Type of post."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true}));
        props.insert("password".into(), json!({"description": tr(ctx, "A password to protect access to the content and excerpt."), "type": "string", "context": ["edit"]}));
        let pto = pt(ctx, &self.post_type);
        if rf_models::post_types::is_post_type_object_viewable(ctx, pto) && pto.public {
            props.insert("permalink_template".into(), json!({"description": tr(ctx, "Permalink template for the post."), "type": "string", "context": ["edit"], "readonly": true}));
            props.insert("generated_slug".into(), json!({"description": tr(ctx, "Slug automatically generated from the post title."), "type": "string", "context": ["edit"], "readonly": true}));
            props.insert("class_list".into(), json!({"description": tr(ctx, "An array of the class names for the post container element."), "type": "array", "context": ["view", "edit"], "readonly": true, "items": {"type": "string"}}));
        }
        if pto.hierarchical {
            props.insert("parent".into(), json!({"description": tr(ctx, "The ID for the parent of the post."), "type": "integer", "context": ["view", "edit"]}));
        }
        self.add_supports_properties(ctx, &mut props);
        if self.post_type == "post" {
            props.insert("sticky".into(), json!({"description": tr(ctx, "Whether or not the post should be treated as sticky."), "type": "boolean", "context": ["view", "edit"]}));
        }
        props.insert("template".into(), json!({"description": tr(ctx, "The theme file to use to display the post."), "type": "string", "context": ["view", "edit"], "arg_options": {"validate_callback": "WP_REST_Posts_Controller::check_template"}}));
        self.add_taxonomy_properties(ctx, &mut props);
        let mut schema = json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": self.post_type,
            "type": "object",
            "properties": props,
        });
        let links = self.get_schema_links(ctx);
        if !links.is_empty() {
            schema["links"] = Value::Array(links);
        }
        self.apply_item_schema_filter(ctx, schema)
    }

    /// `rest_{$post_type}_item_schema` filter.
    pub fn apply_item_schema_filter(&self, ctx: &Ctx, schema: Value) -> Value {
        let tag = format!("rest_{}_item_schema", self.post_type);
        if has_filter(ctx, &tag) {
            apply_filters(ctx, &tag, schema, &[])
        } else {
            schema
        }
    }

    /// The `$post_type_attributes` switch of `get_item_schema()`.
    pub fn add_supports_properties(&self, ctx: &Ctx, props: &mut Map<String, Value>) {
        let attrs = [
            "title",
            "editor",
            "author",
            "excerpt",
            "thumbnail",
            "comments",
            "revisions",
            "page-attributes",
            "post-formats",
            "custom-fields",
        ];
        let fixed: Option<&[&str]> = match self.post_type.as_str() {
            "post" => Some(&[
                "title",
                "editor",
                "author",
                "excerpt",
                "thumbnail",
                "comments",
                "revisions",
                "post-formats",
                "custom-fields",
            ]),
            "page" => Some(&[
                "title",
                "editor",
                "author",
                "excerpt",
                "thumbnail",
                "comments",
                "revisions",
                "page-attributes",
                "custom-fields",
            ]),
            "attachment" => Some(&[
                "title",
                "author",
                "comments",
                "revisions",
                "custom-fields",
                "thumbnail",
            ]),
            _ => None,
        };
        for a in attrs {
            match fixed {
                Some(f) if !f.contains(&a) => continue,
                None if !rf_models::post_types::post_type_supports(ctx, &self.post_type, a) => {
                    continue;
                }
                _ => {}
            }
            match a {
                "title" => {
                    props.insert("title".into(), json!({"description": tr(ctx, "The title for the post."), "type": "object", "context": ["view", "edit", "embed"], "arg_options": {"sanitize_callback": null, "validate_callback": null}, "properties": {
                        "raw": {"description": tr(ctx, "Title for the post, as it exists in the database."), "type": "string", "context": ["edit"]},
                        "rendered": {"description": tr(ctx, "HTML title for the post, transformed for display."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true}
                    }}));
                }
                "editor" => {
                    props.insert("content".into(), json!({"description": tr(ctx, "The content for the post."), "type": "object", "context": ["view", "edit"], "arg_options": {"sanitize_callback": null, "validate_callback": null}, "properties": {
                        "raw": {"description": tr(ctx, "Content for the post, as it exists in the database."), "type": "string", "context": ["edit"]},
                        "rendered": {"description": tr(ctx, "HTML content for the post, transformed for display."), "type": "string", "context": ["view", "edit"], "readonly": true},
                        "block_version": {"description": tr(ctx, "Version of the content block format used by the post."), "type": "integer", "context": ["edit"], "readonly": true},
                        "protected": {"description": tr(ctx, "Whether the content is protected with a password."), "type": "boolean", "context": ["view", "edit", "embed"], "readonly": true}
                    }}));
                }
                "author" => {
                    props.insert("author".into(), json!({"description": tr(ctx, "The ID for the author of the post."), "type": "integer", "context": ["view", "edit", "embed"]}));
                }
                "excerpt" => {
                    props.insert("excerpt".into(), json!({"description": tr(ctx, "The excerpt for the post."), "type": "object", "context": ["view", "edit", "embed"], "arg_options": {"sanitize_callback": null, "validate_callback": null}, "properties": {
                        "raw": {"description": tr(ctx, "Excerpt for the post, as it exists in the database."), "type": "string", "context": ["edit"]},
                        "rendered": {"description": tr(ctx, "HTML excerpt for the post, transformed for display."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                        "protected": {"description": tr(ctx, "Whether the excerpt is protected with a password."), "type": "boolean", "context": ["view", "edit", "embed"], "readonly": true}
                    }}));
                }
                "thumbnail" => {
                    props.insert("featured_media".into(), json!({"description": tr(ctx, "The ID of the featured media for the post."), "type": "integer", "context": ["view", "edit", "embed"]}));
                }
                "comments" => {
                    props.insert("comment_status".into(), json!({"description": tr(ctx, "Whether or not comments are open on the post."), "type": "string", "enum": ["open", "closed"], "context": ["view", "edit"]}));
                    props.insert("ping_status".into(), json!({"description": tr(ctx, "Whether or not the post can be pinged."), "type": "string", "enum": ["open", "closed"], "context": ["view", "edit"]}));
                }
                "page-attributes" => {
                    props.insert("menu_order".into(), json!({"description": tr(ctx, "The order of the post in relation to other posts."), "type": "integer", "context": ["view", "edit"]}));
                }
                "post-formats" => {
                    props.insert("format".into(), json!({"description": tr(ctx, "The format for the post."), "type": "string", "enum": rf_models::posts::get_post_format_slugs(), "context": ["view", "edit"]}));
                }
                "custom-fields" => {
                    props.insert("meta".into(), self.meta.get_field_schema(ctx));
                }
                _ => {}
            }
        }
    }

    /// The taxonomy term-list properties of the item schema.
    pub fn add_taxonomy_properties(&self, ctx: &Ctx, props: &mut Map<String, Value>) {
        for t in rest_taxonomies(ctx, &self.post_type) {
            let base = tax_base(&t);
            props.insert(
                base,
                json!({
                    "description": sprintf(&tr(ctx, "The terms assigned to the post in the %s taxonomy."), &[&t.name]),
                    "type": "array",
                    "items": {"type": "integer"},
                    "context": ["view", "edit"],
                }),
            );
        }
    }

    /// `get_schema_links()`.
    pub fn get_schema_links(&self, ctx: &Ctx) -> Vec<Value> {
        let href = rf_core::links::rest_url(
            ctx,
            &format!("{}/{}/{{id}}", self.namespace, self.rest_base),
        );
        let mut links = Vec::new();
        if self.post_type != "attachment" {
            links.push(json!({"rel": "https://api.w.org/action-publish", "title": tr(ctx, "The current user can publish this post."), "href": href, "targetSchema": {"type": "object", "properties": {"status": {"type": "string", "enum": ["publish", "future"]}}}}));
        }
        links.push(json!({"rel": "https://api.w.org/action-unfiltered-html", "title": tr(ctx, "The current user can post unfiltered HTML markup and JavaScript."), "href": href, "targetSchema": {"type": "object", "properties": {"content": {"raw": {"type": "string"}}}}}));
        if self.post_type == "post" {
            links.push(json!({"rel": "https://api.w.org/action-sticky", "title": tr(ctx, "The current user can sticky this post."), "href": href, "targetSchema": {"type": "object", "properties": {"sticky": {"type": "boolean"}}}}));
        }
        if rf_models::post_types::post_type_supports(ctx, &self.post_type, "author") {
            links.push(json!({"rel": "https://api.w.org/action-assign-author", "title": tr(ctx, "The current user can change the author on this post."), "href": href, "targetSchema": {"type": "object", "properties": {"author": {"type": "integer"}}}}));
        }
        for t in rest_taxonomies(ctx, &self.post_type) {
            let base = tax_base(&t);
            let assign = sprintf(
                &tr(ctx, "The current user can assign terms in the %s taxonomy."),
                &[&t.name],
            );
            let create = sprintf(
                &tr(ctx, "The current user can create terms in the %s taxonomy."),
                &[&t.name],
            );
            let mut ts = Map::new();
            ts.insert(
                base.clone(),
                json!({"type": "array", "items": {"type": "integer"}}),
            );
            let ts = json!({"type": "object", "properties": ts});
            links.push(json!({"rel": format!("https://api.w.org/action-assign-{base}"), "title": assign, "href": href, "targetSchema": ts}));
            links.push(json!({"rel": format!("https://api.w.org/action-create-{base}"), "title": create, "href": href, "targetSchema": ts}));
        }
        links
    }

    pub(crate) fn posts_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut q = crate::controller::base_collection_params(self, ctx);
        if let Some(Value::Object(c)) = q.get_mut("context") {
            c.insert("default".into(), json!("view"));
        }
        q.insert("after".into(), json!({"description": tr(ctx, "Limit response to posts published after a given ISO8601 compliant date."), "type": "string", "format": "date-time"}));
        q.insert("modified_after".into(), json!({"description": tr(ctx, "Limit response to posts modified after a given ISO8601 compliant date."), "type": "string", "format": "date-time"}));
        if rf_models::post_types::post_type_supports(ctx, &self.post_type, "author") {
            q.insert("author".into(), json!({"description": tr(ctx, "Limit result set to posts assigned to specific authors."), "type": "array", "items": {"type": "integer"}, "default": []}));
            q.insert("author_exclude".into(), json!({"description": tr(ctx, "Ensure result set excludes posts assigned to specific authors."), "type": "array", "items": {"type": "integer"}, "default": []}));
        }
        q.insert("before".into(), json!({"description": tr(ctx, "Limit response to posts published before a given ISO8601 compliant date."), "type": "string", "format": "date-time"}));
        q.insert("modified_before".into(), json!({"description": tr(ctx, "Limit response to posts modified before a given ISO8601 compliant date."), "type": "string", "format": "date-time"}));
        q.insert("exclude".into(), json!({"description": tr(ctx, "Ensure result set excludes specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        q.insert("include".into(), json!({"description": tr(ctx, "Limit result set to specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        let page_attrs = self.post_type == "page"
            || rf_models::post_types::post_type_supports(ctx, &self.post_type, "page-attributes");
        if page_attrs {
            q.insert("menu_order".into(), json!({"description": tr(ctx, "Limit result set to posts with a specific menu_order value."), "type": "integer"}));
        }
        q.insert("search_semantics".into(), json!({"description": tr(ctx, "How to interpret the search input."), "type": "string", "enum": ["exact"]}));
        q.insert("offset".into(), json!({"description": tr(ctx, "Offset the result set by a specific number of items."), "type": "integer"}));
        q.insert("order".into(), json!({"description": tr(ctx, "Order sort attribute ascending or descending."), "type": "string", "default": "desc", "enum": ["asc", "desc"]}));
        let mut orderby_enum = vec![
            "author",
            "date",
            "id",
            "include",
            "modified",
            "parent",
            "relevance",
            "slug",
            "include_slugs",
            "title",
        ];
        if page_attrs {
            orderby_enum.push("menu_order");
        }
        q.insert("orderby".into(), json!({"description": tr(ctx, "Sort collection by post attribute."), "type": "string", "default": "date", "enum": orderby_enum}));
        let pto = pt(ctx, &self.post_type);
        if pto.hierarchical || self.post_type == "attachment" {
            q.insert("parent".into(), json!({"description": tr(ctx, "Limit result set to items with particular parent IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
            q.insert("parent_exclude".into(), json!({"description": tr(ctx, "Limit result set to all items except those of a particular parent ID."), "type": "array", "items": {"type": "integer"}, "default": []}));
        }
        q.insert("search_columns".into(), json!({"default": [], "description": tr(ctx, "Array of column names to be searched."), "type": "array", "items": {"enum": ["post_title", "post_content", "post_excerpt"], "type": "string"}}));
        q.insert("slug".into(), json!({"description": tr(ctx, "Limit result set to posts with one or more specific slugs."), "type": "array", "items": {"type": "string"}}));
        let mut stati: Vec<String> = rf_models::post_types::get_post_stati(ctx, &json!({}), "and");
        stati.push("any".into());
        q.insert("status".into(), json!({"default": "publish", "description": tr(ctx, "Limit result set to posts assigned one or more statuses."), "type": "array", "items": {"enum": stati, "type": "string"}, "sanitize_callback": "WP_REST_Posts_Controller::sanitize_post_statuses"}));
        let mut q = self.prepare_taxonomy_limit_schema(ctx, q);
        if self.post_type == "post" {
            q.insert("sticky".into(), json!({"description": tr(ctx, "Limit result set to items that are sticky."), "type": "boolean"}));
            q.insert("ignore_sticky".into(), json!({"description": tr(ctx, "Whether to ignore sticky posts or not."), "type": "boolean", "default": true}));
        }
        if rf_models::post_types::post_type_supports(ctx, &self.post_type, "post-formats") {
            q.insert("format".into(), json!({"description": tr(ctx, "Limit result set to items assigned one or more given formats."), "type": "array", "uniqueItems": true, "items": {"enum": rf_models::posts::get_post_format_slugs(), "type": "string"}}));
        }
        let tag = format!("rest_{}_collection_params", self.post_type);
        if has_filter(ctx, &tag) {
            return to_map(&apply_filters(
                ctx,
                &tag,
                Value::Object(q),
                &[pto.to_value()],
            ));
        }
        q
    }

    /// `prepare_taxonomy_limit_schema( $query_params )`.
    pub fn prepare_taxonomy_limit_schema(
        &self,
        ctx: &Ctx,
        mut q: Map<String, Value>,
    ) -> Map<String, Value> {
        let taxes = rest_taxonomies(ctx, &self.post_type);
        if taxes.is_empty() {
            return q;
        }
        q.insert("tax_relation".into(), json!({"description": tr(ctx, "Limit result set based on relationship between multiple taxonomies."), "type": "string", "enum": ["AND", "OR"]}));
        let limit = |desc: String, with_operator: bool| {
            let mut props = json!({
                "terms": {"description": tr(ctx, "Term IDs."), "type": "array", "items": {"type": "integer"}, "default": []},
                "include_children": {"description": tr(ctx, "Whether to include child terms in the terms limiting the result set."), "type": "boolean", "default": false},
            });
            if with_operator {
                props["operator"] = json!({"description": tr(ctx, "Whether items must be assigned all or any of the specified terms."), "type": "string", "enum": ["AND", "OR"], "default": "OR"});
            }
            json!({
                "description": desc,
                "type": ["object", "array"],
                "oneOf": [
                    {"title": tr(ctx, "Term ID List"), "description": tr(ctx, "Match terms with the listed IDs."), "type": "array", "items": {"type": "integer"}},
                    {"title": tr(ctx, "Term ID Taxonomy Query"), "description": tr(ctx, "Perform an advanced term query."), "type": "object", "properties": props, "additionalProperties": false},
                ],
            })
        };
        let inc_desc = tr(
            ctx,
            "Limit result set to items with specific terms assigned in the %s taxonomy.",
        );
        let exc_desc = tr(
            ctx,
            "Limit result set to items except those with specific terms assigned in the %s taxonomy.",
        );
        for t in taxes {
            let base = tax_base(&t);
            let mut inc = limit(sprintf(&inc_desc, &[&base]), true);
            let mut exc = limit(sprintf(&exc_desc, &[&base]), false);
            if !t.hierarchical {
                for s in [&mut inc, &mut exc] {
                    if let Some(Value::Object(p)) = s.pointer_mut("/oneOf/1/properties") {
                        p.shift_remove("include_children");
                    }
                }
            }
            q.insert(base.clone(), inc);
            q.insert(format!("{base}_exclude"), exc);
        }
        q
    }

    /// `sanitize_post_statuses( $statuses, $request, $parameter )`.
    pub fn sanitize_post_statuses(
        &self,
        ctx: &Ctx,
        statuses: &Value,
        request: &RestRequest,
        parameter: &str,
    ) -> RfResult<Value> {
        let statuses = wp_parse_slug_list(ctx, statuses);
        let default = request
            .get_attributes()
            .and_then(|h| {
                h.args
                    .get("status")
                    .and_then(|a| a.schema.get("default").cloned())
            })
            .map(|v| to_php_string(&v))
            .unwrap_or_default();
        let p = pt(ctx, &self.post_type);
        for status in &statuses {
            if *status == default {
                continue;
            }
            if current_user_can(ctx, p.cap_of("edit_posts"), &[])
                || (status == "private"
                    && current_user_can(ctx, p.cap_of("read_private_posts"), &[]))
            {
                if let Err(e) =
                    crate::api::rest_validate_request_arg(ctx, &json!(status), request, parameter)
                {
                    return wp_err(e);
                }
            } else {
                return rest_error(
                    "rest_forbidden_status",
                    tr(ctx, "Status is forbidden."),
                    rest_authorization_required_code(ctx),
                );
            }
        }
        Ok(json!(statuses))
    }
}

fn set_sub(data: &mut Map<String, Value>, key: &str, sub: &str, v: Value) {
    let e = data.entry(key.to_string()).or_insert_with(|| json!({}));
    if !e.is_object() {
        *e = json!({});
    }
    e[sub] = v;
}

/// `insert_hooked_blocks_into_rest_response( $response, $post )` (blocks.php).
pub fn insert_hooked_blocks_into_rest_response(
    ctx: &Ctx,
    response: &mut RestResponse,
    post: &Post,
) {
    let raw = response
        .data
        .pointer("/content/raw")
        .cloned()
        .unwrap_or(Value::Null);
    if !truthy(&raw) {
        return;
    }
    let mut at_root = json!([]);
    let pv = post_hook_value(post);
    let new_raw = rf_blocks::block_hooks::apply_block_hooks_to_content_from_post_object(
        ctx,
        &to_php_string(&raw),
        Some(&pv),
        rf_blocks::block_hooks::HookedBlocksCallback::InsertAndSetIgnored,
        Some(&mut at_root),
    );
    response.data["content"]["raw"] = json!(new_raw);
    if truthy(&at_root) {
        if !response.data.get("meta").is_some_and(Value::is_object) {
            response.data["meta"] = json!({});
        }
        response.data["meta"]["_wp_ignored_hooked_blocks"] =
            json!(rf_core::util::wp_json_encode(&at_root));
    }
    let rendered = response
        .data
        .pointer("/content/rendered")
        .cloned()
        .unwrap_or(Value::Null);
    if !truthy(&rendered) {
        return;
    }
    let id = "apply_block_hooks_to_content_from_post_object";
    let saved = rf_core::hooks::get_callback(ctx, "the_content", id);
    if let Some((prio, _)) = &saved {
        remove_filter(ctx, "the_content", id, Some(*prio));
    }
    let r = rf_core::hooks::apply_filters_str(ctx, "the_content", new_raw, &[]);
    response.data["content"]["rendered"] = json!(r);
    if let Some((prio, cb)) = saved {
        rf_core::hooks::add_filter_arc(ctx, "the_content", id, prio, cb);
    }
}

/// `get_page_template_slug( $post )`.
pub fn get_page_template_slug(ctx: &Ctx, post_id: u64) -> RfResult<String> {
    let t = to_php_string(&rf_models::meta::get_post_meta(
        ctx,
        post_id,
        "_wp_page_template",
        true,
    )?);
    if t.is_empty() || t == "default" {
        return Ok(String::new());
    }
    Ok(t)
}

/// `is_user_member_of_blog( $user_id )` (single site: the user has capabilities on it).
pub fn is_user_member_of_blog(ctx: &Ctx, user_id: u64) -> bool {
    if user_id == 0 {
        return false;
    }
    match rf_models::users::get_userdata(ctx, user_id) {
        Ok(Some(_)) => {
            let key = format!("{}capabilities", ctx.db().prefix);
            let caps = rf_models::users::get_user_meta(ctx, user_id, &key, true);
            truthy(&caps) || rf_models::capabilities::is_super_admin(ctx, user_id)
        }
        _ => false,
    }
}

/// `get_post_class( '', $post )` (post-template.php).
pub fn get_post_class(ctx: &Ctx, post: &Post) -> RfResult<Vec<String>> {
    let mut classes: Vec<String> = vec![format!("post-{}", post.id)];
    if !ctx.is_admin() {
        classes.push(post.post_type.clone());
    }
    classes.push(format!("type-{}", post.post_type));
    classes.push(format!("status-{}", post.post_status));
    if rf_models::post_types::post_type_supports(ctx, &post.post_type, "post-formats") {
        match rf_models::posts::get_post_format(ctx, post.id)? {
            Some(f) if !f.is_empty() => classes.push(format!(
                "format-{}",
                rf_formatting::sanitize::sanitize_html_class(ctx, &f, "")
            )),
            _ => classes.push("format-standard".into()),
        }
    }
    let required = rf_models::posts::post_password_required(ctx, post.id)?;
    if required {
        classes.push("post-password-required".into());
    } else if !post.post_password.is_empty() {
        classes.push("post-password-protected".into());
    }
    let has_thumb = rf_models::attachments::get_post_thumbnail_id(ctx, post.id)?.unwrap_or(0) > 0;
    if crate::bridges::current_theme_supports(ctx, "post-thumbnails")
        && has_thumb
        && post.post_type != "attachment"
        && !required
    {
        classes.push("has-post-thumbnail".into());
    }
    if rf_models::posts::is_sticky(ctx, post.id) && ctx.is_admin() {
        classes.push("status-sticky".into());
    }
    classes.push("hentry".into());
    let mut taxonomies: Value = json!(rf_models::taxonomies::get_taxonomies(
        ctx,
        &json!({"public": true}),
        "and"
    ));
    if has_filter(ctx, "post_class_taxonomies") {
        taxonomies = apply_filters(
            ctx,
            "post_class_taxonomies",
            taxonomies,
            &[json!(post.id), json!(classes), json!([])],
        );
    }
    for tax in crate::util::to_array_values(&taxonomies)
        .iter()
        .map(to_php_string)
    {
        if !rf_models::taxonomies::is_object_in_taxonomy(ctx, &post.post_type, &tax) {
            continue;
        }
        let terms = match rf_models::terms::get_the_terms(ctx, post.id, &tax)? {
            Ok(Some(t)) => t,
            _ => vec![],
        };
        for term in terms {
            if term.slug.is_empty() {
                continue;
            }
            let mut term_class = rf_formatting::sanitize::sanitize_html_class(
                ctx,
                &term.slug,
                &term.term_id.to_string(),
            );
            if rf_core::php::is_numeric(&term_class) || term_class.trim_matches('-').is_empty() {
                term_class = term.term_id.to_string();
            }
            if tax == "post_tag" {
                classes.push(format!("tag-{term_class}"));
            } else {
                classes.push(rf_formatting::sanitize::sanitize_html_class(
                    ctx,
                    &format!("{tax}-{term_class}"),
                    &format!("{tax}-{}", term.term_id),
                ));
            }
        }
    }
    let mut classes: Vec<String> = classes
        .iter()
        .map(|c| rf_formatting::escape::esc_attr(ctx, c))
        .collect();
    if has_filter(ctx, "post_class") {
        let v = apply_filters(
            ctx,
            "post_class",
            json!(classes),
            &[json!([]), json!(post.id)],
        );
        classes = array_values(&v).iter().map(to_php_string).collect();
    }
    let mut out: Vec<String> = Vec::new();
    for c in classes {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    Ok(out)
}

/// `get_sample_permalink()` fallback: the permalink with `%postname%` / `%pagename%`
/// placeholders (pretty permalinks) and the generated slug.
pub fn sample_permalink_fallback(ctx: &Ctx, post: &Post) -> (String, String) {
    // get_sample_permalink( $post->ID, $post->post_title, '' ).
    let structure = rf_core::options::get_option_str(ctx, "permalink_structure");
    let pto = rf_models::post_types::get_post_type_object(ctx, &post.post_type);
    let mut p = post.clone();
    // Hack: get_permalink() would return plain permalink for drafts, so we will fake
    // that our post is published.
    if ["auto-draft", "draft", "pending", "future"].contains(&p.post_status.as_str()) {
        p.post_status = "publish".into();
    }
    // `$name` is '' (not null): the title becomes the name.
    let name = rf_formatting::sanitize::sanitize_title(
        ctx,
        &post.post_title,
        &post.id.to_string(),
        "save",
    );
    p.post_name = rf_models::posts::wp_unique_post_slug(
        ctx,
        &name,
        p.id,
        &p.post_status,
        &p.post_type,
        p.post_parent,
    )
    .unwrap_or(name);
    let mut link = rf_models::posts::get_permalink(ctx, &p).unwrap_or_default();
    // TODO(rf-rewrite): `get_permalink( $post, true )` (leavename) with `filter = sample`;
    // pretty permalinks are approximated by swapping the name for its rewrite tag.
    if !structure.is_empty() && pto.is_some_and(|t| t.public) && !p.post_name.is_empty() {
        let placeholder = if pto.is_some_and(|t| t.hierarchical) {
            "%pagename%"
        } else {
            "%postname%"
        };
        if let Some(i) = link.rfind(&format!("/{}", p.post_name)) {
            link.replace_range(i + 1..i + 1 + p.post_name.len(), placeholder);
        }
    }
    let slug = rf_core::hooks::apply_filters_str(
        ctx,
        "editable_slug",
        p.post_name.clone(),
        &[crate::util::post_hook_value(&p)],
    );
    (link, slug)
}

/// Is `e` a returned `WP_Error`?
pub fn is_wp(e: &RfError) -> bool {
    matches!(e, RfError::Wp(_))
}

/// `update_post_author_caches( $posts )` + `update_post_parent_caches( $posts )`, as
/// `WP_REST_Posts_Controller::get_items()` runs them before preparing the items.
pub(crate) fn prime_author_and_parent_caches(ctx: &Ctx, posts: &[Post]) -> RfResult<()> {
    let mut authors: Vec<u64> = Vec::new();
    let mut parents: Vec<u64> = Vec::new();
    for p in posts {
        if p.post_author > 0 && !authors.contains(&p.post_author) {
            authors.push(p.post_author);
        }
        if p.post_parent > 0 && !parents.contains(&p.post_parent) {
            parents.push(p.post_parent);
        }
    }
    // cache_users( array() ) is a no-op in PHP (update_meta_cache of nothing).
    if !authors.is_empty() {
        rf_models::users::cache_users(ctx, &authors)?;
    }
    if !parents.is_empty() {
        rf_models::posts::_prime_post_caches(ctx, &parents, true)?;
    }
    Ok(())
}
