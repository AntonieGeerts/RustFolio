//! `WP_REST_Block_Types_Controller` (class-wp-rest-block-types-controller.php).

use crate::api::{rest_authorization_required_code, rest_is_field_included};
use crate::controller::{RestController, SchemaCache, context_of, rest_error};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{READABLE, RestEndpoint, RouteArgs, SchemaCallback, args_from_value};
use crate::util::tr;
use rf_blocks::BlockType;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::truthy;
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::capabilities::current_user_can;
use std::rc::Rc;
use std::sync::Arc;

/// `WP_REST_Block_Types_Controller::NAME_PATTERN`.
pub const NAME_PATTERN: &str = "^[a-z][a-z0-9-]*/[a-z][a-z0-9-]*$";

const DEPRECATED_FIELDS: [&str; 5] = [
    "editor_script",
    "script",
    "view_script",
    "editor_style",
    "style",
];
const EXTRA_FIELDS: [&str; 26] = [
    "api_version",
    "name",
    "title",
    "description",
    "icon",
    "category",
    "keywords",
    "parent",
    "ancestor",
    "allowed_blocks",
    "provides_context",
    "uses_context",
    "selectors",
    "supports",
    "styles",
    "textdomain",
    "example",
    "editor_script_handles",
    "script_handles",
    "view_script_handles",
    "view_script_module_ids",
    "editor_style_handles",
    "style_handles",
    "view_style_handles",
    "variations",
    "block_hooks",
];

/// `WP_REST_Block_Types_Controller`.
#[derive(Default)]
pub struct BlockTypesController {
    schema: SchemaCache,
}

