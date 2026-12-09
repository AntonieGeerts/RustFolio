//! `WP_REST_Search_Controller` (class-wp-rest-search-controller.php) and the search
//! handlers (rest-api/search/*.php).
//!
//! Handlers implement [`SearchHandler`]. `wp_rest_search_handlers` is applied to the list
//! of handler class names (`["WP_REST_Post_Search_Handler", "WP_REST_Term_Search_Handler",
//! "WP_REST_Post_Format_Search_Handler"]`); names other than the core ones are resolved
//! through [`SearchHandlerRegistry`] (boot registry, keyed by class name).

use crate::api::{
    rest_get_route_for_post, rest_get_route_for_term, rest_is_field_included,
    rest_parse_request_arg,
};
use crate::controller::{
    RestController, SchemaCache, base_collection_params, context_of, rest_error, wp_err,
};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{READABLE, RestEndpoint, RouteArgs, SchemaCallback, args_from_value};
use crate::util::{tr, tr_x};
use indexmap::IndexMap;
use rf_core::hooks::{add_filter, apply_filters, has_filter, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use std::rc::Rc;
use std::sync::Arc;

/// `WP_REST_Search_Controller::PROP_*` / `TYPE_ANY`.
pub const PROP_ID: &str = "id";
pub const PROP_TITLE: &str = "title";
pub const PROP_URL: &str = "url";
pub const PROP_TYPE: &str = "type";
pub const PROP_SUBTYPE: &str = "subtype";
pub const TYPE_ANY: &str = "any";

/// `WP_REST_Search_Handler`.
pub trait SearchHandler {
    /// `get_type()`.
    fn get_type(&self) -> String;
    /// `get_subtypes()`.
    fn get_subtypes(&self) -> Vec<String>;
    /// `search_items( $request )` → `(ids, total)`.
    fn search_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<(Vec<Value>, i64)>;
    /// `prepare_item( $id, $fields )`.
    fn prepare_item(
        &self,
        ctx: &Ctx,
        id: &Value,
        fields: &[String],
    ) -> RfResult<Map<String, Value>>;
    /// `prepare_item_links( $id )`.
    fn prepare_item_links(&self, ctx: &Ctx, id: &Value) -> RfResult<Map<String, Value>>;
}

/// Factory of an extra search handler.
pub type SearchHandlerFactory = Arc<dyn Fn(&Ctx) -> Rc<dyn SearchHandler> + Send + Sync>;

/// Boot registry of extra search handlers, by class name (to be referenced from a
/// `wp_rest_search_handlers` filter).
#[derive(Default)]
pub struct SearchHandlerRegistry {
    pub handlers: IndexMap<String, SearchHandlerFactory>,
}

/// The `wp_rest_search_handlers` list of `create_initial_rest_routes()`.
pub fn wp_rest_search_handlers(ctx: &Ctx) -> Vec<Rc<dyn SearchHandler>> {
    let names = json!([
        "WP_REST_Post_Search_Handler",
        "WP_REST_Term_Search_Handler",
        "WP_REST_Post_Format_Search_Handler"
    ]);
    let names = apply_filters(ctx, "wp_rest_search_handlers", names, &[]);
    let mut out: Vec<Rc<dyn SearchHandler>> = Vec::new();
    for n in crate::util::array_values(&names) {
        let name = to_php_string(&n);
        match name.as_str() {
            "WP_REST_Post_Search_Handler" => out.push(Rc::new(PostSearchHandler::new(ctx))),
            "WP_REST_Term_Search_Handler" => out.push(Rc::new(TermSearchHandler::new(ctx))),
            "WP_REST_Post_Format_Search_Handler" => out.push(Rc::new(PostFormatSearchHandler)),
            other => match ctx
                .reg::<SearchHandlerRegistry>()
                .and_then(|r| r.handlers.get(other).cloned())
            {
                Some(f) => out.push(f(ctx)),
                None => tracing::warn!(
                    "REST search handlers must extend the WP_REST_Search_Handler class: {other}"
                ),
            },
        }
    }
    out
}

/// `WP_REST_Search_Controller`.
pub struct SearchController {
    handlers: IndexMap<String, Rc<dyn SearchHandler>>,
    schema: SchemaCache,
}

impl SearchController {
    /// `__construct( $search_handlers )`.
    pub fn new(handlers: Vec<Rc<dyn SearchHandler>>) -> SearchController {
        let mut m = IndexMap::new();
        for h in handlers {
            m.insert(h.get_type(), h);
        }
        SearchController {
            handlers: m,
            schema: SchemaCache::default(),
        }
    }

    fn types_and_subtypes(&self) -> (Vec<String>, Vec<String>) {
        let mut types: Vec<String> = Vec::new();
        let mut subtypes: Vec<String> = Vec::new();
        for h in self.handlers.values() {
            let t = h.get_type();
            if !types.contains(&t) {
                types.push(t);
            }
            for s in h.get_subtypes() {
                if !subtypes.contains(&s) {
                    subtypes.push(s);
                }
            }
        }
        (types, subtypes)
    }
}

impl RestController for SearchController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "search".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        let (types, subtypes) = self.types_and_subtypes();
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "search-result",
            "type": "object",
            "properties": {
                "id": {"description": t("Unique identifier for the object."), "type": ["integer", "string"], "context": ["view", "embed"], "readonly": true},
                "title": {"description": t("The title for the object."), "type": "string", "context": ["view", "embed"], "readonly": true},
                "url": {"description": t("URL to the object."), "type": "string", "format": "uri", "context": ["view", "embed"], "readonly": true},
                "type": {"description": t("Object type."), "type": "string", "enum": types, "context": ["view", "embed"], "readonly": true},
                "subtype": {"description": t("Object subtype."), "type": "string", "enum": subtypes, "context": ["view", "embed"], "readonly": true}
            }
        })
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let (types, subtypes) = self.types_and_subtypes();
        let mut q = base_collection_params(self, ctx);
        if let Some(Value::Object(c)) = q.get_mut("context") {
            c.insert("default".into(), json!("view"));
        }
        let mut sub_enum: Vec<String> = subtypes.clone();
        sub_enum.push(TYPE_ANY.into());
        q.insert(
            PROP_TYPE.into(),
            json!({"default": types.first().cloned().map(Value::String).unwrap_or(Value::Null), "description": tr(ctx, "Limit results to items of an object type."), "type": "string", "enum": types}),
        );
        q.insert(
            PROP_SUBTYPE.into(),
            json!({"default": TYPE_ANY, "description": tr(ctx, "Limit results to items of one or more object subtypes."), "type": "array",
                   "items": {"enum": sub_enum, "type": "string"}, "sanitize_callback": "WP_REST_Search_Controller::sanitize_subtypes"}),
        );
        q.insert("exclude".into(), json!({"description": tr(ctx, "Ensure result set excludes specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        q.insert("include".into(), json!({"description": tr(ctx, "Limit result set to specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        q
    }
}

impl SearchController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema_cb = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as SchemaCallback
        };
        let me = self.clone();
        let resolver = move |name: &str| -> Option<crate::server::ArgCallback> {
            let c = me.clone();
            match name {
                "WP_REST_Search_Controller::sanitize_subtypes" => {
                    Some(Rc::new(move |ctx, v, r, p| {
                        c.sanitize_subtypes(ctx, v, r, p)
                    }))
                }
                _ => None,
            }
        };
        let c1 = self.clone();
        let ep = RestEndpoint::new(READABLE)
            .callback(move |ctx, r| c1.get_items(ctx, r))
            .public()
            .args(args_from_value(
                &Value::Object(self.get_collection_params(ctx)),
                Some(&resolver),
            ));
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            "/search",
            RouteArgs::new(vec![ep]).schema_rc(schema_cb),
            false,
        );
    }

    /// `get_search_handler( $request )`.
    pub fn get_search_handler(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<Rc<dyn SearchHandler>> {
        let ty = request.get_param(PROP_TYPE);
        match &ty {
            Value::String(s) if !s.is_empty() && s != "0" => {
                if let Some(h) = self.handlers.get(s) {
                    return Ok(h.clone());
                }
            }
            _ => {}
        }
        rest_error(
            "rest_search_invalid_type",
            tr(ctx, "Invalid type parameter."),
            400,
        )
    }

    /// `sanitize_subtypes( $subtypes, $request, $parameter )`.
    pub fn sanitize_subtypes(
        &self,
        ctx: &Ctx,
        subtypes: &Value,
        request: &RestRequest,
        param: &str,
    ) -> RfResult<Value> {
        let list = json!(crate::util::wp_parse_slug_list(ctx, subtypes));
        let list = match rest_parse_request_arg(ctx, &list, request, param) {
            Ok(v) => v,
            Err(e) => return wp_err(e),
        };
        let items: Vec<String> = crate::util::array_values(&list)
            .iter()
            .map(to_php_string)
            .collect();
        if items.iter().any(|s| s == TYPE_ANY) {
            return Ok(json!([TYPE_ANY]));
        }
        let handler = self.get_search_handler(ctx, request)?;
        let allowed = handler.get_subtypes();
        // `array_intersect()` keeps the original keys.
        let mut out = Map::new();
        for (i, s) in items.iter().enumerate() {
            if allowed.contains(s) {
                out.insert(i.to_string(), json!(s));
            }
        }
        let is_list = out.keys().enumerate().all(|(i, k)| *k == i.to_string());
        Ok(if is_list {
            Value::Array(out.into_iter().map(|(_, v)| v).collect())
        } else {
            Value::Object(out)
        })
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let handler = self.get_search_handler(ctx, request)?;
        let (ids, total) = handler.search_items(ctx, request)?;
        let is_head = request.is_method("HEAD");
        let mut results = Vec::new();
        if !is_head {
            for id in &ids {
                let r = self.prepare_item_for_response(ctx, id, request)?;
                results.push(self.prepare_response_for_collection(ctx, &r)?);
            }
        }
        let page = crate::util::int(&request.get_param("page"));
        let per_page = crate::util::int(&request.get_param("per_page")).max(1);
        let max_pages = (total as f64 / per_page as f64).ceil() as i64;
        if page > max_pages && total > 0 {
            return rest_error(
                "rest_search_invalid_page_number",
                tr(
                    ctx,
                    "The page number requested is larger than the number of pages available.",
                ),
                400,
            );
        }
        let mut response = if is_head {
            RestResponse::new(json!([]))
        } else {
            RestResponse::new(Value::Array(results))
        };
        response.header("X-WP-Total", json!(total), true);
        response.header("X-WP-TotalPages", json!(max_pages), true);
        let base = crate::util::add_query_args(
            &crate::util::to_map(&crate::util::urlencode_deep(&Value::Object(
                request.get_query_params(),
            ))),
            &rf_core::links::rest_url(ctx, "wp/v2/search"),
        );
        if page > 1 {
            response.link_header(
                "prev",
                &crate::util::add_query_arg("page", &(page - 1).to_string(), &base),
                &[],
            );
        }
        if page < max_pages {
            response.link_header(
                "next",
                &crate::util::add_query_arg("page", &(page + 1).to_string(), &base),
                &[],
            );
        }
        Ok(response)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        id: &Value,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let Ok(handler) = self.get_search_handler(ctx, request) else {
            return Ok(RestResponse::new(Value::Null));
        };
        let fields = self.get_fields_for_response(ctx, request);
        let data = handler.prepare_item(ctx, id, &fields)?;
        let data = self.add_additional_fields_to_object(
            ctx,
            if data.is_empty() {
                json!([])
            } else {
                Value::Object(data)
            },
            request,
        )?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if rest_is_field_included("_links", &fields) || rest_is_field_included("_embedded", &fields)
        {
            let mut links = handler.prepare_item_links(ctx, id)?;
            links.insert(
                "collection".into(),
                json!({"href": rf_core::links::rest_url(ctx, "wp/v2/search")}),
            );
            response.add_links(&links);
        }
        Ok(response)
    }
}

