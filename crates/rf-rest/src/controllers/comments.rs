//! `WP_REST_Comments_Controller` (class-wp-rest-comments-controller.php).

use crate::api::{
    rest_authorization_required_code, rest_get_avatar_sizes, rest_get_avatar_urls,
    rest_get_date_with_gmt, rest_get_route_for_post, rest_is_field_included, rest_is_ip_address,
};
use crate::controller::{
    RestController, SchemaCache, base_collection_params, context_of, rest_error, wp_err,
};
use crate::fields::MetaFields;
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{
    CREATABLE, DELETABLE, EDITABLE, READABLE, RestArg, RestEndpoint, RouteArgs, SchemaCallback,
    args_from_value,
};
use crate::util::{mysql_to_rfc3339, tr};
use indexmap::IndexMap;
use rf_core::hooks::{
    add_filter, apply_filters, apply_filters_bool, apply_filters_str, do_action, has_filter,
    remove_filter,
};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::capabilities::current_user_can;
use rf_models::comments::comment_to_value;
use rf_models::comments::query::{CommentQuery, CommentsResult};
use rf_models::{Comment, Post};
use std::rc::Rc;

/// `WP_REST_Comments_Controller`.
pub struct CommentsController {
    /// `$this->meta`.
    pub meta: MetaFields,
    schema: SchemaCache,
}

