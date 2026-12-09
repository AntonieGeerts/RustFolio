//! `WP_REST_Controller` (wp-includes/rest-api/endpoints/class-wp-rest-controller.php).
//!
//! Controllers implement [`RestController`]: `build_item_schema()` returns the base schema
//! (PHP's body of `get_item_schema()` before `add_additional_fields_schema()`), which the
//! trait caches like `$this->schema`. The other base-class methods are provided.

use crate::fields::{RestFieldArgs, get_additional_fields};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::util::{to_map, tr, wp_parse_list};
use indexmap::IndexMap;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use std::cell::RefCell;

/// The cached base schema of a controller (`$this->schema`).
#[derive(Default)]
pub struct SchemaCache(pub RefCell<Option<Value>>);

/// `WP_REST_Controller`.
pub trait RestController {
    /// `$this->namespace`.
    fn namespace(&self) -> String;
    /// `$this->rest_base`.
    fn rest_base(&self) -> String;
    /// The schema cache (`$this->schema`).
    fn schema_cache(&self) -> &SchemaCache;
    /// The base item schema (without additional fields).
    fn build_item_schema(&self, ctx: &Ctx) -> Value;

    /// `get_item_schema()`.
    fn get_item_schema(&self, ctx: &Ctx) -> Value {
        let cached = self.schema_cache().0.borrow().clone();
        let base = match cached {
            Some(s) => s,
            None => {
                let s = self.build_item_schema(ctx);
                *self.schema_cache().0.borrow_mut() = Some(s.clone());
                s
            }
        };
        self.add_additional_fields_schema(ctx, base)
    }

    /// `get_public_item_schema()`.
    fn get_public_item_schema(&self, ctx: &Ctx) -> Value {
        let mut schema = self.get_item_schema(ctx);
        if let Some(Value::Object(props)) = schema.get_mut("properties") {
            for (_, p) in props.iter_mut() {
                if let Value::Object(m) = p {
                    m.shift_remove("arg_options");
                }
            }
        }
        schema
    }

    /// `get_context_param( $args )`.
    fn get_context_param(&self, ctx: &Ctx, args: Value) -> Value {
        let mut details = Map::new();
        details.insert(
            "description".into(),
            json!(tr(
                ctx,
                "Scope under which the request is made; determines fields present in response."
            )),
        );
        details.insert("type".into(), json!("string"));
        details.insert("sanitize_callback".into(), json!("sanitize_key"));
        details.insert(
            "validate_callback".into(),
            json!("rest_validate_request_arg"),
        );
        let schema = self.get_item_schema(ctx);
        let props = schema
            .get("properties")
            .filter(|v| truthy(v))
            .map(to_map)
            .unwrap_or_default();
        if !props.is_empty() {
            let mut contexts: Vec<String> = Vec::new();
            for attrs in props.values() {
                if let Some(c) = attrs.get("context").filter(|v| truthy(v)) {
                    for x in crate::util::array_values(c) {
                        let s = to_php_string(&x);
                        if !contexts.contains(&s) {
                            contexts.push(s);
                        }
                    }
                }
            }
            if !contexts.is_empty() {
                contexts.sort();
                contexts.reverse();
                details.insert("enum".into(), json!(contexts));
            }
        }
        for (k, v) in to_map(&args) {
            details.insert(k, v);
        }
        Value::Object(details)
    }