impl RestController for BlockTypesController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "block-types".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        let ctxs = json!(["embed", "view", "edit"]);
        let inner_blocks = json!({
            "description": t("The list of inner blocks used in the example."), "type": "array",
            "items": {"type": "object", "properties": {
                "name": {"description": t("The name of the inner block."), "type": "string", "pattern": NAME_PATTERN, "required": true},
                "attributes": {"description": t("The attributes of the inner block."), "type": "object"},
                "innerBlocks": {"description": t("A list of the inner block's own inner blocks. This is a recursive definition following the parent innerBlocks schema."), "type": "array"}
            }}
        });
        let example = json!({
            "description": t("Block example."), "type": ["object", "null"], "default": null,
            "properties": {"attributes": {"description": t("The attributes used in the example."), "type": "object"}, "innerBlocks": inner_blocks},
            "context": ctxs, "readonly": true
        });
        let keywords = json!({"description": t("Block keywords."), "type": "array", "items": {"type": "string"}, "default": [], "context": ctxs, "readonly": true});
        let icon = json!({"description": t("Icon of block type."), "type": ["string", "null"], "default": null, "context": ctxs, "readonly": true});
        let category = json!({"description": t("Block category."), "type": ["string", "null"], "default": null, "context": ctxs, "readonly": true});
        let handles = |d: &str| json!({"description": t(d), "type": ["array"], "default": [], "items": {"type": "string"}, "context": ctxs, "readonly": true});
        let names = |d: &str| json!({"description": t(d), "type": ["array", "null"], "items": {"type": "string", "pattern": NAME_PATTERN}, "default": null, "context": ctxs, "readonly": true});
        let deprecated = |d: &str| json!({"description": t(d), "type": ["string", "null"], "default": null, "context": ctxs, "readonly": true});
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "block-type",
            "type": "object",
            "properties": {
                "api_version": {"description": t("Version of block API."), "type": "integer", "default": 1, "context": ctxs, "readonly": true},
                "title": {"description": t("Title of block type."), "type": "string", "default": "", "context": ctxs, "readonly": true},
                "name": {"description": t("Unique name identifying the block type."), "type": "string", "pattern": NAME_PATTERN, "required": true, "context": ctxs, "readonly": true},
                "description": {"description": t("Description of block type."), "type": "string", "default": "", "context": ctxs, "readonly": true},
                "icon": icon,
                "attributes": {"description": t("Block attributes."), "type": ["object", "null"], "properties": [], "default": null, "additionalProperties": {"type": "object"}, "context": ctxs, "readonly": true},
                "provides_context": {"description": t("Context provided by blocks of this type."), "type": "object", "properties": [], "additionalProperties": {"type": "string"}, "default": [], "context": ctxs, "readonly": true},
                "uses_context": {"description": t("Context values inherited by blocks of this type."), "type": "array", "default": [], "items": {"type": "string"}, "context": ctxs, "readonly": true},
                "selectors": {"description": t("Custom CSS selectors."), "type": "object", "default": [], "properties": [], "context": ctxs, "readonly": true},
                "supports": {"description": t("Block supports."), "type": "object", "default": [], "properties": [], "context": ctxs, "readonly": true},
                "category": category,
                "is_dynamic": {"description": t("Is the block dynamically rendered."), "type": "boolean", "default": false, "context": ctxs, "readonly": true},
                "editor_script_handles": handles("Editor script handles."),
                "script_handles": handles("Public facing and editor script handles."),
                "view_script_handles": handles("Public facing script handles."),
                "view_script_module_ids": handles("Public facing script module IDs."),
                "editor_style_handles": handles("Editor style handles."),
                "style_handles": handles("Public facing and editor style handles."),
                "view_style_handles": handles("Public facing style handles."),
                "styles": {"description": t("Block style variations."), "type": "array", "items": {"type": "object", "properties": {
                    "name": {"description": t("Unique name identifying the style."), "type": "string", "required": true},
                    "label": {"description": t("The human-readable label for the style."), "type": "string"},
                    "inline_style": {"description": t("Inline CSS code that registers the CSS class required for the style."), "type": "string"},
                    "style_handle": {"description": t("Contains the handle that defines the block style."), "type": "string"}
                }}, "default": [], "context": ctxs, "readonly": true},
                "variations": {"description": t("Block variations."), "type": "array", "items": {"type": "object", "properties": {
                    "name": {"description": t("The unique and machine-readable name."), "type": "string", "required": true},
                    "title": {"description": t("A human-readable variation title."), "type": "string", "required": true},
                    "description": {"description": t("A detailed variation description."), "type": "string", "required": false},
                    "category": category,
                    "icon": icon,
                    "isDefault": {"description": t("Indicates whether the current variation is the default one."), "type": "boolean", "required": false, "default": false},
                    "attributes": {"description": t("The initial values for attributes."), "type": "object"},
                    "innerBlocks": inner_blocks,
                    "example": example,
                    "scope": {"description": t("The list of scopes where the variation is applicable. When not provided, it assumes all available scopes."), "type": ["array", "null"], "default": null,
                              "items": {"type": "string", "enum": ["block", "inserter", "transform"]}, "readonly": true},
                    "keywords": keywords
                }}, "readonly": true, "context": ctxs, "default": null},
                "textdomain": {"description": t("Public text domain."), "type": ["string", "null"], "default": null, "context": ctxs, "readonly": true},
                "parent": names("Parent blocks."),
                "ancestor": names("Ancestor blocks."),
                "allowed_blocks": names("Allowed child block types."),
                "keywords": keywords,
                "example": example,
                "block_hooks": {"description": t("This block is automatically inserted near any occurrence of the block types used as keys of this map, into a relative position given by the corresponding value."),
                    "type": "object", "patternProperties": {NAME_PATTERN: {"type": "string", "enum": ["before", "after", "first_child", "last_child"]}}, "default": [], "context": ctxs, "readonly": true},
                "editor_script": deprecated("Editor script handle. DEPRECATED: Use `editor_script_handles` instead."),
                "script": deprecated("Public facing and editor script handle. DEPRECATED: Use `script_handles` instead."),
                "view_script": deprecated("Public facing script handle. DEPRECATED: Use `view_script_handles` instead."),
                "editor_style": deprecated("Editor style handle. DEPRECATED: Use `editor_style_handles` instead."),
                "style": deprecated("Public facing and editor style handle. DEPRECATED: Use `style_handles` instead.")
            }
        })
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "context".into(),
            self.get_context_param(ctx, json!({"default": "view"})),
        );
        m.insert(
            "namespace".into(),
            json!({"description": tr(ctx, "Block namespace."), "type": "string"}),
        );
        m
    }
}

