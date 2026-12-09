//! `WP_REST_Post_Statuses_Controller` (class-wp-rest-post-statuses-controller.php).

use crate::api::{rest_authorization_required_code, rest_get_route_for_post_type_items};
use crate::controller::{RestController, SchemaCache, context_of, rest_error};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{READABLE, RestEndpoint, RouteArgs, SchemaCallback, args_from_value};
use crate::util::tr;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::capabilities::current_user_can;
use rf_models::types::PostStatus;
use std::rc::Rc;

/// `WP_REST_Post_Statuses_Controller`.
#[derive(Default)]
pub struct PostStatusesController {
    schema: SchemaCache,
}

impl RestController for PostStatusesController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "statuses".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "status",
            "type": "object",
            "properties": {
                "name": {"description": t("The title for the status."), "type": "string", "context": ["embed", "view", "edit"], "readonly": true},
                "private": {"description": t("Whether posts with this status should be private."), "type": "boolean", "context": ["edit"], "readonly": true},
                "protected": {"description": t("Whether posts with this status should be protected."), "type": "boolean", "context": ["edit"], "readonly": true},
                "public": {"description": t("Whether posts of this status should be shown in the front end of the site."), "type": "boolean", "context": ["view", "edit"], "readonly": true},
                "queryable": {"description": t("Whether posts with this status should be publicly-queryable."), "type": "boolean", "context": ["view", "edit"], "readonly": true},
                "show_in_list": {"description": t("Whether to include posts in the edit listing for their post type."), "type": "boolean", "context": ["edit"], "readonly": true},
                "slug": {"description": t("An alphanumeric identifier for the status."), "type": "string", "context": ["embed", "view", "edit"], "readonly": true},
                "date_floating": {"description": t("Whether posts of this status may have floating published dates."), "type": "boolean", "context": ["view", "edit"], "readonly": true}
            }
        })
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "context".into(),
            self.get_context_param(ctx, json!({"default": "view"})),
        );
        m
    }
}

fn can_edit_any(ctx: &Ctx) -> bool {
    rf_models::post_types::get_post_types_objects(ctx, &json!({"show_in_rest": true}), "and")
        .iter()
        .any(|t| current_user_can(ctx, t.cap_of("edit_posts"), &[]))
}

impl PostStatusesController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as SchemaCallback
        };
        let (c1, c2) = (self.clone(), self.clone());
        let ep = RestEndpoint::new(READABLE)
            .callback(move |ctx, r| c1.get_items(ctx, r))
            .permission(move |ctx, r| c2.get_items_permissions_check(ctx, r))
            .args(args_from_value(
                &Value::Object(self.get_collection_params(ctx)),
                None,
            ));
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            "/statuses",
            RouteArgs::new(vec![ep]).schema_rc(schema.clone()),
            false,
        );
        let (c1, c2) = (self.clone(), self.clone());
        let mut args = Map::new();
        args.insert(
            "context".into(),
            self.get_context_param(ctx, json!({"default": "view"})),
        );
        let ep = RestEndpoint::new(READABLE)
            .callback(move |ctx, r| c1.get_item(ctx, r))
            .permission(move |ctx, r| c2.get_item_permissions_check(ctx, r))
            .args_value(Value::Object(args));
        let mut ra = RouteArgs::new(vec![ep]).schema_rc(schema);
        ra.args = args_from_value(
            &json!({"status": {"description": tr(ctx, "An alphanumeric identifier for the status."), "type": "string"}}),
            None,
        );
        crate::api::register_rest_route(ctx, "wp/v2", "/statuses/(?P<status>[\\w-]+)", ra, false);
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if request.param_str("context") == "edit" {
            if can_edit_any(ctx) {
                return Ok(true);
            }
            return rest_error(
                "rest_cannot_view",
                tr(ctx, "Sorry, you are not allowed to manage post statuses."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let mut statuses: Vec<PostStatus> =
            rf_models::post_types::get_post_stati_objects(ctx, &json!({"internal": false}), "and")
                .into_iter()
                .cloned()
                .collect();
        if let Some(trash) = rf_models::post_types::get_post_status_object(ctx, "trash").cloned() {
            // `$statuses['trash'] = ...` keeps an existing key's position.
            match statuses.iter_mut().find(|s| s.name == "trash") {
                Some(slot) => *slot = trash,
                None => statuses.push(trash),
            }
        }
        let mut data = Map::new();
        for obj in statuses {
            if !self.check_read_permission(ctx, &obj) {
                continue;
            }
            let r = self.prepare_item_for_response(ctx, &obj, request)?;
            data.insert(
                obj.name.clone(),
                self.prepare_response_for_collection(ctx, &r)?,
            );
        }
        Ok(RestResponse::new(if data.is_empty() {
            json!([])
        } else {
            Value::Object(data)
        }))
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let Some(status) =
            rf_models::post_types::get_post_status_object(ctx, &request.param_str("status"))
                .cloned()
        else {
            return rest_error("rest_status_invalid", tr(ctx, "Invalid status."), 404);
        };
        if !self.check_read_permission(ctx, &status) {
            return rest_error(
                "rest_cannot_read_status",
                tr(ctx, "Cannot view status."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `check_read_permission( $status )`.
    pub fn check_read_permission(&self, ctx: &Ctx, status: &PostStatus) -> bool {
        if status.public {
            return true;
        }
        if !status.internal || status.name == "trash" {
            return can_edit_any(ctx);
        }
        false
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let Some(obj) =
            rf_models::post_types::get_post_status_object(ctx, &request.param_str("status"))
                .cloned()
        else {
            return rest_error("rest_status_invalid", tr(ctx, "Invalid status."), 404);
        };
        self.prepare_item_for_response(ctx, &obj, request)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        status: &PostStatus,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let fields = self.get_fields_for_response(ctx, request);
        let has = |f: &str| fields.iter().any(|x| x == f);
        let mut data = Map::new();
        if has("name") {
            data.insert("name".into(), json!(status.label));
        }
        if has("private") {
            data.insert("private".into(), json!(status.private));
        }
        if has("protected") {
            data.insert("protected".into(), json!(status.protected));
        }
        if has("public") {
            data.insert("public".into(), json!(status.public));
        }
        if has("queryable") {
            data.insert("queryable".into(), json!(status.publicly_queryable));
        }
        if has("show_in_list") {
            data.insert("show_in_list".into(), json!(status.show_in_admin_all_list));
        }
        if has("slug") {
            data.insert("slug".into(), json!(status.name));
        }
        if has("date_floating") {
            data.insert("date_floating".into(), json!(status.date_floating));
        }
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let mut response = RestResponse::new(data);
        let url = rf_core::links::rest_url(ctx, &rest_get_route_for_post_type_items(ctx, "post"));
        if status.name == "publish" {
            response.add_link("archives", &url, Map::new());
        } else {
            response.add_link(
                "archives",
                &crate::util::add_query_arg("status", &status.name, &url),
                Map::new(),
            );
        }
        if has_filter(ctx, "rest_prepare_status") {
            let sv = serde_json::to_value(status).unwrap_or(Value::Null);
            let v = apply_filters(
                ctx,
                "rest_prepare_status",
                response.to_value(),
                &[sv, request.summary_value()],
            );
            response.update_from_value(v);
        }
        Ok(response)
    }
}