    /// `get_collection_params()`.
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        base_collection_params(self, ctx)
    }

    /// `filter_response_by_context( $response_data, $context )`.
    fn filter_response_by_context(&self, ctx: &Ctx, data: Value, context: &str) -> Value {
        let schema = self.get_item_schema(ctx);
        crate::schema::rest_filter_response_by_context(ctx, data, &schema, context)
    }

    /// `get_object_type()`.
    fn get_object_type(&self, ctx: &Ctx) -> Option<String> {
        let schema = self.get_item_schema(ctx);
        schema.get("title").map(to_php_string)
    }

    /// `get_additional_fields( $object_type )`.
    fn get_additional_fields(
        &self,
        ctx: &Ctx,
        object_type: Option<&str>,
    ) -> IndexMap<String, RestFieldArgs> {
        let ot = match object_type {
            Some(t) if !t.is_empty() => t.to_string(),
            _ => match self.get_object_type(ctx) {
                Some(t) if !t.is_empty() => t,
                _ => return IndexMap::new(),
            },
        };
        get_additional_fields(ctx, &ot)
    }

    /// `add_additional_fields_schema( $schema )`.
    fn add_additional_fields_schema(&self, ctx: &Ctx, schema: Value) -> Value {
        let Some(title) = schema.get("title").filter(|v| truthy(v)).map(to_php_string) else {
            return schema;
        };
        let fields = get_additional_fields(ctx, &title);
        let mut schema = schema;
        for (name, opts) in fields {
            let Some(s) = opts.schema.filter(truthy) else {
                continue;
            };
            if let Value::Object(m) = &mut schema {
                let props = m
                    .entry("properties")
                    .or_insert_with(|| Value::Object(Map::new()));
                if !props.is_object() {
                    *props = Value::Object(to_map(props));
                }
                if let Value::Object(p) = props {
                    p.insert(name, s);
                }
            }
        }
        schema
    }

    /// `add_additional_fields_to_object( $response_data, $request )`.
    fn add_additional_fields_to_object(
        &self,
        ctx: &Ctx,
        data: Value,
        request: &RestRequest,
    ) -> RfResult<Value> {
        let fields = self.get_additional_fields(ctx, None);
        if fields.is_empty() {
            return Ok(data);
        }
        let requested = self.get_fields_for_response(ctx, request);
        let object_type = self.get_object_type(ctx).unwrap_or_default();
        let mut data = data;
        for (name, opts) in fields {
            let Some(get) = opts.get_callback else {
                continue;
            };
            if !crate::api::rest_is_field_included(&name, &requested) {
                continue;
            }
            let v = get(ctx, &data, &name, request, &object_type)?;
            if let Value::Object(m) = &mut data {
                m.insert(name, v);
            }
        }
        Ok(data)
    }

    /// `update_additional_fields_for_object( $data_object, $request )`.
    fn update_additional_fields_for_object(
        &self,
        ctx: &Ctx,
        object: &Value,
        request: &RestRequest,
    ) -> RfResult<Result<(), WpError>> {
        let fields = self.get_additional_fields(ctx, None);
        let object_type = self.get_object_type(ctx).unwrap_or_default();
        for (name, opts) in fields {
            let Some(upd) = opts.update_callback else {
                continue;
            };
            if !request.isset(&name) {
                continue;
            }
            let v = request.get_param(&name);
            if let Err(e) = upd(ctx, &v, object, &name, request, &object_type)? {
                return Ok(Err(e));
            }
        }
        Ok(Ok(()))
    }

    /// `get_fields_for_response( $request )`.
    fn get_fields_for_response(&self, ctx: &Ctx, request: &RestRequest) -> Vec<String> {
        let schema = self.get_item_schema(ctx);
        let mut properties: IndexMap<String, Value> = schema
            .get("properties")
            .map(to_map)
            .unwrap_or_default()
            .into_iter()
            .collect();
        for (name, opts) in self.get_additional_fields(ctx, None) {
            if opts.schema.is_none() {
                properties.insert(name, json!({}));
            }
        }
        let context = request.get_param("context");
        if truthy(&context) {
            let c = to_php_string(&context);
            properties.retain(|_, o| match o.get("context").filter(|v| truthy(v)) {
                Some(list) => crate::util::array_values(list)
                    .iter()
                    .any(|x| x.as_str() == Some(c.as_str())),
                None => true,
            });
        }
        let mut fields: Vec<String> = properties.keys().cloned().collect();
        fields.push("_links".into());
        if request.has_param("_embed") {
            fields.push("_embedded".into());
        }
        let mut uniq: Vec<String> = Vec::new();
        for f in fields {
            if !uniq.contains(&f) {
                uniq.push(f);
            }
        }
        let fields = uniq;
        let f = request.get_param("_fields");
        if f.is_null() {
            return fields;
        }
        let mut requested: Vec<String> = wp_parse_list(&f)
            .iter()
            .map(|v| to_php_string(v).trim().to_string())
            .collect();
        if requested.is_empty() {
            return fields;
        }
        if fields.iter().any(|x| x == "id") {
            requested.push("id".into());
        }
        let mut out = Vec::new();
        for field in requested {
            if fields.contains(&field) {
                out.push(field);
                continue;
            }
            let top = field.split('.').next().unwrap_or("").to_string();
            if fields.contains(&top) {
                out.push(field);
            }
        }
        out
    }

    /// `get_endpoint_args_for_item_schema( $method )`.
    fn get_endpoint_args_for_item_schema(&self, ctx: &Ctx, method: &str) -> Map<String, Value> {
        crate::schema::rest_get_endpoint_args_for_schema(&self.get_item_schema(ctx), method)
    }

    /// `prepare_response_for_collection( $response )`.
    fn prepare_response_for_collection(
        &self,
        ctx: &Ctx,
        response: &RestResponse,
    ) -> RfResult<Value> {
        prepare_response_for_collection(ctx, response)
    }

    /// `sanitize_slug( $slug )`.
    fn sanitize_slug(&self, ctx: &Ctx, slug: &str) -> String {
        rf_formatting::sanitize::sanitize_title(ctx, slug, "", "save")
    }
}

