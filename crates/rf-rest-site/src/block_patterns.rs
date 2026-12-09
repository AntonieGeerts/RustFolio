//! `WP_REST_Block_Patterns_Controller` and `WP_REST_Block_Pattern_Categories_Controller`
//! (class-wp-rest-block-patterns-controller.php, class-wp-rest-block-pattern-categories-controller.php).

use crate::base::*;
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{READABLE, RouteArgs};
use std::cell::Cell;
use std::rc::Rc;

/// `WP_REST_Block_Patterns_Controller`.
#[derive(Default)]
pub struct BlockPatternsController {
    schema: SchemaCache,
    remote_patterns_loaded: Cell<bool>,
}

fn prop(ctx: &Ctx, desc: &str, ty: &str) -> Value {
    json!({"description": tr(ctx, desc), "type": ty, "readonly": true, "context": ["view", "edit", "embed"]})
}

impl RestController for BlockPatternsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "block-patterns/patterns".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut source = prop(ctx, "Where the pattern comes from e.g. core", "string");
        source["enum"] = json!(["core", "plugin", "theme", "pattern-directory/core", "pattern-directory/theme", "pattern-directory/featured"]);
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "block-pattern",
            "type": "object",
            "properties": {
                "name": prop(ctx, "The pattern name.", "string"),
                "title": prop(ctx, "The pattern title, in human readable format.", "string"),
                "content": prop(ctx, "The pattern content.", "string"),
                "description": prop(ctx, "The pattern detailed description.", "string"),
                "viewport_width": prop(ctx, "The pattern viewport width for inserter preview.", "number"),
                "inserter": prop(ctx, "Determines whether the pattern is visible in inserter.", "boolean"),
                "categories": prop(ctx, "The pattern category slugs.", "array"),
                "keywords": prop(ctx, "The pattern keywords.", "array"),
                "block_types": prop(ctx, "Block types that the pattern is intended to be used with.", "array"),
                "post_types": prop(ctx, "An array of post types that the pattern is restricted to be used with.", "array"),
                "template_types": prop(ctx, "An array of template types where the pattern fits.", "array"),
                "source": source
            }
        })
    }
}

impl BlockPatternsController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check);
        route(ctx, "wp/v2", "/block-patterns/patterns", RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self)));
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        if can(ctx, "edit_posts") || can_edit_any_rest_post_type(ctx) {
            return Ok(true);
        }
        err("rest_cannot_view", tr(ctx, "Sorry, you are not allowed to view the registered block patterns."), auth_code(ctx))
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if !self.remote_patterns_loaded.get() {
            rf_theme::patterns::_load_remote_block_patterns(ctx);
            rf_theme::patterns::_load_remote_featured_patterns(ctx);
            rf_theme::patterns::_register_remote_theme_patterns(ctx);
            self.remote_patterns_loaded.set(true);
        }
        let mut out = Vec::new();
        for pattern in rf_theme::patterns::get_all_registered_block_patterns(ctx) {
            let migrated = migrate_pattern_categories(pattern);
            let r = self.prepare_item_for_response(ctx, migrated, request)?;
            out.push(self.prepare_response_for_collection(ctx, &r)?);
        }
        Ok(RestResponse::new(Value::Array(out)))
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, mut item: Map<String, Value>, request: &RestRequest) -> RfResult<RestResponse> {
        let content = item.get("content").map(rf_core::php::to_php_string).unwrap_or_default();
        let blocks = rf_blocks::resolve_pattern_blocks(ctx, rf_blocks::parser::parse_blocks(&content));
        item.insert("content".into(), json!(rf_blocks::serialize::serialize_blocks(&blocks)));
        let fields = self.get_fields_for_response(ctx, request);
        let keys = [
            ("name", "name"),
            ("title", "title"),
            ("content", "content"),
            ("description", "description"),
            ("viewportWidth", "viewport_width"),
            ("inserter", "inserter"),
            ("categories", "categories"),
            ("keywords", "keywords"),
            ("blockTypes", "block_types"),
            ("postTypes", "post_types"),
            ("templateTypes", "template_types"),
            ("source", "source"),
        ];
        let mut data = Map::new();
        for (ik, rk) in keys {
            if let Some(v) = item.get(ik).filter(|v| !v.is_null())
                && inc(&fields, rk)
            {
                data.insert(rk.into(), v.clone());
            }
        }
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        Ok(RestResponse::new(data))
    }
}

/// `migrate_pattern_categories( $pattern )`.
fn migrate_pattern_categories(mut pattern: Map<String, Value>) -> Map<String, Value> {
    if let Some(Value::Array(cats)) = pattern.get_mut("categories") {
        for c in cats.iter_mut() {
            let m = match c.as_str() {
                Some("buttons") => "call-to-action",
                Some("columns") => "text",
                Some("query") => "posts",
                _ => continue,
            };
            *c = json!(m);
        }
    }
    pattern
}

/// `WP_REST_Block_Pattern_Categories_Controller`.
#[derive(Default)]
pub struct BlockPatternCategoriesController {
    schema: SchemaCache,
}

impl RestController for BlockPatternCategoriesController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "block-patterns/categories".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "block-pattern-category",
            "type": "object",
            "properties": {
                "name": prop(ctx, "The category name.", "string"),
                "label": prop(ctx, "The category label, in human readable format.", "string"),
                "description": prop(ctx, "The category description, in human readable format.", "string")
            }
        })
    }
}

impl BlockPatternCategoriesController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check);
        route(ctx, "wp/v2", "/block-patterns/categories", RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self)));
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, _r: &RestRequest) -> RfResult<bool> {
        if can(ctx, "edit_posts") || can_edit_any_rest_post_type(ctx) {
            return Ok(true);
        }
        err("rest_cannot_view", tr(ctx, "Sorry, you are not allowed to view the registered block pattern categories."), auth_code(ctx))
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        let mut out = Vec::new();
        for cat in rf_theme::patterns::get_all_registered_block_pattern_categories(ctx) {
            let fields = self.get_fields_for_response(ctx, request);
            let mut data = Map::new();
            for k in ["name", "label", "description"] {
                if let Some(v) = cat.get(k).filter(|v| !v.is_null())
                    && inc(&fields, k)
                {
                    data.insert(k.into(), v.clone());
                }
            }
            let context = context_of(request);
            let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
            let data = self.filter_response_by_context(ctx, data, &context);
            out.push(self.prepare_response_for_collection(ctx, &RestResponse::new(data))?);
        }
        Ok(RestResponse::new(Value::Array(out)))
    }
}