impl RestController for CommentsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "comments".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        let mut schema = json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "comment",
            "type": "object",
            "properties": {
                "id": {"description": t("Unique identifier for the comment."), "type": "integer", "context": ["view", "edit", "embed"], "readonly": true},
                "author": {"description": t("The ID of the user object, if author was a user."), "type": "integer", "context": ["view", "edit", "embed"]},
                "author_email": {"description": t("Email address for the comment author."), "type": "string", "format": "email", "context": ["edit"],
                    "arg_options": {"sanitize_callback": "WP_REST_Comments_Controller::check_comment_author_email", "validate_callback": null}},
                "author_ip": {"description": t("IP address for the comment author."), "type": "string", "format": "ip", "context": ["edit"]},
                "author_name": {"description": t("Display name for the comment author."), "type": "string", "context": ["view", "edit", "embed"], "arg_options": {"sanitize_callback": "sanitize_text_field"}},
                "author_url": {"description": t("URL for the comment author."), "type": "string", "format": "uri", "context": ["view", "edit", "embed"]},
                "author_user_agent": {"description": t("User agent for the comment author."), "type": "string", "context": ["edit"], "arg_options": {"sanitize_callback": "sanitize_text_field"}},
                "content": {"description": t("The content for the comment."), "type": "object", "context": ["view", "edit", "embed"],
                    "arg_options": {"sanitize_callback": null, "validate_callback": null},
                    "properties": {
                        "raw": {"description": t("Content for the comment, as it exists in the database."), "type": "string", "context": ["edit"]},
                        "rendered": {"description": t("HTML content for the comment, transformed for display."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true}
                    }},
                "date": {"description": t("The date the comment was published, in the site's timezone."), "type": "string", "format": "date-time", "context": ["view", "edit", "embed"]},
                "date_gmt": {"description": t("The date the comment was published, as GMT."), "type": "string", "format": "date-time", "context": ["view", "edit"]},
                "link": {"description": t("URL to the comment."), "type": "string", "format": "uri", "context": ["view", "edit", "embed"], "readonly": true},
                "parent": {"description": t("The ID for the parent of the comment."), "type": "integer", "context": ["view", "edit", "embed"], "default": 0},
                "post": {"description": t("The ID of the associated post object."), "type": "integer", "context": ["view", "edit"], "default": 0},
                "status": {"description": t("State of the comment."), "type": "string", "context": ["view", "edit"], "arg_options": {"sanitize_callback": "sanitize_key"}},
                "type": {"description": t("Type of the comment."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true, "default": "comment"}
            }
        });
        let props = schema["properties"].as_object_mut().expect("properties");
        if truthy(&rf_core::options::get_option(ctx, "show_avatars")) {
            let mut ap = Map::new();
            for size in rest_get_avatar_sizes(ctx) {
                ap.insert(
                    size.to_string(),
                    json!({"description": crate::util::sprintf(&t("Avatar URL with image size of %d pixels."), &[&size.to_string()]),
                           "type": "string", "format": "uri", "context": ["embed", "view", "edit"]}),
                );
            }
            props.insert(
                "author_avatar_urls".into(),
                json!({"description": t("Avatar URLs for the comment author."), "type": "object", "context": ["view", "edit", "embed"], "readonly": true,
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
        let ints = |d: &str, def: bool| {
            let mut v = json!({"description": t(d), "type": "array", "items": {"type": "integer"}});
            if def {
                v["default"] = json!([]);
            }
            v
        };
        q.insert("after".into(), json!({"description": t("Limit response to comments published after a given ISO8601 compliant date."), "type": "string", "format": "date-time"}));
        q.insert("author".into(), ints("Limit result set to comments assigned to specific user IDs. Requires authorization.", false));
        q.insert("author_exclude".into(), ints("Ensure result set excludes comments assigned to specific user IDs. Requires authorization.", false));
        q.insert(
            "author_email".into(),
            json!({"default": null, "description": t("Limit result set to that from a specific author email. Requires authorization."), "format": "email", "type": "string"}),
        );
        q.insert("before".into(), json!({"description": t("Limit response to comments published before a given ISO8601 compliant date."), "type": "string", "format": "date-time"}));
        q.insert(
            "exclude".into(),
            ints("Ensure result set excludes specific IDs.", true),
        );
        q.insert(
            "include".into(),
            ints("Limit result set to specific IDs.", true),
        );
        q.insert("offset".into(), json!({"description": t("Offset the result set by a specific number of items."), "type": "integer"}));
        q.insert("order".into(), json!({"description": t("Order sort attribute ascending or descending."), "type": "string", "default": "desc", "enum": ["asc", "desc"]}));
        q.insert(
            "orderby".into(),
            json!({"description": t("Sort collection by comment attribute."), "type": "string", "default": "date_gmt", "enum": ["date", "date_gmt", "id", "include", "post", "parent", "type"]}),
        );
        let mut parent = json!({"default": [], "description": t("Limit result set to comments of specific parent IDs."), "type": "array", "items": {"type": "integer"}});
        q.insert("parent".into(), parent.take());
        q.insert("parent_exclude".into(), json!({"default": [], "description": t("Ensure result set excludes specific parent IDs."), "type": "array", "items": {"type": "integer"}}));
        q.insert("post".into(), json!({"default": [], "description": t("Limit result set to comments assigned to specific post IDs."), "type": "array", "items": {"type": "integer"}}));
        q.insert(
            "status".into(),
            json!({"default": "approve", "description": t("Limit result set to comments assigned a specific status. Requires authorization."), "sanitize_callback": "sanitize_key", "type": "string", "validate_callback": "rest_validate_request_arg"}),
        );
        q.insert(
            "type".into(),
            json!({"default": "comment", "description": t("Limit result set to comments assigned a specific type. Requires authorization."), "sanitize_callback": "sanitize_key", "type": "string", "validate_callback": "rest_validate_request_arg"}),
        );
        q.insert("password".into(), json!({"description": t("The password for the post if it is password protected."), "type": "string"}));
        if has_filter(ctx, "rest_comment_collection_params") {
            return crate::util::to_map(&apply_filters(
                ctx,
                "rest_comment_collection_params",
                Value::Object(q),
                &[],
            ));
        }
        q
    }
}

const PROTECTED_PARAMS: [&str; 5] = ["author", "author_exclude", "author_email", "type", "status"];

impl CommentsController {
    /// `__construct()`.
    pub fn new(_ctx: &Ctx) -> CommentsController {
        CommentsController {
            meta: MetaFields::comment(),
            schema: SchemaCache::default(),
        }
    }

    /// Resolves named `arg_options` callbacks.
    pub fn resolver(self: &Rc<Self>) -> impl Fn(&str) -> Option<crate::server::ArgCallback> {
        move |name: &str| -> Option<crate::server::ArgCallback> {
            Some(match name {
                "WP_REST_Comments_Controller::check_comment_author_email" => {
                    Rc::new(Self::check_comment_author_email)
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
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            "/comments",
            RouteArgs::new(eps).schema_rc(schema_cb.clone()),
            false,
        );
        let pw_desc = tr(
            ctx,
            "The password for the parent post of the comment (if the post is password protected).",
        );
        let mut get_args = Map::new();
        get_args.insert(
            "context".into(),
            self.get_context_param(ctx, json!({"default": "view"})),
        );
        get_args.insert(
            "password".into(),
            json!({"description": pw_desc, "type": "string"}),
        );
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
                .args(self.args(get_args)),
            RestEndpoint::new(EDITABLE)
                .callback(move |ctx, r| c.2.update_item(ctx, r))
                .permission(move |ctx, r| c.3.update_item_permissions_check(ctx, r))
                .args(self.args(self.get_endpoint_args_for_item_schema(ctx, EDITABLE))),
            RestEndpoint::new(DELETABLE)
                .callback(move |ctx, r| c.4.delete_item(ctx, r))
                .permission(move |ctx, r| c.5.delete_item_permissions_check(ctx, r))
                .args_value(json!({
                    "force": {"type": "boolean", "default": false, "description": tr(ctx, "Whether to bypass Trash and force deletion.")},
                    "password": {"description": pw_desc, "type": "string"}
                })),
        ];
        let mut ra = RouteArgs::new(eps).schema_rc(schema_cb);
        ra.args = args_from_value(
            &json!({"id": {"description": tr(ctx, "Unique identifier for the comment."), "type": "integer"}}),
            None,
        );
        crate::api::register_rest_route(ctx, "wp/v2", "/comments/(?P<id>[\\d]+)", ra, false);
    }

    fn forbidden_params(request: &RestRequest) -> Vec<String> {
        let mut out = Vec::new();
        for p in PROTECTED_PARAMS {
            let v = request.get_param(p);
            let forbidden = match p {
                "status" => v != json!("approve"),
                "type" => v != json!("comment"),
                _ => truthy(&v),
            };
            if forbidden {
                out.push(p.to_string());
            }
        }
        out
    }

    fn post_ids(request: &RestRequest) -> Vec<Value> {
        let p = request.get_param("post");
        match p {
            Value::Array(a) => a,
            Value::Object(m) => m.values().cloned().collect(),
            Value::Null => vec![],
            other => vec![other],
        }
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let is_note = request.get_param("type") == json!("note");
        let is_edit = request.param_str("context") == "edit";
        let code = rest_authorization_required_code(ctx);
        if truthy(&request.get_param("post")) {
            for pid in Self::post_ids(request) {
                let post = rf_models::posts::get_post(ctx, crate::util::absint(&pid))?;
                if truthy(&pid)
                    && post
                        .as_ref()
                        .is_some_and(|p| !self.check_read_post_permission(ctx, p, request))
                {
                    return rest_error(
                        "rest_cannot_read_post",
                        tr(
                            ctx,
                            "Sorry, you are not allowed to read the post for this comment.",
                        ),
                        code,
                    );
                } else if pid == json!(0) && !current_user_can(ctx, "moderate_comments", &[]) {
                    return rest_error(
                        "rest_cannot_read",
                        tr(
                            ctx,
                            "Sorry, you are not allowed to read comments without a post.",
                        ),
                        code,
                    );
                }
                if let Some(post) = &post
                    && is_note
                    && !check_post_type_supports_notes(ctx, &post.post_type)
                {
                    if current_user_can(ctx, "edit_post", &[json!(post.id)]) {
                        return rest_error(
                            "rest_comment_not_supported_post_type",
                            tr(ctx, "Sorry, this post type does not support notes."),
                            403,
                        );
                    }
                    let f = Self::forbidden_params(request);
                    return rest_error(
                        "rest_forbidden_param",
                        crate::util::sprintf(
                            &tr(ctx, "Query parameter not permitted: %s"),
                            &[&f.join(", ")],
                        ),
                        code,
                    );
                }
            }
        }
        if is_edit && is_note && truthy(&request.get_param("post")) {
            for pid in Self::post_ids(request) {
                if !current_user_can(ctx, "edit_post", &[pid]) {
                    return rest_error(
                        "rest_forbidden_context",
                        tr(ctx, "Sorry, you are not allowed to edit comments."),
                        code,
                    );
                }
            }
        } else if is_edit && !current_user_can(ctx, "moderate_comments", &[]) {
            return rest_error(
                "rest_forbidden_context",
                tr(ctx, "Sorry, you are not allowed to edit comments."),
                code,
            );
        }
        if !current_user_can(ctx, "edit_posts", &[]) {
            let f = Self::forbidden_params(request);
            if !f.is_empty() {
                return rest_error(
                    "rest_forbidden_param",
                    crate::util::sprintf(
                        &tr(ctx, "Query parameter not permitted: %s"),
                        &[&f.join(", ")],
                    ),
                    code,
                );
            }
        }
        Ok(true)
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let registered = self.get_collection_params(ctx);
        let mappings = [
            ("author", "author__in"),
            ("author_email", "author_email"),
            ("author_exclude", "author__not_in"),
            ("exclude", "comment__not_in"),
            ("include", "comment__in"),
            ("offset", "offset"),
            ("order", "order"),
            ("parent", "parent__in"),
            ("parent_exclude", "parent__not_in"),
            ("per_page", "number"),
            ("post", "post__in"),
            ("search", "search"),
            ("status", "status"),
            ("type", "type"),
        ];
        let mut args = Map::new();
        for (api, wp) in mappings {
            if registered.contains_key(api) && request.isset(api) {
                args.insert(wp.into(), request.get_param(api));
            }
        }
        for p in ["author_email", "search"] {
            if !args.get(p).is_some_and(|v| !v.is_null()) {
                args.insert(p.into(), json!(""));
            }
        }
        if registered.contains_key("orderby") {
            args.insert(
                "orderby".into(),
                json!(normalize_query_param(&request.param_str("orderby"))),
            );
        }
        args.insert("no_found_rows".into(), json!(false));
        args.insert("update_comment_post_cache".into(), json!(true));
        let mut dq = Map::new();
        if registered.contains_key("before") && request.isset("before") {
            dq.insert("before".into(), request.get_param("before"));
        }
        if registered.contains_key("after") && request.isset("after") {
            dq.insert("after".into(), request.get_param("after"));
        }
        args.insert(
            "date_query".into(),
            if dq.is_empty() {
                json!([])
            } else {
                json!([Value::Object(dq)])
            },
        );
        if registered.contains_key("page") && !truthy(&request.get_param("offset")) {
            let number = args.get("number").map(crate::util::int).unwrap_or(0);
            args.insert(
                "offset".into(),
                json!(number * (crate::util::absint(&request.get_param("page")) as i64 - 1)),
            );
        }
        let is_head = request.is_method("HEAD");
        if is_head {
            args.insert("fields".into(), json!("ids"));
            args.insert("update_comment_meta_cache".into(), json!(false));
        }
        let mut argsv = Value::Object(args);
        if has_filter(ctx, "rest_comment_query") {
            argsv = apply_filters(ctx, "rest_comment_query", argsv, &[request.summary_value()]);
        }
        let mut args = crate::util::to_map(&argsv);
        let mut query = CommentQuery::new();
        let result = query.query(ctx, &Value::Object(args.clone()))?;
        let mut comments = Vec::new();
        if !is_head {
            for c in result.comments() {
                if !self.check_read_permission(ctx, &c, request) {
                    continue;
                }
                let r = self.prepare_item_for_response(ctx, &c, request)?;
                comments.push(self.prepare_response_for_collection(ctx, &r)?);
            }
        }
        let mut total = query.found_comments as i64;
        let mut max_pages = query.max_num_pages as i64;
        if total < 1 {
            args.shift_remove("number");
            args.shift_remove("offset");
            args.insert("count".into(), json!(true));
            args.insert("orderby".into(), json!("none"));
            args.insert("update_comment_meta_cache".into(), json!(false));
            let mut q = CommentQuery::new();
            total = match q.query(ctx, &Value::Object(args))? {
                CommentsResult::Count(n) => n as i64,
                other => other.count() as i64,
            };
            let per_page = crate::util::int(&request.get_param("per_page")).max(1);
            max_pages = (total as f64 / per_page as f64).ceil() as i64;
        }
        let mut response = if is_head {
            RestResponse::new(json!([]))
        } else {
            RestResponse::new(Value::Array(comments))
        };
        response.header("X-WP-Total", json!(total.to_string()), true);
        response.header("X-WP-TotalPages", json!(max_pages.to_string()), true);
        let base = crate::util::add_query_args(
            &crate::util::to_map(&crate::util::urlencode_deep(&Value::Object(
                request.get_query_params(),
            ))),
            &rf_core::links::rest_url(ctx, "wp/v2/comments"),
        );
        let page = crate::util::int(&request.get_param("page"));
        if page > 1 {
            let prev = (page - 1).min(max_pages.max(page - 1).min(page - 1));
            let prev = if prev > max_pages { max_pages } else { prev };
            response.link_header(
                "prev",
                &crate::util::add_query_arg("page", &prev.to_string(), &base),
                &[],
            );
        }
        if max_pages > page {
            response.link_header(
                "next",
                &crate::util::add_query_arg("page", &(page + 1).to_string(), &base),
                &[],
            );
        }
        Ok(response)
    }

    /// `get_comment( $id )`.
    pub fn get_comment(&self, ctx: &Ctx, id: &Value) -> RfResult<Comment> {
        let id = crate::util::int(id);
        if id <= 0 {
            return rest_error(
                "rest_comment_invalid_id",
                tr(ctx, "Invalid comment ID."),
                404,
            );
        }
        let Some(c) = rf_models::comments::get_comment(ctx, id as u64)? else {
            return rest_error(
                "rest_comment_invalid_id",
                tr(ctx, "Invalid comment ID."),
                404,
            );
        };
        if c.comment_post_id > 0 && rf_models::posts::get_post(ctx, c.comment_post_id)?.is_none() {
            return rest_error("rest_post_invalid_id", tr(ctx, "Invalid post ID."), 404);
        }
        Ok(c)
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let c = self.get_comment(ctx, &request.get_param("id"))?;
        let code = rest_authorization_required_code(ctx);
        let can_edit = if c.comment_type == "note" {
            current_user_can(ctx, "edit_comment", &[json!(c.comment_id)])
        } else {
            current_user_can(ctx, "moderate_comments", &[])
        };
        if request.param_str("context") == "edit" && !can_edit {
            return rest_error(
                "rest_forbidden_context",
                tr(ctx, "Sorry, you are not allowed to edit comments."),
                code,
            );
        }
        let post = rf_models::posts::get_post(ctx, c.comment_post_id)?;
        if !self.check_read_permission(ctx, &c, request) {
            return rest_error(
                "rest_cannot_read",
                tr(ctx, "Sorry, you are not allowed to read this comment."),
                code,
            );
        }
        if let Some(p) = post
            && !self.check_read_post_permission(ctx, &p, request)
        {
            return rest_error(
                "rest_cannot_read_post",
                tr(
                    ctx,
                    "Sorry, you are not allowed to read the post for this comment.",
                ),
                code,
            );
        }
        Ok(true)
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let c = self.get_comment(ctx, &request.get_param("id"))?;
        self.prepare_item_for_response(ctx, &c, request)
    }

    /// `create_item_permissions_check( $request )`.
    pub fn create_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let is_note = request.get_param("type") == json!("note");
        let code = rest_authorization_required_code(ctx);
        let login_required = || {
            rest_error(
                "rest_comment_login_required",
                tr(ctx, "Sorry, you must be logged in to comment."),
                401,
            )
        };
        if !ctx.is_user_logged_in() && is_note {
            return login_required();
        }
        if !ctx.is_user_logged_in() {
            if truthy(&rf_core::options::get_option(ctx, "comment_registration")) {
                return login_required();
            }
            if !apply_filters_bool(
                ctx,
                "rest_allow_anonymous_comments",
                false,
                &[request.summary_value()],
            ) {
                return login_required();
            }
        }
        let not_allowed = |field: &str| {
            crate::util::sprintf(
                &tr(ctx, "Sorry, you are not allowed to edit '%s' for comments."),
                &[field],
            )
        };
        if request.isset("author") {
            let author = request.get_param("author");
            if json!(ctx.current_user_id()) != author
                && !self.check_assign_author_permission(ctx, crate::util::absint(&author))
            {
                return rest_error("rest_comment_invalid_author", not_allowed("author"), code);
            }
        }
        if request.isset("author_ip") && !current_user_can(ctx, "moderate_comments", &[]) {
            let ra = ctx.req.remote_addr.clone();
            if ra.is_empty() || request.get_param("author_ip") != json!(ra) {
                return rest_error(
                    "rest_comment_invalid_author_ip",
                    not_allowed("author_ip"),
                    code,
                );
            }
        }
        let post_id = crate::util::int(&request.get_param("post"));
        if is_note && truthy(&request.get_param("post")) {
            self.check_target_post_permission(ctx, post_id, request, true)?;
        }
        let can_status = if is_note {
            current_user_can(ctx, "edit_post", &[json!(post_id)])
        } else {
            current_user_can(ctx, "moderate_comments", &[])
        };
        if request.isset("status") && !can_status {
            return rest_error("rest_comment_invalid_status", not_allowed("status"), code);
        }
        let no_post = || {
            rest_error(
                "rest_comment_invalid_post_id",
                tr(
                    ctx,
                    "Sorry, you are not allowed to create this comment without a post.",
                ),
                403,
            )
        };
        if !truthy(&request.get_param("post")) {
            return no_post();
        }
        if is_note {
            return Ok(true);
        }
        let Some(post) = (if post_id > 0 {
            rf_models::posts::get_post(ctx, post_id as u64)?
        } else {
            None
        }) else {
            return no_post();
        };
        if post.post_status == "draft" {
            return rest_error(
                "rest_comment_draft_post",
                tr(
                    ctx,
                    "Sorry, you are not allowed to create a comment on this post.",
                ),
                403,
            );
        }
        if post.post_status == "trash" {
            return rest_error(
                "rest_comment_trash_post",
                tr(
                    ctx,
                    "Sorry, you are not allowed to create a comment on this post.",
                ),
                403,
            );
        }
        if !self.check_read_post_permission(ctx, &post, request) {
            return rest_error(
                "rest_cannot_read_post",
                tr(
                    ctx,
                    "Sorry, you are not allowed to read the post for this comment.",
                ),
                code,
            );
        }
        if !rf_models::comments::comments_open(ctx, post.id)? {
            return rest_error(
                "rest_comment_closed",
                tr(ctx, "Sorry, comments are closed for this item."),
                403,
            );
        }
        Ok(true)
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if truthy(&request.get_param("id")) {
            return rest_error(
                "rest_comment_exists",
                tr(ctx, "Cannot create existing comment."),
                400,
            );
        }
        let ty = request.get_param("type");
        if truthy(&ty) && ty != json!("comment") && ty != json!("note") {
            return rest_error(
                "rest_invalid_comment_type",
                tr(ctx, "Cannot create a comment with that type."),
                400,
            );
        }
        let mut c = self.prepare_item_for_database(ctx, request)?;
        c.insert("comment_type".into(), ty.clone());
        if !c.contains_key("comment_content") {
            c.insert("comment_content".into(), json!(""));
        }
        if let Some(ns) = request
            .get_param("meta")
            .get("_wp_note_status")
            .filter(|v| !v.is_null())
        {
            c.insert("meta".into(), json!({"_wp_note_status": ns}));
        }
        if !self.check_is_comment_content_allowed(ctx, &c) {
            return rest_error(
                "rest_comment_content_invalid",
                tr(ctx, "Invalid comment content."),
                400,
            );
        }
        if !c.get("comment_date_gmt").is_some_and(|v| !v.is_null()) {
            c.insert(
                "comment_date_gmt".into(),
                json!(rf_l10n::current_time(ctx, "mysql", true)),
            );
        }
        let e = |k: &str| !c.get(k).is_some_and(truthy);
        let missing_author = e("user_id")
            && e("comment_author")
            && e("comment_author_email")
            && e("comment_author_url");
        if ctx.is_user_logged_in() && missing_author {
            let u = rf_models::users::wp_get_current_user(ctx);
            c.insert("user_id".into(), json!(u.id));
            c.insert("comment_author".into(), json!(u.display_name));
            c.insert("comment_author_email".into(), json!(u.user_email));
            c.insert("comment_author_url".into(), json!(u.user_url));
        }
        if truthy(&rf_core::options::get_option(ctx, "require_name_email"))
            && (!c.get("comment_author").is_some_and(truthy)
                || !c.get("comment_author_email").is_some_and(truthy))
        {
            return rest_error(
                "rest_comment_author_data_required",
                tr(
                    ctx,
                    "Creating a comment requires valid author name and email values.",
                ),
                400,
            );
        }
        for k in [
            "comment_author_email",
            "comment_author_url",
            "comment_agent",
        ] {
            if !c.get(k).is_some_and(|v| !v.is_null()) {
                c.insert(k.into(), json!(""));
            }
        }
        if let Err(err) =
            rf_models::comments::wp_check_comment_data_max_lengths(ctx, &Value::Object(c.clone()))
        {
            return rest_error(
                err.get_error_code(),
                tr(ctx, "Comment field exceeds maximum length allowed."),
                400,
            );
        }
        let approved = if c.get("comment_type") == Some(&json!("note")) {
            json!("1")
        } else {
            match rf_models::comments::wp_allow_comment(ctx, &Value::Object(c.clone()), true)? {
                Ok(v) => v,
                Err(err) => {
                    let code = err.get_error_code().to_string();
                    let msg = err.get_error_message().to_string();
                    return match code.as_str() {
                        "comment_duplicate" => {
                            wp_err(WpError::with_data(code, msg, json!({"status": 409})))
                        }
                        "comment_flood" => {
                            wp_err(WpError::with_data(code, msg, json!({"status": 400})))
                        }
                        _ => wp_err(err),
                    };
                }
            }
        };
        c.insert("comment_approved".into(), approved);
        let mut cv = Value::Object(c);
        if has_filter(ctx, "rest_pre_insert_comment") {
            cv = apply_filters(
                ctx,
                "rest_pre_insert_comment",
                cv,
                &[request.summary_value()],
            );
            if let Some(err) = rf_auth::users::wp_error_from_value(&cv) {
                return wp_err(err);
            }
        }
        let comment_id = rf_models::comments::wp_insert_comment(
            ctx,
            &rf_models::comments::wp_filter_comment(ctx, &cv),
        )?;
        if comment_id == 0 {
            return rest_error(
                "rest_comment_failed_create",
                tr(ctx, "Creating comment failed."),
                500,
            );
        }
        if request.isset("status") {
            self.handle_status_param(ctx, &request.param_str("status"), comment_id)?;
        }
        let comment = rf_models::comments::get_comment(ctx, comment_id)?.unwrap_or_default();
        do_action(
            ctx,
            "rest_insert_comment",
            &[
                comment_to_value(&comment),
                request.summary_value(),
                json!(true),
            ],
        );
        let schema = self.get_item_schema(ctx);
        if schema.pointer("/properties/meta").is_some_and(truthy)
            && request.isset("meta")
            && let Err(err) = self
                .meta
                .update_value(ctx, &request.get_param("meta"), comment_id)?
        {
            return wp_err(err);
        }
        if let Err(err) =
            self.update_additional_fields_for_object(ctx, &comment_to_value(&comment), request)?
        {
            return wp_err(err);
        }
        let context = if current_user_can(ctx, "moderate_comments", &[]) {
            "edit"
        } else {
            "view"
        };
        request.set_param("context", json!(context));
        do_action(
            ctx,
            "rest_after_insert_comment",
            &[
                comment_to_value(&comment),
                request.summary_value(),
                json!(true),
            ],
        );
        let mut response = self.prepare_item_for_response(ctx, &comment, request)?;
        response.set_status(201);
        response.header(
            "Location",
            json!(rf_core::links::rest_url(
                ctx,
                &format!("wp/v2/comments/{comment_id}")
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
        let c = self.get_comment(ctx, &request.get_param("id"))?;
        let code = rest_authorization_required_code(ctx);
        if !self.check_edit_permission(ctx, &c) {
            return rest_error(
                "rest_cannot_edit",
                tr(ctx, "Sorry, you are not allowed to edit this comment."),
                code,
            );
        }
        if request.isset("author") {
            let a = crate::util::int(&request.get_param("author"));
            if a != c.user_id as i64
                && ctx.current_user_id() as i64 != a
                && !self.check_assign_author_permission(ctx, a.max(0) as u64)
            {
                return rest_error(
                    "rest_comment_invalid_author",
                    crate::util::sprintf(
                        &tr(ctx, "Sorry, you are not allowed to edit '%s' for comments."),
                        &["author"],
                    ),
                    code,
                );
            }
        }
        if request.isset("post") {
            let p = crate::util::int(&request.get_param("post"));
            if p != c.comment_post_id as i64 {
                self.check_target_post_permission(ctx, p, request, c.comment_type == "note")?;
            }
        }
        Ok(true)
    }

    /// `update_item( $request )`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let c = self.get_comment(ctx, &request.get_param("id"))?;
        let id = c.comment_id;
        if request.isset("type") && json!(get_comment_type(ctx, &c)) != request.get_param("type") {
            return rest_error(
                "rest_comment_invalid_type",
                tr(
                    ctx,
                    "Sorry, you are not allowed to change the comment type.",
                ),
                404,
            );
        }
        if request.isset("author")
            && crate::util::int(&request.get_param("author")) == c.user_id as i64
        {
            request.unset_param("author");
        }
        let mut prepared = self.prepare_item_for_database(ctx, request)?;
        if let Some(pid) = prepared.get("comment_post_ID").filter(|v| truthy(v))
            && rf_models::posts::get_post(ctx, crate::util::absint(pid))?.is_none()
        {
            return rest_error(
                "rest_comment_invalid_post_id",
                tr(ctx, "Invalid post ID."),
                403,
            );
        }
        if prepared.is_empty() && request.isset("status") {
            if !self.handle_status_param(ctx, &request.param_str("status"), id)? {
                return rest_error(
                    "rest_comment_failed_edit",
                    tr(ctx, "Updating comment status failed."),
                    500,
                );
            }
        } else if !prepared.is_empty() {
            if !self.check_is_comment_content_allowed(ctx, &prepared) {
                return rest_error(
                    "rest_comment_content_invalid",
                    tr(ctx, "Invalid comment content."),
                    400,
                );
            }
            prepared.insert("comment_ID".into(), json!(id));
            if let Err(err) = rf_models::comments::wp_check_comment_data_max_lengths(
                ctx,
                &Value::Object(prepared.clone()),
            ) {
                return rest_error(
                    err.get_error_code(),
                    tr(ctx, "Comment field exceeds maximum length allowed."),
                    400,
                );
            }
            if rf_models::comments::wp_update_comment(ctx, &Value::Object(prepared), true)?.is_err()
            {
                return rest_error(
                    "rest_comment_failed_edit",
                    tr(ctx, "Updating comment failed."),
                    500,
                );
            }
            if request.isset("status") {
                self.handle_status_param(ctx, &request.param_str("status"), id)?;
            }
        }
        let comment = rf_models::comments::get_comment(ctx, id)?.unwrap_or_default();
        do_action(
            ctx,
            "rest_insert_comment",
            &[
                comment_to_value(&comment),
                request.summary_value(),
                json!(false),
            ],
        );
        let schema = self.get_item_schema(ctx);
        if schema.pointer("/properties/meta").is_some_and(truthy)
            && request.isset("meta")
            && let Err(err) = self
                .meta
                .update_value(ctx, &request.get_param("meta"), id)?
        {
            return wp_err(err);
        }
        if let Err(err) =
            self.update_additional_fields_for_object(ctx, &comment_to_value(&comment), request)?
        {
            return wp_err(err);
        }
        request.set_param("context", json!("edit"));
        do_action(
            ctx,
            "rest_after_insert_comment",
            &[
                comment_to_value(&comment),
                request.summary_value(),
                json!(false),
            ],
        );
        self.prepare_item_for_response(ctx, &comment, request)
    }

    /// `delete_item_permissions_check( $request )`.
    pub fn delete_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let c = self.get_comment(ctx, &request.get_param("id"))?;
        if !self.check_edit_permission(ctx, &c) {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "Sorry, you are not allowed to delete this comment."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let mut comment = self.get_comment(ctx, &request.get_param("id"))?;
        let force = request.isset("force") && truthy(&request.get_param("force"));
        let supports_trash = apply_filters_bool(
            ctx,
            "rest_comment_trashable",
            rf_models::posts::delete::empty_trash_days(ctx) > 0,
            &[comment_to_value(&comment)],
        );
        request.set_param("context", json!("edit"));
        let (result, response) = if force {
            let previous = self.prepare_item_for_response(ctx, &comment, request)?;
            let r = rf_models::comments::wp_delete_comment(ctx, comment.comment_id, true)?;
            (
                r,
                RestResponse::new(json!({"deleted": true, "previous": previous.get_data()})),
            )
        } else {
            if !supports_trash {
                return rest_error(
                    "rest_trash_not_supported",
                    crate::util::sprintf(
                        &tr(
                            ctx,
                            "The comment does not support trashing. Set '%s' to delete.",
                        ),
                        &["force=true"],
                    ),
                    501,
                );
            }
            if comment.comment_approved == "trash" {
                return rest_error(
                    "rest_already_trashed",
                    tr(ctx, "The comment has already been trashed."),
                    410,
                );
            }
            let r = rf_models::comments::wp_trash_comment(ctx, comment.comment_id)?;
            comment = rf_models::comments::get_comment(ctx, comment.comment_id)?.unwrap_or(comment);
            (r, self.prepare_item_for_response(ctx, &comment, request)?)
        };
        if !result {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "The comment cannot be deleted."),
                500,
            );
        }
        do_action(
            ctx,
            "rest_delete_comment",
            &[
                comment_to_value(&comment),
                response.to_value(),
                request.summary_value(),
            ],
        );
        Ok(response)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        comment: &Comment,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let filter = |mut r: RestResponse| -> RestResponse {
            if has_filter(ctx, "rest_prepare_comment") {
                let v = apply_filters(
                    ctx,
                    "rest_prepare_comment",
                    r.to_value(),
                    &[comment_to_value(comment), request.summary_value()],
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
        let mut data = Map::new();
        if has("id") {
            data.insert("id".into(), json!(comment.comment_id));
        }
        if has("post") {
            data.insert("post".into(), json!(comment.comment_post_id));
        }
        if has("parent") {
            data.insert("parent".into(), json!(comment.comment_parent));
        }
        if has("author") {
            data.insert("author".into(), json!(comment.user_id));
        }
        if has("author_name") {
            data.insert("author_name".into(), json!(comment.comment_author));
        }
        if has("author_email") {
            data.insert("author_email".into(), json!(comment.comment_author_email));
        }
        if has("author_url") {
            data.insert("author_url".into(), json!(comment.comment_author_url));
        }
        if has("author_ip") {
            data.insert("author_ip".into(), json!(comment.comment_author_ip));
        }
        if has("author_user_agent") {
            data.insert("author_user_agent".into(), json!(comment.comment_agent));
        }
        if has("date") {
            data.insert("date".into(), mysql_to_rfc3339(ctx, &comment.comment_date));
        }
        if has("date_gmt") {
            data.insert(
                "date_gmt".into(),
                mysql_to_rfc3339(ctx, &comment.comment_date_gmt),
            );
        }
        if has("content") {
            let rendered = apply_filters_str(
                ctx,
                "comment_text",
                comment.comment_content.clone(),
                &[comment_to_value(comment), json!([])],
            );
            data.insert(
                "content".into(),
                json!({"rendered": rendered, "raw": comment.comment_content}),
            );
        }
        if has("link") {
            data.insert("link".into(), json!(get_comment_link(ctx, comment)?));
        }
        if has("status") {
            data.insert(
                "status".into(),
                json!(prepare_status_response(&comment.comment_approved)),
            );
        }
        if has("type") {
            data.insert("type".into(), json!(get_comment_type(ctx, comment)));
        }
        if has("author_avatar_urls") {
            data.insert(
                "author_avatar_urls".into(),
                rest_get_avatar_urls(
                    ctx,
                    &crate::bridges::AvatarFor::Comment(Box::new(comment.clone())),
                ),
            );
        }
        if has("meta") {
            data.insert("meta".into(), self.meta.get_value(ctx, comment.comment_id)?);
        }
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let mut response = RestResponse::new(data);
        if rest_is_field_included("_links", &fields) || rest_is_field_included("_embedded", &fields)
        {
            response.add_links(&self.prepare_links(ctx, comment)?);
        }
        Ok(filter(response))
    }

    /// `prepare_links( $comment )`.
    pub fn prepare_links(&self, ctx: &Ctx, comment: &Comment) -> RfResult<Map<String, Value>> {
        let mut links = Map::new();
        links.insert("self".into(), json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/comments/{}", comment.comment_id))}));
        links.insert(
            "collection".into(),
            json!({"href": rf_core::links::rest_url(ctx, "wp/v2/comments")}),
        );
        if comment.user_id != 0 {
            links.insert("author".into(), json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/users/{}", comment.user_id)), "embeddable": true}));
        }
        if comment.comment_post_id != 0
            && let Some(post) = rf_models::posts::get_post(ctx, comment.comment_post_id)?
        {
            let route = rest_get_route_for_post(ctx, post.id);
            if post.id > 0 && !route.is_empty() {
                links.insert("up".into(), json!({"href": rf_core::links::rest_url(ctx, &route), "embeddable": true, "post_type": post.post_type}));
            }
        }
        if comment.comment_parent != 0 {
            links.insert(
                "in-reply-to".into(),
                json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/comments/{}", comment.comment_parent)), "embeddable": true}),
            );
        }
        let children = rf_models::comments::comment_get_children(
            ctx,
            comment,
            &json!({"count": true, "orderby": "none", "type": "all"}),
        )?;
        if children.count() > 0 {
            let mut args = Map::new();
            args.insert("parent".into(), json!(comment.comment_id));
            if comment.comment_type == "note" {
                args.insert("type".into(), json!(comment.comment_type));
                args.insert("status".into(), json!("all"));
            }
            let href = crate::util::add_query_args(
                &args,
                &rf_core::links::rest_url(ctx, "wp/v2/comments"),
            );
            links.insert("children".into(), json!({"href": href, "embeddable": true}));
        }
        Ok(links)
    }

    /// `prepare_item_for_database( $request )`.
    pub fn prepare_item_for_database(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<Map<String, Value>> {
        let mut c = Map::new();
        let content = request.get_param("content");
        if let Value::String(s) = &content {
            c.insert(
                "comment_content".into(),
                json!(s.trim_matches(|ch: char| " \t\n\r\0\x0B".contains(ch))),
            );
        } else if let Some(Value::String(s)) = content.get("raw") {
            c.insert(
                "comment_content".into(),
                json!(s.trim_matches(|ch: char| " \t\n\r\0\x0B".contains(ch))),
            );
        }
        if request.isset("post") {
            c.insert(
                "comment_post_ID".into(),
                json!(crate::util::int(&request.get_param("post"))),
            );
        }
        if request.isset("parent") {
            c.insert("comment_parent".into(), request.get_param("parent"));
        }
        if request.isset("author") {
            let uid = crate::util::absint(&request.get_param("author"));
            match rf_models::users::get_userdata(ctx, uid)? {
                Some(u) if u.exists() => {
                    c.insert("user_id".into(), json!(u.id));
                    c.insert("comment_author".into(), json!(u.display_name));
                    c.insert("comment_author_email".into(), json!(u.user_email));
                    c.insert("comment_author_url".into(), json!(u.user_url));
                }
                _ => {
                    return rest_error(
                        "rest_comment_author_invalid",
                        tr(ctx, "Invalid comment author ID."),
                        400,
                    );
                }
            }
        }
        if request.isset("author_name") {
            c.insert("comment_author".into(), request.get_param("author_name"));
        }
        if request.isset("author_email") {
            c.insert(
                "comment_author_email".into(),
                request.get_param("author_email"),
            );
        }
        if request.isset("author_url") {
            c.insert("comment_author_url".into(), request.get_param("author_url"));
        }
        let ra = ctx.req.remote_addr.clone();
        if request.isset("author_ip") && current_user_can(ctx, "moderate_comments", &[]) {
            c.insert("comment_author_IP".into(), request.get_param("author_ip"));
        } else if !ra.is_empty() && rest_is_ip_address(&ra).is_some() {
            c.insert("comment_author_IP".into(), json!(ra));
        } else {
            c.insert("comment_author_IP".into(), json!("127.0.0.1"));
        }
        if truthy(&request.get_param("author_user_agent")) {
            c.insert(
                "comment_agent".into(),
                request.get_param("author_user_agent"),
            );
        } else if let Some(ua) = request.get_header("user_agent").filter(|s| !s.is_empty()) {
            c.insert("comment_agent".into(), json!(ua));
        }
        if truthy(&request.get_param("date")) {
            if let Some((d, g)) = rest_get_date_with_gmt(ctx, &request.param_str("date"), false) {
                c.insert("comment_date".into(), json!(d));
                c.insert("comment_date_gmt".into(), json!(g));
            }
        } else if truthy(&request.get_param("date_gmt"))
            && let Some((d, g)) = rest_get_date_with_gmt(ctx, &request.param_str("date_gmt"), true)
        {
            c.insert("comment_date".into(), json!(d));
            c.insert("comment_date_gmt".into(), json!(g));
        }
        if has_filter(ctx, "rest_preprocess_comment") {
            let v = apply_filters(
                ctx,
                "rest_preprocess_comment",
                Value::Object(c),
                &[request.summary_value()],
            );
            if let Some(e) = rf_auth::users::wp_error_from_value(&v) {
                return wp_err(e);
            }
            return Ok(crate::util::to_map(&v));
        }
        Ok(c)
    }

    /// `handle_status_param( $new_status, $comment_id )`.
    pub fn handle_status_param(
        &self,
        ctx: &Ctx,
        new_status: &str,
        comment_id: u64,
    ) -> RfResult<bool> {
        let old = rf_models::comments::wp_get_comment_status(ctx, comment_id)?;
        if old == Some(new_status) {
            return Ok(false);
        }
        Ok(match new_status {
            "approved" | "approve" | "1" => matches!(
                rf_models::comments::wp_set_comment_status(ctx, comment_id, "approve", false)?,
                Ok(true)
            ),
            "hold" | "0" => matches!(
                rf_models::comments::wp_set_comment_status(ctx, comment_id, "hold", false)?,
                Ok(true)
            ),
            "spam" => rf_models::comments::wp_spam_comment(ctx, comment_id)?,
            "unspam" => rf_models::comments::wp_unspam_comment(ctx, comment_id)?,
            "trash" => rf_models::comments::wp_trash_comment(ctx, comment_id)?,
            "untrash" => rf_models::comments::wp_untrash_comment(ctx, comment_id)?,
            _ => false,
        })
    }

    /// `check_read_post_permission( $post, $request )`.
    pub fn check_read_post_permission(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
    ) -> bool {
        let Some(pc) = super::posts_controller_for(ctx, &post.post_type) else {
            return false;
        };
        let p = request.get_param("post");
        let requested_post = truthy(&p)
            && (!(p.is_array() || p.is_object()) || crate::util::array_values(&p).len() == 1);
        let requested_comment = truthy(&request.get_param("id"));
        let mut has_filter_installed = false;
        if (requested_post || requested_comment)
            && pc.can_access_password_content(ctx, post, request)
        {
            add_filter(
                ctx,
                "post_password_required",
                "__return_false",
                10,
                |_, _, _| json!(false),
            );
            has_filter_installed = true;
        }
        let result = if rf_models::posts::post_password_required(ctx, post.id).unwrap_or(false) {
            current_user_can(ctx, "edit_post", &[json!(post.id)])
        } else {
            pc.check_read_permission(ctx, post)
        };
        if has_filter_installed {
            remove_filter(ctx, "post_password_required", "__return_false", Some(10));
        }
        result
    }

    /// `check_read_permission( $comment, $request )`.
    pub fn check_read_permission(
        &self,
        ctx: &Ctx,
        comment: &Comment,
        request: &RestRequest,
    ) -> bool {
        if comment.comment_type != "note"
            && comment.comment_post_id > 0
            && let Ok(Some(post)) = rf_models::posts::get_post(ctx, comment.comment_post_id)
            && self.check_read_post_permission(ctx, &post, request)
            && comment.comment_approved == "1"
        {
            return true;
        }
        let uid = ctx.current_user_id();
        if uid == 0 {
            return false;
        }
        if comment.comment_post_id == 0 && !current_user_can(ctx, "moderate_comments", &[]) {
            return false;
        }
        if comment.user_id != 0 && uid == comment.user_id {
            return true;
        }
        current_user_can(ctx, "edit_comment", &[json!(comment.comment_id)])
    }

    /// `check_edit_permission( $comment )`.
    pub fn check_edit_permission(&self, ctx: &Ctx, comment: &Comment) -> bool {
        if ctx.current_user_id() == 0 {
            return false;
        }
        if comment.comment_type.to_lowercase() == "note" {
            return current_user_can(ctx, "edit_comment", &[json!(comment.comment_id)]);
        }
        if current_user_can(ctx, "moderate_comments", &[]) {
            return true;
        }
        current_user_can(ctx, "edit_comment", &[json!(comment.comment_id)])
    }

    /// `check_assign_author_permission( $author_id )`.
    pub fn check_assign_author_permission(&self, ctx: &Ctx, author_id: u64) -> bool {
        current_user_can(ctx, "moderate_comments", &[])
            && super::posts::is_user_member_of_blog(ctx, author_id)
    }

    /// `check_comment_author_email( $value, $request, $param )`.
    pub fn check_comment_author_email(
        ctx: &Ctx,
        value: &Value,
        request: &RestRequest,
        param: &str,
    ) -> RfResult<Value> {
        let email = to_php_string(value);
        if email.is_empty() || email == "0" {
            return Ok(json!(email));
        }
        if let Err(e) = crate::api::rest_validate_request_arg(ctx, &json!(email), request, param) {
            return wp_err(e);
        }
        Ok(json!(email))
    }

    /// `check_is_comment_content_allowed( $prepared_comment )`.
    pub fn check_is_comment_content_allowed(
        &self,
        ctx: &Ctx,
        prepared: &Map<String, Value>,
    ) -> bool {
        let Some(content) = prepared.get("comment_content").filter(|v| !v.is_null()) else {
            return true;
        };
        let mut check = Map::new();
        for (k, d) in [
            ("comment_post_ID", json!(0)),
            ("comment_author", Value::Null),
            ("comment_author_email", Value::Null),
            ("comment_author_url", Value::Null),
            ("comment_parent", json!(0)),
            ("user_id", json!(0)),
        ] {
            check.insert(k.into(), d);
        }
        for (k, v) in prepared {
            check.insert(k.clone(), v.clone());
        }
        if apply_filters_bool(
            ctx,
            "allow_empty_comment",
            false,
            &[Value::Object(check.clone())],
        ) {
            return true;
        }
        if check.get("comment_type") == Some(&json!("note"))
            && let Some(ns) = check.get("meta").and_then(|m| m.get("_wp_note_status"))
            && (ns == "resolved" || ns == "reopen")
        {
            return true;
        }
        !to_php_string(content).is_empty()
    }

    /// `check_target_post_permission( $post_id, $request, $is_note )`.
    pub fn check_target_post_permission(
        &self,
        ctx: &Ctx,
        post_id: i64,
        request: &RestRequest,
        is_note: bool,
    ) -> RfResult<bool> {
        let no_post = || {
            rest_error(
                "rest_comment_invalid_post_id",
                tr(
                    ctx,
                    "Sorry, you are not allowed to create this comment without a post.",
                ),
                403,
            )
        };
        if post_id == 0 {
            return no_post();
        }
        let code = rest_authorization_required_code(ctx);
        let can = if is_note {
            current_user_can(ctx, "edit_post", &[json!(post_id)])
        } else {
            current_user_can(ctx, "moderate_comments", &[])
                || current_user_can(ctx, "edit_post", &[json!(post_id)])
        };
        if !can {
            if is_note {
                return rest_error(
                    "rest_cannot_create_note",
                    tr(
                        ctx,
                        "Sorry, you are not allowed to create notes for this post.",
                    ),
                    code,
                );
            }
            return rest_error(
                "rest_cannot_edit",
                tr(ctx, "Sorry, you are not allowed to edit this comment."),
                code,
            );
        }
        let Some(post) = (if post_id > 0 {
            rf_models::posts::get_post(ctx, post_id as u64)?
        } else {
            None
        }) else {
            return no_post();
        };
        if !is_note {
            return Ok(true);
        }
        if !check_post_type_supports_notes(ctx, &post.post_type) {
            return rest_error(
                "rest_comment_not_supported_post_type",
                tr(ctx, "Sorry, this post type does not support notes."),
                403,
            );
        }
        if post.post_status == "trash" {
            return rest_error(
                "rest_comment_trash_post",
                tr(
                    ctx,
                    "Sorry, you are not allowed to create a comment on this post.",
                ),
                403,
            );
        }
        if !self.check_read_post_permission(ctx, &post, request) {
            return rest_error(
                "rest_cannot_read_post",
                tr(
                    ctx,
                    "Sorry, you are not allowed to read the post for this comment.",
                ),
                code,
            );
        }
        Ok(true)
    }
}

/// `normalize_query_param( $query_param )`.
pub fn normalize_query_param(p: &str) -> String {
    match p {
        "id" => "comment_ID".into(),
        "post" => "comment_post_ID".into(),
        "parent" => "comment_parent".into(),
        "include" => "comment__in".into(),
        other => format!("comment_{other}"),
    }
}

/// `prepare_status_response( $comment_approved )`.
pub fn prepare_status_response(approved: &str) -> String {
    match approved {
        "hold" | "0" => "hold".into(),
        "approve" | "1" => "approved".into(),
        other => other.into(),
    }
}

/// `check_post_type_supports_notes( $post_type )`.
fn check_post_type_supports_notes(ctx: &Ctx, post_type: &str) -> bool {
    let supports = rf_models::post_types::get_all_post_type_supports(ctx, post_type);
    match supports.get("editor") {
        Some(Value::Array(items)) => items.iter().any(|i| i.get("notes").is_some_and(truthy)),
        Some(Value::Object(m)) => m.values().any(|i| i.get("notes").is_some_and(truthy)),
        _ => false,
    }
}

/// `get_comment_type( $comment )` (comment-template.php).
pub fn get_comment_type(ctx: &Ctx, comment: &Comment) -> String {
    let ty = if comment.comment_type.is_empty() {
        "comment".to_string()
    } else {
        comment.comment_type.clone()
    };
    apply_filters_str(
        ctx,
        "get_comment_type",
        ty,
        &[
            json!(comment.comment_id.to_string()),
            comment_to_value(comment),
        ],
    )
}

/// `get_comment_link( $comment )` (comment-template.php) with default args.
pub fn get_comment_link(ctx: &Ctx, comment: &Comment) -> RfResult<String> {
    let mut link = match rf_models::posts::get_post(ctx, comment.comment_post_id)? {
        Some(p) => rf_models::posts::get_permalink(ctx, &p)?,
        None => String::new(),
    };
    let page_comments = truthy(&rf_core::options::get_option(ctx, "page_comments"));
    let mut args =
        json!({"type": "all", "page": "", "per_page": "", "max_depth": "", "cpage": null});
    if page_comments {
        args["per_page"] = rf_core::options::get_option(ctx, "comments_per_page");
    }
    if !truthy(&args["per_page"]) {
        args["per_page"] = json!(0);
        args["page"] = json!(0);
    }
    let mut cpage = args["page"].clone();
    if cpage == json!("") {
        cpage = match rf_models::comments::get_page_of_comment(ctx, comment.comment_id, &args)? {
            Some(n) => json!(n),
            None => Value::Null,
        };
    }
    if rf_core::options::get_option_str(ctx, "default_comments_page") == "oldest"
        && cpage == json!(1)
    {
        cpage = json!("");
    }
    let using_permalinks = !rf_core::options::get_option_str(ctx, "permalink_structure").is_empty();
    if truthy(&cpage) && page_comments {
        if using_permalinks {
            link = format!(
                "{}comment-page-{}",
                rf_core::util::trailingslashit(&link),
                to_php_string(&cpage)
            );
        } else {
            link = crate::util::add_query_arg("cpage", &to_php_string(&cpage), &link);
        }
    }
    if using_permalinks {
        link = crate::util::user_trailingslashit(ctx, &link);
    }
    let link = format!("{link}#comment-{}", comment.comment_id);
    Ok(apply_filters_str(
        ctx,
        "get_comment_link",
        link,
        &[comment_to_value(comment), args, cpage],
    ))
}