/// `WP_REST_Controller::get_collection_params()` (the base implementation).
pub fn base_collection_params<C: RestController + ?Sized>(c: &C, ctx: &Ctx) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("context".into(), c.get_context_param(ctx, json!({})));
    m.insert(
        "page".into(),
        json!({
            "description": tr(ctx, "Current page of the collection."),
            "type": "integer",
            "default": 1,
            "sanitize_callback": "absint",
            "validate_callback": "rest_validate_request_arg",
            "minimum": 1,
        }),
    );
    m.insert(
        "per_page".into(),
        json!({
            "description": tr(ctx, "Maximum number of items to be returned in result set."),
            "type": "integer",
            "default": 10,
            "minimum": 1,
            "maximum": 100,
            "sanitize_callback": "absint",
            "validate_callback": "rest_validate_request_arg",
        }),
    );
    m.insert(
        "search".into(),
        json!({
            "description": tr(ctx, "Limit results to those matching a string."),
            "type": "string",
            "sanitize_callback": "sanitize_text_field",
            "validate_callback": "rest_validate_request_arg",
        }),
    );
    m
}

/// `prepare_response_for_collection( $response )`.
pub fn prepare_response_for_collection(ctx: &Ctx, response: &RestResponse) -> RfResult<Value> {
    let data = response.get_data().clone();
    let server = crate::api::rest_get_server(ctx);
    let links = server.get_compact_response_links(ctx, response)?;
    if links.is_empty() {
        return Ok(data);
    }
    let mut m = match &data {
        Value::Object(_) | Value::Array(_) => to_map(&data),
        Value::Null => Map::new(),
        other => {
            let mut m = Map::new();
            m.insert("0".into(), other.clone());
            m
        }
    };
    m.insert("_links".into(), Value::Object(links));
    Ok(Value::Object(m))
}

/// Add the standard pagination headers and `prev`/`next` links of collection endpoints.
pub fn add_pagination(
    ctx: &Ctx,
    response: &mut RestResponse,
    request: &RestRequest,
    base_route: &str,
    total: u64,
    max_pages: u64,
    page: u64,
) {
    response.header("X-WP-Total", json!(total), true);
    response.header("X-WP-TotalPages", json!(max_pages), true);
    let params = request.get_query_params();
    let base = crate::util::add_query_args(
        &crate::util::to_map(&crate::util::urlencode_deep(&Value::Object(params))),
        &rf_core::links::rest_url(ctx, base_route),
    );
    if page > 1 {
        let prev = page - 1;
        let prev = if prev > max_pages { max_pages } else { prev };
        let link = crate::util::add_query_arg("page", &prev.to_string(), &base);
        response.link_header("prev", &link, &[]);
    }
    if max_pages > page {
        let link = crate::util::add_query_arg("page", &(page + 1).to_string(), &base);
        response.link_header("next", &link, &[]);
    }
}

/// `Err(RfError::Wp(..))` from a `WpError`.
pub fn wp_err<T>(e: WpError) -> RfResult<T> {
    Err(rf_core::RfError::Wp(Box::new(e)))
}

/// `Err` with a new `WP_Error( $code, $message, array( 'status' => $status ) )`.
pub fn rest_error<T>(code: &str, message: String, status: u16) -> RfResult<T> {
    wp_err(WpError::with_data(code, message, json!({"status": status})))
}

/// The `context` param of a request (PHP `! empty( $request['context'] ) ? ... : 'view'`).
pub fn context_of(request: &RestRequest) -> String {
    let c = request.get_param("context");
    if truthy(&c) {
        to_php_string(&c)
    } else {
        "view".into()
    }
}