/// `WP_Block_Type::is_dynamic()`. Core dynamic blocks count as dynamic even before the
/// crate that ports their PHP `render_callback` has attached it (wave-2 render callbacks),
/// as in PHP, where every core dynamic block is registered with a callback.
pub fn block_type_is_dynamic(bt: &BlockType) -> bool {
    bt.is_dynamic()
        || rf_blocks::metadata::CORE_DYNAMIC_BLOCK_TYPES.contains(&bt.name.as_str())
        // register_legacy_post_comments_block() reuses render_block_core_comments.
        || bt.name == "core/post-comments"
}

/// `$block_type->$field` with `isset()` semantics (`None` = not set / null), through the
/// `__get()` magic for `variations`, `uses_context` and the deprecated handle fields.
fn block_type_field(ctx: &Ctx, bt: &BlockType, field: &str) -> Option<Value> {
    match field {
        "variations" => Some(Value::Array(bt.get_variations(ctx))),
        "uses_context" => Some(json!(bt.get_uses_context(ctx))),
        f if DEPRECATED_FIELDS.contains(&f) => {
            Some(bt.deprecated_handle(f)).filter(|v| !v.is_null())
        }
        f => bt.to_props().get(f).cloned().filter(|v| !v.is_null()),
    }
}

impl BlockTypesController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema_cb = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as SchemaCallback
        };
        for route in ["/block-types", "/block-types/(?P<namespace>[a-zA-Z0-9_-]+)"] {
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
                route,
                RouteArgs::new(vec![ep]).schema_rc(schema_cb.clone()),
                false,
            );
        }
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
        let mut ra = RouteArgs::new(vec![ep]).schema_rc(schema_cb);
        ra.args = args_from_value(
            &json!({
                "name": {"description": tr(ctx, "Block name."), "type": "string"},
                "namespace": {"description": tr(ctx, "Block namespace."), "type": "string"}
            }),
            None,
        );
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            "/block-types/(?P<namespace>[a-zA-Z0-9_-]+)/(?P<name>[a-zA-Z0-9_-]+)",
            ra,
            false,
        );
    }

    /// `check_read_permission()`.
    pub fn check_read_permission(&self, ctx: &Ctx) -> RfResult<bool> {
        if current_user_can(ctx, "edit_posts", &[]) {
            return Ok(true);
        }
        for pt in rf_models::post_types::get_post_types_objects(
            ctx,
            &json!({"show_in_rest": true}),
            "and",
        ) {
            if current_user_can(ctx, pt.cap_of("edit_posts"), &[]) {
                return Ok(true);
            }
        }
        rest_error(
            "rest_block_type_cannot_view",
            tr(ctx, "Sorry, you are not allowed to manage block types."),
            rest_authorization_required_code(ctx),
        )
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _request: &RestRequest) -> RfResult<bool> {
        self.check_read_permission(ctx)
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        let ns = request.get_param("namespace");
        let ns = if truthy(&ns) {
            rf_core::php::to_php_string(&ns)
        } else {
            String::new()
        };
        let mut data = Vec::new();
        for bt in rf_blocks::registry::get_all_block_types(ctx) {
            if !ns.is_empty() && bt.name.split('/').next().unwrap_or("") != ns {
                continue;
            }
            let r = self.prepare_item_for_response(ctx, &bt, request)?;
            data.push(self.prepare_response_for_collection(ctx, &r)?);
        }
        Ok(RestResponse::new(Value::Array(data)))
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.check_read_permission(ctx)?;
        self.get_block(
            ctx,
            &format!(
                "{}/{}",
                request.param_str("namespace"),
                request.param_str("name")
            ),
        )?;
        Ok(true)
    }

    /// `get_block( $name )`.
    pub fn get_block(&self, ctx: &Ctx, name: &str) -> RfResult<Arc<BlockType>> {
        match rf_blocks::registry::get_block_type(ctx, name) {
            Some(b) => Ok(b),
            None => rest_error(
                "rest_block_type_invalid",
                tr(ctx, "Invalid block type."),
                404,
            ),
        }
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let bt = self.get_block(
            ctx,
            &format!(
                "{}/{}",
                request.param_str("namespace"),
                request.param_str("name")
            ),
        )?;
        self.prepare_item_for_response(ctx, &bt, request)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        bt: &BlockType,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let filter = |mut r: RestResponse| -> RestResponse {
            if has_filter(ctx, "rest_prepare_block_type") {
                let v = apply_filters(
                    ctx,
                    "rest_prepare_block_type",
                    r.to_value(),
                    &[Value::Object(bt.to_props()), request.summary_value()],
                );
                r.update_from_value(v);
            }
            r
        };
        if request.is_method("HEAD") {
            return Ok(filter(RestResponse::new(json!([]))));
        }
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        if rest_is_field_included("attributes", &fields) {
            let a = bt.get_attributes();
            data.insert(
                "attributes".into(),
                if a.is_empty() {
                    json!([])
                } else {
                    Value::Object(a.clone())
                },
            );
        }
        if rest_is_field_included("is_dynamic", &fields) {
            data.insert("is_dynamic".into(), json!(block_type_is_dynamic(bt)));
        }
        let schema = self.get_item_schema(ctx);
        for field in EXTRA_FIELDS.iter().chain(DEPRECATED_FIELDS.iter()) {
            if !rest_is_field_included(field, &fields) {
                continue;
            }
            let prop = schema["properties"][*field].clone();
            let value = match block_type_field(ctx, bt, field) {
                Some(v) => {
                    if DEPRECATED_FIELDS.contains(field) {
                        if let Value::Array(a) = &v {
                            a.first().cloned().unwrap_or(json!(""))
                        } else {
                            v
                        }
                    } else {
                        v
                    }
                }
                None => match prop.get("default") {
                    Some(d) => d.clone(),
                    None => json!(""),
                },
            };
            let v = crate::schema::rest_sanitize_value_from_schema(ctx, &value, &prop, "")
                .unwrap_or(Value::Null);
            data.insert(field.to_string(), v);
        }
        if rest_is_field_included("styles", &fields) {
            // The request-time `WP_Block_Styles_Registry` (boot registrations plus any made
            // while handling this request).
            let registered: Vec<Value> = rf_blocks::styles::block_styles_registry(ctx)
                .borrow()
                .get_registered_styles_for_block(&bt.name)
                .into_values()
                .collect();
            let mut merged: Vec<Value> =
                crate::util::array_values(data.get("styles").unwrap_or(&json!([])));
            merged.extend(registered);
            // `array_filter()` keeps keys: an object when an element was removed.
            let removed = merged.iter().any(|v| !truthy(v));
            let styles = if removed {
                let mut m = Map::new();
                for (i, v) in merged.into_iter().enumerate() {
                    if truthy(&v) {
                        m.insert(i.to_string(), v);
                    }
                }
                Value::Object(m)
            } else {
                Value::Array(merged)
            };
            data.insert("styles".into(), styles);
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if rest_is_field_included("_links", &fields) || rest_is_field_included("_embedded", &fields)
        {
            let ns = bt.name.split('/').next().unwrap_or("").to_string();
            let mut links = Map::new();
            links.insert(
                "collection".into(),
                json!({"href": rf_core::links::rest_url(ctx, "wp/v2/block-types")}),
            );
            links.insert("self".into(), json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/block-types/{}", bt.name))}));
            links.insert(
                "up".into(),
                json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/block-types/{ns}"))}),
            );
            if block_type_is_dynamic(bt) {
                links.insert(
                    "https://api.w.org/render-block".into(),
                    json!({"href": crate::util::add_query_arg("context", "edit", &rf_core::links::rest_url(ctx, &format!("wp/v2/block-renderer/{}", bt.name)))}),
                );
            }
            response.add_links(&links);
        }
        Ok(filter(response))
    }
}
