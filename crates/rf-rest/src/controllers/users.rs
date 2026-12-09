//! `WP_REST_Users_Controller` (class-wp-rest-users-controller.php).

use crate::api::{
    rest_authorization_required_code, rest_get_avatar_sizes, rest_get_avatar_urls,
    rest_is_field_included,
};
use crate::controller::{
    RestController, SchemaCache, add_pagination, base_collection_params, rest_error, wp_err,
};
use crate::fields::MetaFields;
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{
    CREATABLE, DELETABLE, EDITABLE, READABLE, RestArg, RestEndpoint, RouteArgs, SchemaCallback,
    args_from_value,
};
use crate::util::tr;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::User;
use rf_models::capabilities::current_user_can;
use rf_models::users::query::{UserQuery, UserQueryResult};
use std::rc::Rc;

/// `WP_REST_Users_Controller`.
pub struct UsersController {
    /// `$this->meta`.
    pub meta: MetaFields,
    allow_batch: Value,
    schema: SchemaCache,
}

impl RestController for UsersController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "users".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        let mut locales = vec![json!(""), json!("en_US")];
        locales.extend(
            rf_l10n::l10n::get_available_languages(ctx, None)
                .into_iter()
                .map(Value::String),
        );
        let mut schema = json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "user",
            "type": "object",
            "properties": {
                "id": {"description": t("Unique identifier for the user."), "type": "integer", "context": ["embed", "view", "edit"], "readonly": true},
                "username": {"description": t("Login name for the user."), "type": "string", "context": ["edit"], "required": true, "arg_options": {"sanitize_callback": "WP_REST_Users_Controller::check_username"}},
                "name": {"description": t("Display name for the user."), "type": "string", "context": ["embed", "view", "edit"], "arg_options": {"sanitize_callback": "sanitize_text_field"}},
                "first_name": {"description": t("First name for the user."), "type": "string", "context": ["edit"], "arg_options": {"sanitize_callback": "sanitize_text_field"}},
                "last_name": {"description": t("Last name for the user."), "type": "string", "context": ["edit"], "arg_options": {"sanitize_callback": "sanitize_text_field"}},
                "email": {"description": t("The email address for the user."), "type": "string", "format": "email", "context": ["edit"], "required": true},
                "url": {"description": t("URL of the user."), "type": "string", "format": "uri", "context": ["embed", "view", "edit"]},
                "description": {"description": t("Description of the user."), "type": "string", "context": ["embed", "view", "edit"]},
                "link": {"description": t("Author URL of the user."), "type": "string", "format": "uri", "context": ["embed", "view", "edit"], "readonly": true},
                "locale": {"description": t("Locale for the user."), "type": "string", "enum": locales, "context": ["edit"]},
                "nickname": {"description": t("The nickname for the user."), "type": "string", "context": ["edit"], "arg_options": {"sanitize_callback": "sanitize_text_field"}},
                "slug": {"description": t("An alphanumeric identifier for the user."), "type": "string", "context": ["embed", "view", "edit"], "arg_options": {"sanitize_callback": "WP_REST_Users_Controller::sanitize_slug"}},
                "registered_date": {"description": t("Registration date for the user."), "type": "string", "format": "date-time", "context": ["edit"], "readonly": true},
                "roles": {"description": t("Roles assigned to the user."), "type": "array", "items": {"type": "string"}, "context": ["edit"]},
                "password": {"description": t("Password for the user (never included)."), "type": "string", "context": [], "required": true, "arg_options": {"sanitize_callback": "WP_REST_Users_Controller::check_user_password"}},
                "capabilities": {"description": t("All capabilities assigned to the user."), "type": "object", "context": ["edit"], "readonly": true},
                "extra_capabilities": {"description": t("Any extra capabilities assigned to the user."), "type": "object", "context": ["edit"], "readonly": true}
            }
        });
        let props = schema["properties"].as_object_mut().expect("properties");
        if truthy(&rf_core::options::get_option(ctx, "show_avatars")) {
            let mut ap = Map::new();
            for size in rest_get_avatar_sizes(ctx) {
                ap.insert(
                    size.to_string(),
                    json!({
                        "description": crate::util::sprintf(&t("Avatar URL with image size of %d pixels."), &[&size.to_string()]),
                        "type": "string", "format": "uri", "context": ["embed", "view", "edit"]
                    }),
                );
            }
            props.insert(
                "avatar_urls".into(),
                json!({"description": t("Avatar URLs for the user."), "type": "object", "context": ["embed", "view", "edit"], "readonly": true,
                       "properties": if ap.is_empty() { json!([]) } else { Value::Object(ap) }}),
            );
        }
        props.insert("meta".into(), self.meta.get_field_schema(ctx));
        schema
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let t = |s: &str| tr(ctx, s);
        let mut q = base_collection_params(self, ctx);
        if let Some(Value::Object(c)) = q.get_mut("context") {
            c.insert("default".into(), json!("view"));
        }
        // `get_post_types( array( "show_in_rest" => true ) )`: keyed by name (a JSON object).
        let types: Map<String, Value> =
            rf_models::post_types::get_post_types(ctx, &json!({"show_in_rest": true}), "and")
                .into_iter()
                .map(|n| (n.clone(), json!(n)))
                .collect();
        q.insert("exclude".into(), json!({"description": t("Ensure result set excludes specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        q.insert("include".into(), json!({"description": t("Limit result set to specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        q.insert("offset".into(), json!({"description": t("Offset the result set by a specific number of items."), "type": "integer"}));
        q.insert("order".into(), json!({"default": "asc", "description": t("Order sort attribute ascending or descending."), "enum": ["asc", "desc"], "type": "string"}));
        q.insert(
            "orderby".into(),
            json!({"default": "name", "description": t("Sort collection by user attribute."), "enum": ["id", "include", "name", "registered_date", "slug", "include_slugs", "email", "url"], "type": "string"}),
        );
        q.insert("slug".into(), json!({"description": t("Limit result set to users with one or more specific slugs."), "type": "array", "items": {"type": "string"}}));
        q.insert(
            "roles".into(),
            json!({"description": t("Limit result set to users matching at least one specific role provided. Accepts csv list or single role."), "type": "array", "items": {"type": "string"}}),
        );
        q.insert(
            "capabilities".into(),
            json!({"description": t("Limit result set to users matching at least one specific capability provided. Accepts csv list or single capability."), "type": "array", "items": {"type": "string"}}),
        );
        q.insert("who".into(), json!({"description": t("Limit result set to users who are considered authors."), "type": "string", "enum": ["authors"]}));
        q.insert(
            "has_published_posts".into(),
            json!({"description": t("Limit result set to users who have published posts."), "type": ["boolean", "array"], "items": {"type": "string", "enum": types}}),
        );
        q.insert(
            "search_columns".into(),
            json!({"default": [], "description": t("Array of column names to be searched."), "type": "array", "items": {"enum": ["email", "name", "id", "username", "slug"], "type": "string"}}),
        );
        if has_filter(ctx, "rest_user_collection_params") {
            return crate::util::to_map(&apply_filters(
                ctx,
                "rest_user_collection_params",
                Value::Object(q),
                &[],
            ));
        }
        q
    }
}

fn rest_post_type_names(ctx: &Ctx) -> Vec<String> {
    rf_models::post_types::get_post_types(ctx, &json!({"show_in_rest": true}), "and")
}

impl UsersController {
    /// `__construct()`.
    pub fn new(_ctx: &Ctx) -> UsersController {
        UsersController {
            meta: MetaFields::user(),
            allow_batch: json!({"v1": true}),
            schema: SchemaCache::default(),
        }
    }

    /// Resolves named `arg_options` callbacks.
    pub fn resolver(self: &Rc<Self>) -> impl Fn(&str) -> Option<crate::server::ArgCallback> {
        let me = self.clone();
        move |name: &str| -> Option<crate::server::ArgCallback> {
            let c = me.clone();
            Some(match name {
                "WP_REST_Users_Controller::sanitize_slug" => {
                    Rc::new(move |ctx, v, _, _| Ok(json!(c.sanitize_slug(ctx, &to_php_string(v)))))
                }
                "WP_REST_Users_Controller::check_username" => {
                    Rc::new(|ctx, v, _, _| Self::check_username(ctx, v))
                }
                "WP_REST_Users_Controller::check_user_password" => {
                    Rc::new(|ctx, v, _, _| Self::check_user_password(ctx, v))
                }
                "WP_REST_Users_Controller::check_reassign" => {
                    Rc::new(|ctx, v, _, _| Self::check_reassign(ctx, v))
                }
                "WP_REST_Meta_Fields::check_meta_is_array" => {
                    Rc::new(|_, v, _, _| Ok(MetaFields::check_meta_is_array(v)))
                }
                _ => return None,
            })
        }
    }

    fn args(self: &Rc<Self>, v: Map<String, Value>) -> IndexMap<String, RestArg> {
        let r = self.resolver();
        args_from_value(&Value::Object(v), Some(&r))
    }

    fn delete_args(self: &Rc<Self>, ctx: &Ctx) -> IndexMap<String, RestArg> {
        let v = json!({
            "force": {"type": "boolean", "default": false, "description": tr(ctx, "Required to be true, as users do not support trashing.")},
            "reassign": {"type": "integer", "description": tr(ctx, "Reassign the deleted user's posts and links to this user ID."), "required": true, "sanitize_callback": "WP_REST_Users_Controller::check_reassign"}
        });
        self.args(crate::util::to_map(&v))
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema_cb = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as SchemaCallback
        };
        let c = (self.clone(), self.clone(), self.clone(), self.clone());
        let eps = vec![
            RestEndpoint::new(READABLE)
                .callback(move |ctx, r| c.0.get_items(ctx, r))
                .permission(move |ctx, r| c.1.get_items_permissions_check(ctx, r))
                .args(self.args(self.get_collection_params(ctx))),
            RestEndpoint::new(CREATABLE)
                .callback(move |ctx, r| c.2.create_item(ctx, r))
                .permission(move |ctx, r| c.3.create_item_permissions_check(ctx, r))
                .args(self.args(self.get_endpoint_args_for_item_schema(ctx, CREATABLE))),
        ];
        let ra = RouteArgs::new(eps)
            .schema_rc(schema_cb.clone())
            .allow_batch(self.allow_batch.clone());
        crate::api::register_rest_route(ctx, "wp/v2", "/users", ra, false);

        let ctx_arg = || {
            let mut m = Map::new();
            m.insert(
                "context".into(),
                self.get_context_param(ctx, json!({"default": "view"})),
            );
            m
        };
        let c = (
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
        );
        let eps = vec![
            RestEndpoint::new(READABLE)
                .callback(move |ctx, r| c.0.get_item(ctx, r))
                .permission(move |ctx, r| c.1.get_item_permissions_check(ctx, r))
                .args(self.args(ctx_arg())),
            RestEndpoint::new(EDITABLE)
                .callback(move |ctx, r| c.2.update_item(ctx, r))
                .permission(move |ctx, r| c.3.update_item_permissions_check(ctx, r))
                .args(self.args(self.get_endpoint_args_for_item_schema(ctx, EDITABLE))),
            RestEndpoint::new(DELETABLE)
                .callback(move |ctx, r| c.4.delete_item(ctx, r))
                .permission(move |ctx, r| c.5.delete_item_permissions_check(ctx, r))
                .args(self.delete_args(ctx)),
        ];
        let mut ra = RouteArgs::new(eps)
            .schema_rc(schema_cb.clone())
            .allow_batch(self.allow_batch.clone());
        ra.args = args_from_value(
            &json!({"id": {"description": tr(ctx, "Unique identifier for the user."), "type": "integer"}}),
            None,
        );
        crate::api::register_rest_route(ctx, "wp/v2", "/users/(?P<id>[\\d]+)", ra, false);

        let c = (
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
        );
        let eps = vec![
            RestEndpoint::new(READABLE)
                .public()
                .callback(move |ctx, r| c.0.get_current_item(ctx, r))
                .args(self.args(ctx_arg())),
            RestEndpoint::new(EDITABLE)
                .callback(move |ctx, r| c.1.update_current_item(ctx, r))
                .permission(move |ctx, r| c.2.update_current_item_permissions_check(ctx, r))
                .args(self.args(self.get_endpoint_args_for_item_schema(ctx, EDITABLE))),
            RestEndpoint::new(DELETABLE)
                .callback(move |ctx, r| c.3.delete_current_item(ctx, r))
                .permission(move |ctx, r| c.4.delete_current_item_permissions_check(ctx, r))
                .args(self.delete_args(ctx)),
        ];
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            "/users/me",
            RouteArgs::new(eps).schema_rc(schema_cb),
            false,
        );
    }

    /// `check_reassign( $value, $request, $param )`.
    pub fn check_reassign(ctx: &Ctx, value: &Value) -> RfResult<Value> {
        if crate::util::is_numeric(value) {
            return Ok(value.clone());
        }
        if !truthy(value) || value == &json!("false") {
            return Ok(json!(false));
        }
        rest_error(
            "rest_invalid_param",
            tr(ctx, "Invalid user parameter(s)."),
            400,
        )
    }

    /// `check_username( $value, $request, $param )`.
    pub fn check_username(ctx: &Ctx, value: &Value) -> RfResult<Value> {
        let username = to_php_string(value);
        if !rf_models::users::validate_username(ctx, &username) {
            return rest_error(
                "rest_user_invalid_username",
                tr(
                    ctx,
                    "This username is invalid because it uses illegal characters. Please enter a valid username.",
                ),
                400,
            );
        }
        let illegal = apply_filters(ctx, "illegal_user_logins", json!([]), &[]);
        let lower = username.to_lowercase();
        if crate::util::array_values(&illegal)
            .iter()
            .any(|v| to_php_string(v).to_lowercase() == lower)
        {
            return rest_error(
                "rest_user_invalid_username",
                tr(ctx, "Sorry, that username is not allowed."),
                400,
            );
        }
        Ok(json!(username))
    }

    /// `check_user_password( $value, $request, $param )`.
    pub fn check_user_password(ctx: &Ctx, value: &Value) -> RfResult<Value> {
        let password = to_php_string(value);
        if password.is_empty() || password == "0" {
            return rest_error(
                "rest_user_invalid_password",
                tr(ctx, "Passwords cannot be empty."),
                400,
            );
        }
        if password.contains('\\') {
            return rest_error(
                "rest_user_invalid_password",
                crate::util::sprintf(
                    &tr(ctx, "Passwords cannot contain the \"%s\" character."),
                    &["\\"],
                ),
                400,
            );
        }
        Ok(json!(password))
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let code = rest_authorization_required_code(ctx);
        let list_users = || current_user_can(ctx, "list_users", &[]);
        if truthy(&request.get_param("roles")) && !list_users() {
            return rest_error(
                "rest_user_cannot_view",
                tr(ctx, "Sorry, you are not allowed to filter users by role."),
                code,
            );
        }
        if truthy(&request.get_param("capabilities")) && !list_users() {
            return rest_error(
                "rest_user_cannot_view",
                tr(
                    ctx,
                    "Sorry, you are not allowed to filter users by capability.",
                ),
                code,
            );
        }
        if request.param_str("context") == "edit" && !list_users() {
            return rest_error(
                "rest_forbidden_context",
                tr(ctx, "Sorry, you are not allowed to edit users."),
                code,
            );
        }
        let orderby = request.get_param("orderby");
        if (orderby == json!("email") || orderby == json!("registered_date")) && !list_users() {
            return rest_error(
                "rest_forbidden_orderby",
                tr(
                    ctx,
                    "Sorry, you are not allowed to order users by this parameter.",
                ),
                code,
            );
        }
        if request.get_param("who") == json!("authors") {
            for t in rf_models::post_types::get_post_types_objects(
                ctx,
                &json!({"show_in_rest": true}),
                "and",
            ) {
                if rf_models::post_types::post_type_supports(ctx, &t.name, "author")
                    && current_user_can(ctx, t.cap_of("edit_posts"), &[])
                {
                    return Ok(true);
                }
            }
            return rest_error(
                "rest_forbidden_who",
                tr(
                    ctx,
                    "Sorry, you are not allowed to query users by this parameter.",
                ),
                code,
            );
        }
        Ok(true)
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let registered = self.get_collection_params(ctx);
        let mappings = [
            ("exclude", "exclude"),
            ("include", "include"),
            ("order", "order"),
            ("per_page", "number"),
            ("search", "search"),
            ("roles", "role__in"),
            ("capabilities", "capability__in"),
            ("slug", "nicename__in"),
        ];
        let mut args = Map::new();
        for (api, wp) in mappings {
            if registered.contains_key(api) && request.isset(api) {
                args.insert(wp.into(), request.get_param(api));
            }
        }
        if registered.contains_key("offset") && truthy(&request.get_param("offset")) {
            args.insert("offset".into(), request.get_param("offset"));
        } else {
            let page = crate::util::int(&request.get_param("page"));
            let number = args.get("number").map(crate::util::int).unwrap_or(0);
            args.insert("offset".into(), json!((page - 1) * number));
        }
        if registered.contains_key("orderby") {
            let ob = match request.param_str("orderby").as_str() {
                "id" => json!("ID"),
                "include" => json!("include"),
                "name" => json!("display_name"),
                "registered_date" => json!("registered"),
                "slug" => json!("user_nicename"),
                "include_slugs" => json!("nicename__in"),
                "email" => json!("user_email"),
                "url" => json!("user_url"),
                _ => Value::Null,
            };
            args.insert("orderby".into(), ob);
        }
        let list_users = current_user_can(ctx, "list_users", &[]);
        if registered.contains_key("who") && request.get_param("who") == json!("authors") {
            args.insert("who".into(), json!("authors"));
        } else if !list_users {
            args.insert(
                "has_published_posts".into(),
                json!(rest_post_type_names(ctx)),
            );
        }
        let hpp = request.get_param("has_published_posts");
        if truthy(&hpp) {
            let v = if hpp == json!(true) {
                json!(rest_post_type_names(ctx))
            } else if hpp.is_array() || hpp.is_object() {
                hpp
            } else {
                json!([hpp])
            };
            args.insert("has_published_posts".into(), v);
        }
        if args.get("search").is_some_and(truthy) {
            if !list_users {
                args.insert(
                    "search_columns".into(),
                    json!(["ID", "user_login", "user_nicename", "display_name"]),
                );
            }
            let valid: Vec<String> = args
                .get("search_columns")
                .map(crate::util::wp_parse_list_str)
                .unwrap_or_else(|| {
                    [
                        "ID",
                        "user_login",
                        "user_nicename",
                        "user_email",
                        "display_name",
                    ]
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
                });
            let mut cols: Vec<String> = Vec::new();
            for c in crate::util::array_values(&request.get_param("search_columns")) {
                let mapped = match to_php_string(&c).as_str() {
                    "id" => "ID",
                    "username" => "user_login",
                    "slug" => "user_nicename",
                    "email" => "user_email",
                    "name" => "display_name",
                    _ => "",
                }
                .to_string();
                if valid.contains(&mapped) {
                    cols.push(mapped);
                }
            }
            if !cols.is_empty() {
                args.insert("search_columns".into(), json!(cols));
            }
            let s = to_php_string(&args["search"]);
            args.insert("search".into(), json!(format!("*{s}*")));
        }
        let is_head = request.is_method("HEAD");
        if is_head {
            args.insert("fields".into(), json!("id"));
        }
        let mut argsv = Value::Object(args);
        if has_filter(ctx, "rest_user_query") {
            argsv = apply_filters(ctx, "rest_user_query", argsv, &[request.summary_value()]);
        }
        let mut args = crate::util::to_map(&argsv);
        let query = UserQuery::new(ctx, &Value::Object(args.clone()))?;
        let mut response = if is_head {
            RestResponse::new(json!([]))
        } else {
            let mut users = Vec::new();
            let list: Vec<User> = match query.get_results() {
                UserQueryResult::Users(u) => u.clone(),
                UserQueryResult::UsersById(m) => m.values().cloned().collect(),
                _ => vec![],
            };
            for user in list {
                if request.param_str("context") == "edit"
                    && !current_user_can(ctx, "edit_user", &[json!(user.id)])
                {
                    continue;
                }
                let r = self.prepare_item_for_response(ctx, &user, request)?;
                users.push(self.prepare_response_for_collection(ctx, &r)?);
            }
            RestResponse::new(Value::Array(users))
        };
        let per_page = args.get("number").map(crate::util::int).unwrap_or(0).max(1);
        let page = ((args.get("offset").map(crate::util::int).unwrap_or(0) as f64
            / per_page as f64)
            + 1.0)
            .ceil() as u64;
        args.insert("fields".into(), json!("ID"));
        let mut total = query.get_total();
        if total < 1 {
            args.shift_remove("number");
            args.shift_remove("offset");
            args.insert("number".into(), json!(1));
            args.insert("fields".into(), json!("ID"));
            total = UserQuery::new(ctx, &Value::Object(args))?.get_total();
        }
        let max_pages = (total as f64 / per_page as f64).ceil() as u64;
        add_pagination(
            ctx,
            &mut response,
            request,
            "wp/v2/users",
            total,
            max_pages,
            page,
        );
        Ok(response)
    }

    /// `get_user( $id )`.
    pub fn get_user(&self, ctx: &Ctx, id: &Value) -> RfResult<User> {
        let id = crate::util::int(id);
        let err = || rest_error("rest_user_invalid_id", tr(ctx, "Invalid user ID."), 404);
        if id <= 0 {
            return err();
        }
        match rf_models::users::get_userdata(ctx, id as u64)? {
            Some(u) if u.exists() => Ok(u),
            _ => err(),
        }
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let user = self.get_user(ctx, &request.get_param("id"))?;
        let types = rest_post_type_names(ctx);
        if ctx.current_user_id() == user.id {
            return Ok(true);
        }
        let code = rest_authorization_required_code(ctx);
        if request.param_str("context") == "edit"
            && !current_user_can(ctx, "edit_user", &[json!(user.id)])
        {
            return rest_error(
                "rest_forbidden_context",
                tr(ctx, "Sorry, you are not allowed to edit this user."),
                code,
            );
        }
        if !current_user_can(ctx, "edit_user", &[json!(user.id)])
            && !current_user_can(ctx, "list_users", &[])
        {
            let tref: Vec<&str> = types.iter().map(String::as_str).collect();
            let count = rf_models::users::count_user_posts(ctx, user.id, &tref, false)?;
            if count.is_empty() || count == "0" {
                return rest_error(
                    "rest_user_cannot_view",
                    tr(ctx, "Sorry, you are not allowed to list users."),
                    code,
                );
            }
        }
        Ok(true)
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, &request.get_param("id"))?;
        self.prepare_item_for_response(ctx, &user, request)
    }

    /// `get_current_item( $request )`.
    pub fn get_current_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if ctx.current_user_id() == 0 {
            return rest_error(
                "rest_not_logged_in",
                tr(ctx, "You are not currently logged in."),
                401,
            );
        }
        let user = rf_models::users::wp_get_current_user(ctx);
        self.prepare_item_for_response(ctx, &user, request)
    }

    /// `create_item_permissions_check( $request )`.
    pub fn create_item_permissions_check(
        &self,
        ctx: &Ctx,
        _request: &RestRequest,
    ) -> RfResult<bool> {
        if !current_user_can(ctx, "create_users", &[]) {
            return rest_error(
                "rest_cannot_create_user",
                tr(ctx, "Sorry, you are not allowed to create new users."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    fn roles_param(request: &RestRequest) -> Vec<String> {
        crate::util::array_values(&request.get_param("roles"))
            .iter()
            .map(to_php_string)
            .collect()
    }

    fn add_roles(ctx: &Ctx, user_id: u64, roles: &[String]) -> RfResult<()> {
        if let Some(mut u) = rf_models::users::get_userdata(ctx, user_id)? {
            for r in roles {
                rf_models::users::user_add_role(ctx, &mut u, r)?;
            }
        }
        Ok(())
    }

    /// `wp_slash( (array) $prepared )`: rf-models user functions take unslashed data.
    fn slash(prepared: &Map<String, Value>) -> Value {
        Value::Object(prepared.clone())
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if truthy(&request.get_param("id")) {
            return rest_error(
                "rest_user_exists",
                tr(ctx, "Cannot create existing user."),
                400,
            );
        }
        let schema = self.get_item_schema(ctx);
        let has_prop = |n: &str| {
            schema
                .pointer(&format!("/properties/{n}"))
                .is_some_and(truthy)
        };
        if truthy(&request.get_param("roles")) && has_prop("roles") {
            self.check_role_update(
                ctx,
                crate::util::absint(&request.get_param("id")),
                &Self::roles_param(request),
            )?;
        }
        let user = self.prepare_item_for_database(ctx, request)?;
        let user_id = match rf_models::users::wp_insert_user(ctx, &Self::slash(&user))? {
            Ok(id) => id,
            Err(e) => return wp_err(e),
        };
        let u = rf_models::users::get_user_by(ctx, "id", &user_id.to_string())?.unwrap_or_default();
        do_action(
            ctx,
            "rest_insert_user",
            &[u.to_value(), request.summary_value(), json!(true)],
        );
        if truthy(&request.get_param("roles")) && has_prop("roles") {
            Self::add_roles(ctx, user_id, &Self::roles_param(request))?;
        }
        if has_prop("meta")
            && request.isset("meta")
            && let Err(e) = self
                .meta
                .update_value(ctx, &request.get_param("meta"), user_id)?
        {
            return wp_err(e);
        }
        let u = rf_models::users::get_user_by(ctx, "id", &user_id.to_string())?.unwrap_or_default();
        if let Err(e) = self.update_additional_fields_for_object(ctx, &u.to_value(), request)? {
            return wp_err(e);
        }
        request.set_param("context", json!("edit"));
        do_action(
            ctx,
            "rest_after_insert_user",
            &[u.to_value(), request.summary_value(), json!(true)],
        );
        let mut response = self.prepare_item_for_response(ctx, &u, request)?;
        response.set_status(201);
        response.header(
            "Location",
            json!(rf_core::links::rest_url(
                ctx,
                &format!("wp/v2/users/{user_id}")
            )),
            true,
        );
        Ok(response)
    }

    /// `update_item_permissions_check( $request )`.
    pub fn update_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let user = self.get_user(ctx, &request.get_param("id"))?;
        let code = rest_authorization_required_code(ctx);
        if truthy(&request.get_param("roles")) {
            if !current_user_can(ctx, "promote_user", &[json!(user.id)]) {
                return rest_error(
                    "rest_cannot_edit_roles",
                    tr(
                        ctx,
                        "Sorry, you are not allowed to edit roles of this user.",
                    ),
                    code,
                );
            }
            let mut keys: Vec<String> = request.get_params(ctx).keys().cloned().collect();
            keys.sort();
            if keys == ["id", "roles"] {
                return Ok(true);
            }
        }
        if !current_user_can(ctx, "edit_user", &[json!(user.id)]) {
            return rest_error(
                "rest_cannot_edit",
                tr(ctx, "Sorry, you are not allowed to edit this user."),
                code,
            );
        }
        Ok(true)
    }

    /// `update_item( $request )`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, &request.get_param("id"))?;
        let id = user.id;
        let email = request.get_param("email");
        if let Value::String(e) = &email
            && let Some(owner) = rf_models::users::email_exists(ctx, e)?
            && owner != id
        {
            return rest_error(
                "rest_user_invalid_email",
                tr(ctx, "Invalid email address."),
                400,
            );
        }
        let username = request.get_param("username");
        if truthy(&username) && to_php_string(&username) != user.user_login {
            return rest_error(
                "rest_user_invalid_argument",
                tr(ctx, "Username is not editable."),
                400,
            );
        }
        let slug = request.get_param("slug");
        if truthy(&slug)
            && to_php_string(&slug) != user.user_nicename
            && rf_models::users::get_user_by(ctx, "slug", &to_php_string(&slug))?.is_some()
        {
            return rest_error("rest_user_invalid_slug", tr(ctx, "Invalid slug."), 400);
        }
        if truthy(&request.get_param("roles")) {
            self.check_role_update(ctx, id, &Self::roles_param(request))?;
        }
        let mut prepared = self.prepare_item_for_database(ctx, request)?;
        prepared.insert("ID".into(), json!(id));
        let user_id = match rf_models::users::wp_update_user(ctx, &Self::slash(&prepared))? {
            Ok(i) => i,
            Err(e) => return wp_err(e),
        };
        let u = rf_models::users::get_user_by(ctx, "id", &user_id.to_string())?.unwrap_or_default();
        do_action(
            ctx,
            "rest_insert_user",
            &[u.to_value(), request.summary_value(), json!(false)],
        );
        if truthy(&request.get_param("roles")) {
            Self::add_roles(ctx, user_id, &Self::roles_param(request))?;
        }
        let schema = self.get_item_schema(ctx);
        if schema.pointer("/properties/meta").is_some_and(truthy)
            && request.isset("meta")
            && let Err(e) = self
                .meta
                .update_value(ctx, &request.get_param("meta"), id)?
        {
            return wp_err(e);
        }
        let u = rf_models::users::get_user_by(ctx, "id", &user_id.to_string())?.unwrap_or_default();
        if let Err(e) = self.update_additional_fields_for_object(ctx, &u.to_value(), request)? {
            return wp_err(e);
        }
        request.set_param("context", json!("edit"));
        do_action(
            ctx,
            "rest_after_insert_user",
            &[u.to_value(), request.summary_value(), json!(false)],
        );
        self.prepare_item_for_response(ctx, &u, request)
    }

    /// `update_current_item_permissions_check( $request )`.
    pub fn update_current_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        request.set_param("id", json!(ctx.current_user_id()));
        self.update_item_permissions_check(ctx, request)
    }

    /// `update_current_item( $request )`.
    pub fn update_current_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        request.set_param("id", json!(ctx.current_user_id()));
        self.update_item(ctx, request)
    }

    /// `delete_item_permissions_check( $request )`.
    pub fn delete_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let user = self.get_user(ctx, &request.get_param("id"))?;
        if !current_user_can(ctx, "delete_user", &[json!(user.id)]) {
            return rest_error(
                "rest_user_cannot_delete",
                tr(ctx, "Sorry, you are not allowed to delete this user."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, &request.get_param("id"))?;
        let id = user.id;
        let reassign_v = request.get_param("reassign");
        let reassign = if reassign_v == json!(false) {
            None
        } else {
            Some(crate::util::absint(&reassign_v))
        };
        let force = request.isset("force") && truthy(&request.get_param("force"));
        if !force {
            return rest_error(
                "rest_trash_not_supported",
                crate::util::sprintf(
                    &tr(ctx, "Users do not support trashing. Set '%s' to delete."),
                    &["force=true"],
                ),
                501,
            );
        }
        if let Some(r) = reassign.filter(|r| *r > 0)
            && (r == id || rf_models::users::get_userdata(ctx, r)?.is_none())
        {
            return rest_error(
                "rest_user_invalid_reassign",
                tr(ctx, "Invalid user ID for reassignment."),
                400,
            );
        }
        request.set_param("context", json!("edit"));
        let previous = self.prepare_item_for_response(ctx, &user, request)?;
        if !rf_models::users::wp_delete_user(ctx, id, reassign)? {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "The user cannot be deleted."),
                500,
            );
        }
        let response = RestResponse::new(json!({"deleted": true, "previous": previous.get_data()}));
        do_action(
            ctx,
            "rest_delete_user",
            &[
                user.to_value(),
                response.to_value(),
                request.summary_value(),
            ],
        );
        Ok(response)
    }

    /// `delete_current_item_permissions_check( $request )`.
    pub fn delete_current_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        request.set_param("id", json!(ctx.current_user_id()));
        self.delete_item_permissions_check(ctx, request)
    }

    /// `delete_current_item( $request )`.
    pub fn delete_current_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        request.set_param("id", json!(ctx.current_user_id()));
        self.delete_item(ctx, request)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        user: &User,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let filter = |mut r: RestResponse| -> RestResponse {
            if has_filter(ctx, "rest_prepare_user") {
                let v = apply_filters(
                    ctx,
                    "rest_prepare_user",
                    r.to_value(),
                    &[user.to_value(), request.summary_value()],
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
        let meta = |k: &str| json!(to_php_string(&rf_models::users::user_get(ctx, user, k)));
        let mut data = Map::new();
        if has("id") {
            data.insert("id".into(), json!(user.id));
        }
        if has("username") {
            data.insert("username".into(), json!(user.user_login));
        }
        if has("name") {
            data.insert("name".into(), json!(user.display_name));
        }
        if has("first_name") {
            data.insert("first_name".into(), meta("first_name"));
        }
        if has("last_name") {
            data.insert("last_name".into(), meta("last_name"));
        }
        if has("email") {
            data.insert("email".into(), json!(user.user_email));
        }
        if has("url") {
            data.insert("url".into(), json!(user.user_url));
        }
        if has("description") {
            data.insert("description".into(), meta("description"));
        }
        if has("link") {
            data.insert(
                "link".into(),
                json!(crate::bridges::get_author_posts_url(ctx, user.id)),
            );
        }
        if has("locale") {
            data.insert(
                "locale".into(),
                json!(rf_auth::users::get_user_locale(ctx, user.id)),
            );
        }
        if has("nickname") {
            data.insert("nickname".into(), meta("nickname"));
        }
        if has("slug") {
            data.insert("slug".into(), json!(user.user_nicename));
        }
        if has("roles")
            && (current_user_can(ctx, "list_users", &[])
                || current_user_can(ctx, "edit_user", &[json!(user.id)]))
        {
            data.insert("roles".into(), json!(user.roles));
        }
        if has("registered_date") {
            data.insert(
                "registered_date".into(),
                json!(registered_date_c(&user.user_registered)),
            );
        }
        if has("capabilities") {
            data.insert(
                "capabilities".into(),
                rf_models::roles::caps_to_value(&user.allcaps),
            );
        }
        if has("extra_capabilities") {
            data.insert(
                "extra_capabilities".into(),
                rf_models::roles::caps_to_value(&user.caps),
            );
        }
        if has("avatar_urls") {
            data.insert(
                "avatar_urls".into(),
                rest_get_avatar_urls(ctx, &crate::bridges::AvatarFor::User(user.id)),
            );
        }
        if has("meta") {
            data.insert("meta".into(), self.meta.get_value(ctx, user.id)?);
        }
        let c = request.get_param("context");
        let context = if truthy(&c) {
            to_php_string(&c)
        } else {
            "embed".into()
        };
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let mut response = RestResponse::new(data);
        if rest_is_field_included("_links", &fields) || rest_is_field_included("_embedded", &fields)
        {
            response.add_links(&crate::util::to_map(&json!({
                "self": {"href": rf_core::links::rest_url(ctx, &format!("wp/v2/users/{}", user.id))},
                "collection": {"href": rf_core::links::rest_url(ctx, "wp/v2/users")},
            })));
        }
        Ok(filter(response))
    }

    /// `prepare_item_for_database( $request )` (the `stdClass` as a map).
    pub fn prepare_item_for_database(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<Map<String, Value>> {
        let schema = self.get_item_schema(ctx);
        let has = |n: &str| {
            schema
                .pointer(&format!("/properties/{n}"))
                .is_some_and(truthy)
        };
        let mut p = Map::new();
        let mut set = |param: &str, key: &str, needs_schema: bool| {
            if request.isset(param) && (!needs_schema || has(param)) {
                p.insert(key.into(), request.get_param(param));
            }
        };
        set("email", "user_email", true);
        set("username", "user_login", true);
        set("password", "user_pass", true);
        if request.isset("id") {
            p.insert(
                "ID".into(),
                json!(crate::util::absint(&request.get_param("id"))),
            );
        }
        let mut set = |param: &str, key: &str| {
            if request.isset(param) && has(param) {
                p.insert(key.into(), request.get_param(param));
            }
        };
        set("name", "display_name");
        set("first_name", "first_name");
        set("last_name", "last_name");
        set("nickname", "nickname");
        set("slug", "user_nicename");
        set("description", "description");
        set("url", "user_url");
        set("locale", "locale");
        if request.isset("roles") {
            p.insert("role".into(), json!(false));
        }
        if has_filter(ctx, "rest_pre_insert_user") {
            let v = apply_filters(
                ctx,
                "rest_pre_insert_user",
                Value::Object(p),
                &[request.summary_value()],
            );
            if let Some(e) = rf_auth::users::wp_error_from_value(&v) {
                return wp_err(e);
            }
            return Ok(crate::util::to_map(&v));
        }
        Ok(p)
    }

    /// `check_role_update( $user_id, $roles )`.
    pub fn check_role_update(&self, ctx: &Ctx, user_id: u64, roles: &[String]) -> RfResult<bool> {
        let wp_roles = rf_models::roles::wp_roles(ctx);
        for role in roles {
            let potential = wp_roles.borrow().role_objects.get(role).cloned();
            let Some(potential) = potential else {
                return rest_error(
                    "rest_user_invalid_role",
                    crate::util::sprintf(&tr(ctx, "The role %s does not exist."), &[role]),
                    400,
                );
            };
            if ctx.current_user_id() == user_id && !potential.has_cap(ctx, "edit_users") {
                return rest_error(
                    "rest_user_invalid_role",
                    tr(ctx, "Sorry, you are not allowed to give users that role."),
                    rest_authorization_required_code(ctx),
                );
            }
            let editable = get_editable_roles(ctx);
            if !editable.get(role).is_some_and(truthy) {
                return rest_error(
                    "rest_user_invalid_role",
                    tr(ctx, "Sorry, you are not allowed to give users that role."),
                    403,
                );
            }
        }
        Ok(true)
    }
}

/// `get_editable_roles()` (wp-admin/includes/user.php): `editable_roles` filter over
/// `wp_roles()->roles`.
pub fn get_editable_roles(ctx: &Ctx) -> Map<String, Value> {
    let roles = rf_models::roles::wp_roles(ctx).borrow().roles.clone();
    crate::util::to_map(&apply_filters(
        ctx,
        "editable_roles",
        Value::Object(roles),
        &[],
    ))
}

/// `gmdate( 'c', strtotime( $user_registered ) )` (UTC default timezone).
fn registered_date_c(mysql: &str) -> String {
    match chrono::NaiveDateTime::parse_from_str(mysql, "%Y-%m-%d %H:%M:%S") {
        Ok(dt) => dt.format("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
        Err(_) => "1970-01-01T00:00:00+00:00".into(),
    }
}
