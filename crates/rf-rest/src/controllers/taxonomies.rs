//! `WP_REST_Taxonomies_Controller` (class-wp-rest-taxonomies-controller.php).

use crate::api::{
    rest_authorization_required_code, rest_get_route_for_taxonomy_items, rest_is_field_included,
};
use crate::controller::{RestController, SchemaCache, context_of, rest_error};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{READABLE, RestEndpoint, RouteArgs, SchemaCallback, args_from_value};
use crate::util::tr;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::capabilities::current_user_can;
use rf_models::types::Taxonomy;
use std::rc::Rc;

/// `WP_REST_Taxonomies_Controller`.
#[derive(Default)]
pub struct TaxonomiesController {
    schema: SchemaCache,
}

impl RestController for TaxonomiesController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "taxonomies".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "taxonomy",
            "type": "object",
            "properties": {
                "capabilities": {"description": t("All capabilities used by the taxonomy."), "type": "object", "context": ["edit"], "readonly": true},
                "description": {"description": t("A human-readable description of the taxonomy."), "type": "string", "context": ["view", "edit"], "readonly": true},
                "hierarchical": {"description": t("Whether or not the taxonomy should have children."), "type": "boolean", "context": ["view", "edit"], "readonly": true},
                "labels": {"description": t("Human-readable labels for the taxonomy for various contexts."), "type": "object", "context": ["edit"], "readonly": true},
                "name": {"description": t("The title for the taxonomy."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                "slug": {"description": t("An alphanumeric identifier for the taxonomy."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                "show_cloud": {"description": t("Whether or not the term cloud should be displayed."), "type": "boolean", "context": ["edit"], "readonly": true},
                "types": {"description": t("Types associated with the taxonomy."), "type": "array", "items": {"type": "string"}, "context": ["view", "edit"], "readonly": true},
                "rest_base": {"description": t("REST base route for the taxonomy."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                "rest_namespace": {"description": t("REST namespace route for the taxonomy."), "type": "string", "context": ["view", "edit", "embed"], "readonly": true},
                "visibility": {"description": t("The visibility settings for the taxonomy."), "type": "object", "context": ["edit"], "readonly": true, "properties": {
                    "public": {"description": t("Whether a taxonomy is intended for use publicly either via the admin interface or by front-end users."), "type": "boolean"},
                    "publicly_queryable": {"description": t("Whether the taxonomy is publicly queryable."), "type": "boolean"},
                    "show_ui": {"description": t("Whether to generate a default UI for managing this taxonomy."), "type": "boolean"},
                    "show_admin_column": {"description": t("Whether to allow automatic creation of taxonomy columns on associated post-types table."), "type": "boolean"},
                    "show_in_nav_menus": {"description": t("Whether to make the taxonomy available for selection in navigation menus."), "type": "boolean"},
                    "show_in_quick_edit": {"description": t("Whether to show the taxonomy in the quick/bulk edit panel."), "type": "boolean"}
                }}
            }
        })
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "context".into(),
            self.get_context_param(ctx, json!({"default": "view"})),
        );
        m.insert("type".into(), json!({"description": tr(ctx, "Limit results to taxonomies associated with a specific post type."), "type": "string"}));
        m
    }
}

fn prop(t: &Taxonomy, key: &str, fallback: Value) -> Value {
    t.props.get(key).cloned().unwrap_or(fallback)
}

impl TaxonomiesController {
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
            "/taxonomies",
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
            &json!({"taxonomy": {"description": tr(ctx, "An alphanumeric identifier for the taxonomy."), "type": "string"}}),
            None,
        );
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            "/taxonomies/(?P<taxonomy>[\\w-]+)",
            ra,
            false,
        );
    }

    fn taxonomies_for(&self, ctx: &Ctx, request: &RestRequest) -> Vec<Rc<Taxonomy>> {
        let ty = request.get_param("type");
        if rf_core::php::truthy(&ty) {
            let t = rf_core::php::to_php_string(&ty);
            rf_models::taxonomies::get_object_taxonomies_objects(ctx, &[t.as_str()])
        } else {
            rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({}), "and")
        }
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if request.param_str("context") == "edit" {
            for t in self.taxonomies_for(ctx, request) {
                if t.show_in_rest
                    && current_user_can(
                        ctx,
                        t.cap.get("assign_terms").map(String::as_str).unwrap_or(""),
                        &[],
                    )
                {
                    return Ok(true);
                }
            }
            return rest_error(
                "rest_cannot_view",
                tr(
                    ctx,
                    "Sorry, you are not allowed to manage terms in this taxonomy.",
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
        for t in self.taxonomies_for(ctx, request) {
            if !t.show_in_rest
                || (request.param_str("context") == "edit"
                    && !current_user_can(
                        ctx,
                        t.cap.get("assign_terms").map(String::as_str).unwrap_or(""),
                        &[],
                    ))
            {
                continue;
            }
            let r = self.prepare_item_for_response(ctx, &t, request)?;
            data.insert(
                t.name.clone(),
                self.prepare_response_for_collection(ctx, &r)?,
            );
        }
        // `(object) $data` keeps an empty collection a JSON object.
        Ok(RestResponse::new(Value::Object(data)))
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &request.param_str("taxonomy")) {
            if !t.show_in_rest {
                return Ok(false);
            }
            if request.param_str("context") == "edit"
                && !current_user_can(
                    ctx,
                    t.cap.get("assign_terms").map(String::as_str).unwrap_or(""),
                    &[],
                )
            {
                return rest_error(
                    "rest_forbidden_context",
                    tr(
                        ctx,
                        "Sorry, you are not allowed to manage terms in this taxonomy.",
                    ),
                    rest_authorization_required_code(ctx),
                );
            }
        }
        Ok(true)
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &request.param_str("taxonomy"))
        else {
            return rest_error("rest_taxonomy_invalid", tr(ctx, "Invalid taxonomy."), 404);
        };
        self.prepare_item_for_response(ctx, &t, request)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        t: &Taxonomy,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let filter = |resp: RestResponse| -> RestResponse {
            if has_filter(ctx, "rest_prepare_taxonomy") {
                let mut r = resp;
                let v = apply_filters(
                    ctx,
                    "rest_prepare_taxonomy",
                    r.to_value(),
                    &[
                        rf_models::taxonomies::taxonomy_to_value(t),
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
        let base = super::posts::tax_base(t);
        let fields = self.get_fields_for_response(ctx, request);
        let has = |f: &str| fields.iter().any(|x| x == f);
        let mut data = Map::new();
        if has("name") {
            data.insert("name".into(), json!(t.label));
        }
        if has("slug") {
            data.insert("slug".into(), json!(t.name));
        }
        if has("capabilities") {
            data.insert("capabilities".into(), prop(t, "cap", json!(t.cap)));
        }
        if has("description") {
            data.insert("description".into(), json!(t.description));
        }
        if has("labels") {
            data.insert("labels".into(), prop(t, "labels", json!(t.labels)));
        }
        if has("types") {
            data.insert("types".into(), json!(t.object_type));
        }
        if has("show_cloud") {
            data.insert(
                "show_cloud".into(),
                prop(t, "show_tagcloud", json!(t.show_tagcloud)),
            );
        }
        if has("hierarchical") {
            data.insert(
                "hierarchical".into(),
                prop(t, "hierarchical", json!(t.hierarchical)),
            );
        }
        if has("rest_base") {
            data.insert("rest_base".into(), json!(base));
        }
        if has("rest_namespace") {
            data.insert(
                "rest_namespace".into(),
                prop(t, "rest_namespace", json!(t.rest_namespace)),
            );
        }
        if has("visibility") {
            data.insert(
                "visibility".into(),
                json!({
                    "public": t.public,
                    "publicly_queryable": t.publicly_queryable,
                    "show_admin_column": t.show_admin_column,
                    "show_in_nav_menus": t.show_in_nav_menus,
                    "show_in_quick_edit": t.show_in_quick_edit,
                    "show_ui": t.show_ui,
                }),
            );
        }
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let mut response = RestResponse::new(data);
        if rest_is_field_included("_links", &fields) || rest_is_field_included("_embedded", &fields)
        {
            response.add_links(&crate::util::to_map(&json!({
                "collection": {"href": rf_core::links::rest_url(ctx, "wp/v2/taxonomies")},
                "https://api.w.org/items": {"href": rf_core::links::rest_url(ctx, &rest_get_route_for_taxonomy_items(ctx, &t.name))},
            })));
        }
        Ok(filter(response))
    }
}
