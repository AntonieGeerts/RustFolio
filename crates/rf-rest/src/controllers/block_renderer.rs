//! `WP_REST_Block_Renderer_Controller` (class-wp-rest-block-renderer-controller.php).

use crate::api::rest_authorization_required_code;
use crate::controller::{RestController, SchemaCache, rest_error, wp_err};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{RestArg, RestEndpoint, RouteArgs, SchemaCallback, args_from_value};
use crate::util::tr;
use indexmap::IndexMap;
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::capabilities::current_user_can;
use std::rc::Rc;

/// `WP_REST_Block_Renderer_Controller`.
#[derive(Default)]
pub struct BlockRendererController {
    schema: SchemaCache,
}

impl RestController for BlockRendererController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "block-renderer".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        json!({
            "$schema": "http://json-schema.org/schema#",
            "title": "rendered-block",
            "type": "object",
            "properties": {
                "rendered": {"description": tr(ctx, "The rendered block."), "type": "string", "required": true, "context": ["edit"]}
            }
        })
    }
    /// This controller's `get_item_schema()` does not add additional fields.
    fn get_item_schema(&self, ctx: &Ctx) -> Value {
        let cached = self.schema.0.borrow().clone();
        match cached {
            Some(s) => s,
            None => {
                let s = self.build_item_schema(ctx);
                *self.schema.0.borrow_mut() = Some(s.clone());
                s
            }
        }
    }
}

fn attributes_schema(ctx: &Ctx, request: &RestRequest) -> Option<Value> {
    let block = rf_blocks::registry::get_block_type(ctx, &request.param_str("name"))?;
    let props = block.get_attributes().clone();
    Some(
        json!({"type": "object", "properties": if props.is_empty() { json!([]) } else { Value::Object(props) }, "additionalProperties": false}),
    )
}

impl BlockRendererController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema_cb = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as SchemaCallback
        };
        let mut args: IndexMap<String, RestArg> = IndexMap::new();
        args.insert(
            "context".into(),
            RestArg::new(self.get_context_param(ctx, json!({"default": "view"}))),
        );
        args.insert(
            "attributes".into(),
            RestArg::new(json!({"description": tr(ctx, "Attributes for the block."), "type": "object", "default": []}))
                .validate_with(|ctx, v, r, _| {
                    let Some(schema) = attributes_schema(ctx, r) else { return Ok(json!(true)) };
                    match crate::schema::rest_validate_value_from_schema(ctx, v, &schema, "") {
                        Ok(()) => Ok(json!(true)),
                        Err(e) => wp_err(e),
                    }
                })
                .sanitize_with(|ctx, v, r, _| {
                    let Some(schema) = attributes_schema(ctx, r) else { return Ok(json!(true)) };
                    match crate::schema::rest_sanitize_value_from_schema(ctx, v, &schema, "") {
                        Ok(v) => Ok(v),
                        Err(e) => wp_err(e),
                    }
                }),
        );
        args.insert(
            "post_id".into(),
            RestArg::new(
                json!({"description": tr(ctx, "ID of the post context."), "type": "integer"}),
            ),
        );
        let (c1, c2) = (self.clone(), self.clone());
        let ep = RestEndpoint::new("GET, POST")
            .callback(move |ctx, r| c1.get_item(ctx, r))
            .permission(move |ctx, r| c2.get_item_permissions_check(ctx, r))
            .args(args);
        let mut ra = RouteArgs::new(vec![ep]).schema_rc(schema_cb);
        ra.args = args_from_value(
            &json!({"name": {"description": tr(ctx, "Unique registered name for the block."), "type": "string"}}),
            None,
        );
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            "/block-renderer/(?P<name>[a-z0-9-]+/[a-z0-9-]+)",
            ra,
            false,
        );
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let post_id = if request.isset("post_id") {
            crate::util::int(&request.get_param("post_id"))
        } else {
            0
        };
        if post_id > 0 {
            let post = rf_models::posts::get_post(ctx, post_id as u64)?;
            if post
                .as_ref()
                .is_none_or(|p| !current_user_can(ctx, "edit_post", &[json!(p.id)]))
            {
                return rest_error(
                    "block_cannot_read",
                    tr(
                        ctx,
                        "Sorry, you are not allowed to read blocks of this post.",
                    ),
                    rest_authorization_required_code(ctx),
                );
            }
        } else if !current_user_can(ctx, "edit_posts", &[]) {
            return rest_error(
                "block_cannot_read",
                tr(
                    ctx,
                    "Sorry, you are not allowed to read blocks as this user.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let post_id = if request.isset("post_id") {
            crate::util::int(&request.get_param("post_id"))
        } else {
            0
        };
        if post_id > 0 {
            let post = rf_models::posts::get_post(ctx, post_id as u64)?;
            crate::bridges::setup_postdata(ctx, post.as_ref());
        }
        let name = request.param_str("name");
        match rf_blocks::registry::get_block_type(ctx, &name) {
            Some(bt) if super::block_types::block_type_is_dynamic(&bt) => {}
            _ => return rest_error("block_invalid", tr(ctx, "Invalid block."), 404),
        }
        let attrs = request.get_param("attributes");
        let block = rf_blocks::parser::ParsedBlock {
            block_name: Some(name),
            attrs,
            inner_blocks: vec![],
            inner_html: String::new(),
            inner_content: vec![],
        };
        let rendered = rf_blocks::render::render_block(ctx, block);
        let mut data = Map::new();
        data.insert("rendered".into(), json!(rendered));
        Ok(RestResponse::new(Value::Object(data)))
    }
}