fn has(fields: &[String], f: &str) -> bool {
    fields.iter().any(|x| x == f)
}

fn subtype_list(request: &RestRequest) -> Vec<String> {
    crate::util::array_values(&request.get_param(PROP_SUBTYPE))
        .iter()
        .map(to_php_string)
        .collect()
}

/// `WP_REST_Post_Search_Handler`.
pub struct PostSearchHandler {
    subtypes: Vec<String>,
}

impl PostSearchHandler {
    /// `__construct()`.
    pub fn new(ctx: &Ctx) -> PostSearchHandler {
        let subtypes = rf_models::post_types::get_post_types(
            ctx,
            &json!({"public": true, "show_in_rest": true}),
            "and",
        )
        .into_iter()
        .filter(|t| t != "attachment")
        .collect();
        PostSearchHandler { subtypes }
    }
}

impl SearchHandler for PostSearchHandler {
    fn get_type(&self) -> String {
        "post".into()
    }
    fn get_subtypes(&self) -> Vec<String> {
        self.subtypes.clone()
    }
    fn search_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<(Vec<Value>, i64)> {
        let mut types = subtype_list(request);
        if types.iter().any(|t| t == TYPE_ANY) {
            types = self.subtypes.clone();
        }
        let mut args = Map::new();
        args.insert("post_type".into(), json!(types));
        args.insert("post_status".into(), json!("publish"));
        args.insert(
            "paged".into(),
            json!(crate::util::int(&request.get_param("page"))),
        );
        args.insert(
            "posts_per_page".into(),
            json!(crate::util::int(&request.get_param("per_page"))),
        );
        args.insert("ignore_sticky_posts".into(), json!(true));
        if truthy(&request.get_param("search")) {
            args.insert("s".into(), request.get_param("search"));
        }
        if truthy(&request.get_param("exclude")) {
            args.insert("post__not_in".into(), request.get_param("exclude"));
        }
        if truthy(&request.get_param("include")) {
            args.insert("post__in".into(), request.get_param("include"));
        }
        if has_filter(ctx, "rest_post_search_query") {
            args = crate::util::to_map(&apply_filters(
                ctx,
                "rest_post_search_query",
                Value::Object(args),
                &[request.summary_value()],
            ));
        }
        let r = super::posts_query::query(ctx, &args)?;
        Ok((
            r.ids.iter().map(|i| json!(i)).collect(),
            r.found_posts as i64,
        ))
    }
    fn prepare_item(
        &self,
        ctx: &Ctx,
        id: &Value,
        fields: &[String],
    ) -> RfResult<Map<String, Value>> {
        let post = rf_models::posts::get_post(ctx, crate::util::absint(id))?.unwrap_or_default();
        let mut data = Map::new();
        if has(fields, PROP_ID) {
            data.insert(PROP_ID.into(), json!(post.id));
        }
        if has(fields, PROP_TITLE) {
            let title = if rf_models::post_types::post_type_supports(ctx, &post.post_type, "title")
            {
                for tag in ["protected_title_format", "private_title_format"] {
                    add_filter(
                        ctx,
                        tag,
                        "WP_REST_Post_Search_Handler::protected_title_format",
                        10,
                        |_, _, _| json!("%s"),
                    );
                }
                let t = crate::bridges::get_the_title(ctx, &post);
                for tag in ["protected_title_format", "private_title_format"] {
                    remove_filter(
                        ctx,
                        tag,
                        "WP_REST_Post_Search_Handler::protected_title_format",
                        Some(10),
                    );
                }
                t
            } else {
                String::new()
            };
            data.insert(PROP_TITLE.into(), json!(title));
        }
        if has(fields, PROP_URL) {
            data.insert(
                PROP_URL.into(),
                json!(rf_models::posts::get_permalink(ctx, &post)?),
            );
        }
        if has(fields, PROP_TYPE) {
            data.insert(PROP_TYPE.into(), json!("post"));
        }
        if has(fields, PROP_SUBTYPE) {
            data.insert(PROP_SUBTYPE.into(), json!(post.post_type));
        }
        Ok(data)
    }
    fn prepare_item_links(&self, ctx: &Ctx, id: &Value) -> RfResult<Map<String, Value>> {
        let post = rf_models::posts::get_post(ctx, crate::util::absint(id))?.unwrap_or_default();
        let mut links = Map::new();
        let route = rest_get_route_for_post(ctx, post.id);
        if !route.is_empty() {
            links.insert(
                "self".into(),
                json!({"href": rf_core::links::rest_url(ctx, &route), "embeddable": true}),
            );
        }
        links.insert("about".into(), json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/types/{}", post.post_type))}));
        Ok(links)
    }
}

/// `WP_REST_Term_Search_Handler`.
pub struct TermSearchHandler {
    subtypes: Vec<String>,
}

impl TermSearchHandler {
    /// `__construct()`.
    pub fn new(ctx: &Ctx) -> TermSearchHandler {
        TermSearchHandler {
            subtypes: rf_models::taxonomies::get_taxonomies(
                ctx,
                &json!({"public": true, "show_in_rest": true}),
                "and",
            ),
        }
    }
}

impl SearchHandler for TermSearchHandler {
    fn get_type(&self) -> String {
        "term".into()
    }
    fn get_subtypes(&self) -> Vec<String> {
        self.subtypes.clone()
    }
    fn search_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<(Vec<Value>, i64)> {
        let mut taxes = subtype_list(request);
        if taxes.iter().any(|t| t == TYPE_ANY) {
            taxes = self.subtypes.clone();
        }
        let page = crate::util::int(&request.get_param("page"));
        let per_page = crate::util::int(&request.get_param("per_page"));
        let mut args = Map::new();
        args.insert("taxonomy".into(), json!(taxes));
        args.insert("hide_empty".into(), json!(false));
        args.insert("offset".into(), json!((page - 1) * per_page));
        args.insert("number".into(), json!(per_page));
        for (p, k) in [
            ("search", "search"),
            ("exclude", "exclude"),
            ("include", "include"),
        ] {
            if truthy(&request.get_param(p)) {
                args.insert(k.into(), request.get_param(p));
            }
        }
        if has_filter(ctx, "rest_term_search_query") {
            args = crate::util::to_map(&apply_filters(
                ctx,
                "rest_term_search_query",
                Value::Object(args),
                &[request.summary_value()],
            ));
        }
        if !args.get("taxonomy").is_some_and(truthy) {
            return Ok((vec![], 0));
        }
        let found = rf_models::terms::get_terms(ctx, &Value::Object(args.clone()))?;
        let ids: Vec<Value> = match found {
            Ok(rf_models::terms::TermsResult::Terms(t)) => {
                t.iter().map(|t| json!(t.term_id)).collect()
            }
            Ok(rf_models::terms::TermsResult::Ids(i)) => i.iter().map(|i| json!(i)).collect(),
            _ => vec![],
        };
        args.shift_remove("offset");
        args.shift_remove("number");
        let total = rf_models::terms::wp_count_terms(ctx, &Value::Object(args))?.unwrap_or(0);
        Ok((ids, total as i64))
    }
    fn prepare_item(
        &self,
        ctx: &Ctx,
        id: &Value,
        fields: &[String],
    ) -> RfResult<Map<String, Value>> {
        let term =
            rf_models::terms::get_term(ctx, crate::util::absint(id), "")?.unwrap_or_default();
        let mut data = Map::new();
        if has(fields, PROP_ID) {
            data.insert(PROP_ID.into(), json!(crate::util::int(id)));
        }
        if has(fields, PROP_TITLE) {
            data.insert(PROP_TITLE.into(), json!(term.name));
        }
        if has(fields, PROP_URL) {
            data.insert(
                PROP_URL.into(),
                json!(crate::bridges::get_term_link(ctx, &term)),
            );
        }
        if has(fields, PROP_TYPE) {
            data.insert(PROP_TYPE.into(), json!(term.taxonomy));
        }
        Ok(data)
    }
    fn prepare_item_links(&self, ctx: &Ctx, id: &Value) -> RfResult<Map<String, Value>> {
        let term =
            rf_models::terms::get_term(ctx, crate::util::absint(id), "")?.unwrap_or_default();
        let mut links = Map::new();
        let route = rest_get_route_for_term(ctx, term.term_id);
        if !route.is_empty() {
            links.insert(
                "self".into(),
                json!({"href": rf_core::links::rest_url(ctx, &route), "embeddable": true}),
            );
        }
        links.insert("about".into(), json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/taxonomies/{}", term.taxonomy))}));
        Ok(links)
    }
}

/// `WP_REST_Post_Format_Search_Handler`.
pub struct PostFormatSearchHandler;

fn post_format_string(ctx: &Ctx, slug: &str) -> String {
    let s = rf_models::posts::formats::get_post_format_string(slug);
    if s.is_empty() {
        String::new()
    } else {
        tr_x(ctx, s, "Post format")
    }
}

/// `get_post_format_link( $format )`: `None` = `false`.
pub fn get_post_format_link(ctx: &Ctx, format: &str) -> RfResult<Option<String>> {
    let term = rf_models::terms::get_term_by(
        ctx,
        "slug",
        &json!(format!("post-format-{format}")),
        "post_format",
    )?;
    Ok(term.map(|t| crate::bridges::get_term_link(ctx, &t)))
}

impl SearchHandler for PostFormatSearchHandler {
    fn get_type(&self) -> String {
        "post-format".into()
    }
    fn get_subtypes(&self) -> Vec<String> {
        vec![]
    }
    fn search_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<(Vec<Value>, i64)> {
        let mut args = Map::new();
        if truthy(&request.get_param("search")) {
            args.insert("search".into(), request.get_param("search"));
        }
        if has_filter(ctx, "rest_post_format_search_query") {
            args = crate::util::to_map(&apply_filters(
                ctx,
                "rest_post_format_search_query",
                Value::Object(args),
                &[request.summary_value()],
            ));
        }
        let search = args
            .get("search")
            .filter(|v| truthy(v))
            .map(to_php_string)
            .map(|s| s.to_lowercase());
        let mut found: Vec<Value> = Vec::new();
        for slug in rf_models::posts::formats::get_post_format_slugs() {
            if let Some(s) = &search {
                let fs = post_format_string(ctx, slug).to_lowercase();
                if !slug.to_lowercase().contains(s.as_str()) && !fs.contains(s.as_str()) {
                    continue;
                }
            }
            if get_post_format_link(ctx, slug)?.is_some_and(|l| !l.is_empty()) {
                found.push(json!(slug));
            }
        }
        let page = crate::util::int(&request.get_param("page"));
        let per_page = crate::util::int(&request.get_param("per_page"));
        let start = ((page - 1) * per_page).max(0) as usize;
        let total = found.len() as i64;
        let slice: Vec<Value> = found
            .into_iter()
            .skip(start)
            .take(per_page.max(0) as usize)
            .collect();
        Ok((slice, total))
    }
    fn prepare_item(
        &self,
        ctx: &Ctx,
        id: &Value,
        fields: &[String],
    ) -> RfResult<Map<String, Value>> {
        let slug = to_php_string(id);
        let mut data = Map::new();
        if has(fields, PROP_ID) {
            data.insert(PROP_ID.into(), id.clone());
        }
        if has(fields, PROP_TITLE) {
            data.insert(PROP_TITLE.into(), json!(post_format_string(ctx, &slug)));
        }
        if has(fields, PROP_URL) {
            data.insert(
                PROP_URL.into(),
                get_post_format_link(ctx, &slug)?
                    .map(Value::String)
                    .unwrap_or(json!(false)),
            );
        }
        if has(fields, PROP_TYPE) {
            data.insert(PROP_TYPE.into(), json!("post-format"));
        }
        Ok(data)
    }
    fn prepare_item_links(&self, _ctx: &Ctx, _id: &Value) -> RfResult<Map<String, Value>> {
        Ok(Map::new())
    }
}
