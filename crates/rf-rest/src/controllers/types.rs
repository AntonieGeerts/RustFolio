//! `WP_REST_Post_Types_Controller` (class-wp-rest-post-types-controller.php).

use crate::api::{
    rest_authorization_required_code, rest_get_route_for_post_type_items, rest_is_field_included,
};
use crate::controller::{RestController, SchemaCache, context_of, rest_error};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{READABLE, RestEndpoint, RouteArgs, SchemaCallback, args_from_value};
use crate::util::tr;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::capabilities::current_user_can;
use rf_models::types::PostType;
use std::rc::Rc;

/// `WP_REST_Post_Types_Controller`.
#[derive(Default)]
pub struct PostTypesController {
    schema: SchemaCache,
}

impl RestController for PostTypesController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "types".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "type",
            "type": "object",
            "properties": {
                "capabilities": {"description": t("All capabilities used by the post type."), "type": "object", "context": ["edit"], "readonly": true},
                "description": {"description": t("A human-readable description of the post type."), "type": "string", "context": ["view", "edit"], "readonly": true},
                "hierarchical": {"description": t("Whether or not the post type should have children."), "type": "boolean", "context": ["view", "edit"], "readonly": true},
                "viewable": {"description": t("Whether or not the post type can be viewed."), "type": "boolean", "context": ["edit"], "readonly": true},
                "labels": {"description": t("Human-readable labels for the post type for various contexts."), "type": "object", "context": ["edit"], "readonly": true},
                "name": {"description": t("The title for the post type."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                "slug": {"description": t("An alphanumeric identifier for the post type."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                "supports": {"description": t("All features, supported by the post type."), "type": "object", "context": ["edit"], "readonly": true},
                "has_archive": {"description": t("If the value is a string, the value will be used as the archive slug. If the value is false the post type has no archive."), "type": ["string", "boolean"], "context": ["view", "edit"], "readonly": true},
                "taxonomies": {"description": t("Taxonomies associated with post type."), "type": "array", "items": {"type": "string"}, "context": ["view", "edit"], "readonly": true},
                "rest_base": {"description": t("REST base route for the post type."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                "rest_namespace": {"description": t("REST route's namespace for the post type."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                "visibility": {"description": t("The visibility settings for the post type."), "type": "object", "context": ["edit"], "readonly": true, "properties": {
                    "show_ui": {"description": t("Whether to generate a default UI for managing this post type."), "type": "boolean"},
                    "show_in_nav_menus": {"description": t("Whether to make the post type available for selection in navigation menus."), "type": "boolean"}
                }},
                "icon": {"description": t("The icon for the post type."), "type": ["string", "null"], "context": ["view", "edit", "embed"], "readonly": true},
                "template": {"type": ["array"], "description": t("The block template associated with the post type."), "readonly": true, "context": ["view", "edit", "embed"]},
                "template_lock": {"type": ["string", "boolean"], "enum": ["all", "insert", "contentOnly", false], "description": t("The template_lock associated with the post type, or false if none."), "readonly": true, "context": ["view", "edit", "embed"]}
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

fn rest_types(ctx: &Ctx) -> Vec<PostType> {
    rf_models::post_types::get_post_types_objects(ctx, &json!({"show_in_rest": true}), "and")
        .into_iter()
        .cloned()
        .collect()
}

impl PostTypesController {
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
            "/types",
            RouteArgs::new(vec![ep]).schema_rc(schema.clone()),
            false,
        );
        let c1 = self.clone();
        let mut args = Map::new();
        args.insert(
            "context".into(),
            self.get_context_param(ctx, json!({"default": "view"})),
        );
        let ep = RestEndpoint::new(READABLE)
            .callback(move |ctx, r| c1.get_item(ctx, r))
            .public()
            .args_value(Value::Object(args));
        let mut ra = RouteArgs::new(vec![ep]).schema_rc(schema);
        ra.args = args_from_value(
            &json!({"type": {"description": tr(ctx, "An alphanumeric identifier for the post type."), "type": "string"}}),
            None,
        );
        crate::api::register_rest_route(ctx, "wp/v2", "/types/(?P<type>[\\w-]+)", ra, false);
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if request.param_str("context") == "edit" {
            if rest_types(ctx)
                .iter()
                .any(|t| current_user_can(ctx, t.cap_of("edit_posts"), &[]))
            {
                return Ok(true);
            }
            return rest_error(
                "rest_cannot_view",
                tr(
                    ctx,
                    "Sorry, you are not allowed to edit posts in this post type.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        let mut data = Map::new();
        for t in rest_types(ctx) {
            if request.param_str("context") == "edit"
                && !current_user_can(ctx, t.cap_of("edit_posts"), &[])
            {
                continue;
            }
            let r = self.prepare_item_for_response(ctx, &t, request)?;
            data.insert(
                t.name.clone(),
                self.prepare_response_for_collection(ctx, &r)?,
            );
        }
        Ok(RestResponse::new(if data.is_empty() {
            json!([])
        } else {
            Value::Object(data)
        }))
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let Some(obj) =
            rf_models::post_types::get_post_type_object(ctx, &request.param_str("type")).cloned()
        else {
            return rest_error("rest_type_invalid", tr(ctx, "Invalid post type."), 404);
        };
        if !obj.show_in_rest {
            return rest_error(
                "rest_cannot_read_type",
                tr(ctx, "Cannot view post type."),
                rest_authorization_required_code(ctx),
            );
        }
        if request.param_str("context") == "edit"
            && !current_user_can(ctx, obj.cap_of("edit_posts"), &[])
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
        self.prepare_item_for_response(ctx, &obj, request)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        pt: &PostType,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let filter = |resp: RestResponse| -> RestResponse {
            if has_filter(ctx, "rest_prepare_post_type") {
                let mut r = resp;
                let v = apply_filters(
                    ctx,
                    "rest_prepare_post_type",
                    r.to_value(),
                    &[
                        serde_json::to_value(pt).unwrap_or_default(),
                        request.summary_value(),
                    ],
                );
                r.update_from_value(v);
                r
            } else {
                resp
            }
        };
        if request.is_method("HEAD") {
            return Ok(filter(RestResponse::new(json!([]))));
        }
        let taxonomies: Vec<String> = super::posts::rest_taxonomies(ctx, &pt.name)
            .iter()
            .map(|t| t.name.clone())
            .collect();
        let base = if pt.rest_base.is_empty() {
            pt.name.clone()
        } else {
            pt.rest_base.clone()
        };
        let ns = if pt.rest_namespace.is_empty() {
            "wp/v2".to_string()
        } else {
            pt.rest_namespace.clone()
        };
        let supports = rf_models::post_types::get_all_post_type_supports(ctx, &pt.name);
        let fields = self.get_fields_for_response(ctx, request);
        let inc = |f: &str| rest_is_field_included(f, &fields);
        let mut data = Map::new();
        if inc("capabilities") {
            data.insert("capabilities".into(), json!(pt.cap));
        }
        if inc("description") {
            data.insert("description".into(), json!(pt.description));
        }
        if inc("hierarchical") {
            data.insert("hierarchical".into(), json!(pt.hierarchical));
        }
        if inc("has_archive") {
            data.insert("has_archive".into(), pt.has_archive.clone());
        }
        if inc("visibility") {
            data.insert(
                "visibility".into(),
                json!({"show_in_nav_menus": pt.show_in_nav_menus, "show_ui": pt.show_ui}),
            );
        }
        if inc("viewable") {
            data.insert(
                "viewable".into(),
                json!(rf_models::post_types::is_post_type_object_viewable(ctx, pt)),
            );
        }
        if inc("labels") {
            data.insert("labels".into(), post_type_labels_value(pt));
        }
        if inc("name") {
            data.insert("name".into(), json!(pt.label));
        }
        if inc("slug") {
            data.insert("slug".into(), json!(pt.name));
        }
        if inc("icon") {
            data.insert(
                "icon".into(),
                pt.menu_icon
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            );
        }
        if inc("supports") {
            data.insert(
                "supports".into(),
                if supports.is_empty() {
                    json!([])
                } else {
                    json!(supports)
                },
            );
        }
        if inc("taxonomies") {
            data.insert("taxonomies".into(), json!(taxonomies));
        }
        if inc("rest_base") {
            data.insert("rest_base".into(), json!(base));
        }
        if inc("rest_namespace") {
            data.insert("rest_namespace".into(), json!(ns));
        }
        if inc("template") {
            data.insert(
                "template".into(),
                if pt.template.is_null() {
                    json!([])
                } else {
                    pt.template.clone()
                },
            );
        }
        if inc("template_lock") {
            data.insert(
                "template_lock".into(),
                if rf_core::php::truthy(&pt.template_lock) {
                    pt.template_lock.clone()
                } else {
                    json!(false)
                },
            );
        }
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let mut response = RestResponse::new(data);
        if inc("_links") || inc("_embedded") {
            response.add_links(&crate::util::to_map(&json!({
                "collection": {"href": rf_core::links::rest_url(ctx, "wp/v2/types")},
                "https://api.w.org/items": {"href": rf_core::links::rest_url(ctx, &rest_get_route_for_post_type_items(ctx, &pt.name))},
            })));
        }
        Ok(filter(response))
    }
}

/// `$post_type->labels` as PHP has it: `WP_Post_Type::get_default_labels()` order with
/// `null` for absent defaults (e.g. `parent_item_colon` of non-hierarchical types),
/// then the custom keys. `rf_models::PostType::labels` drops the nulls.
pub fn post_type_labels_value(pt: &PostType) -> Value {
    let mut out = Map::new();
    for (k, _, _) in rf_models::post_types::default_post_type_labels() {
        let v = pt.labels.get(k).map(|v| json!(v)).unwrap_or(Value::Null);
        out.insert(k.to_string(), v);
    }
    for (k, v) in &pt.labels {
        if !out.contains_key(k) {
            out.insert(k.clone(), json!(v));
        }
    }
    Value::Object(out)
}
