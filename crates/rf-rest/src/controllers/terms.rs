//! `WP_REST_Terms_Controller` (class-wp-rest-terms-controller.php).

use crate::api::{
    rest_authorization_required_code, rest_get_route_for_post_type_items,
    rest_get_route_for_taxonomy_items, rest_get_route_for_term, rest_is_field_included,
};
use crate::controller::{
    RestController, SchemaCache, add_pagination, base_collection_params, context_of, rest_error,
    wp_err,
};
use crate::fields::MetaFields;
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{
    CREATABLE, DELETABLE, EDITABLE, READABLE, RestArg, RestEndpoint, RouteArgs, SchemaCallback,
    args_from_value,
};
use crate::util::{term_hook_value, tr};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::Term;
use rf_models::capabilities::current_user_can;
use rf_models::terms::TermsResult;
use std::rc::Rc;

/// `WP_REST_Terms_Controller`.
pub struct TermsController {
    /// `$this->taxonomy`.
    pub taxonomy: String,
    namespace: String,
    rest_base: String,
    /// `$this->meta`.
    pub meta: MetaFields,
    allow_batch: Value,
    schema: SchemaCache,
}

impl RestController for TermsController {
    fn namespace(&self) -> String {
        self.namespace.clone()
    }
    fn rest_base(&self) -> String {
        self.rest_base.clone()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        let mut schema = json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": if self.taxonomy == "post_tag" { "tag" } else { self.taxonomy.as_str() },
            "type": "object",
            "properties": {
                "id": {"description": t("Unique identifier for the term."), "type": "integer", "context": ["view", "embed", "edit"], "readonly": true},
                "count": {"description": t("Number of published posts for the term."), "type": "integer", "context": ["view", "edit"], "readonly": true},
                "description": {"description": t("HTML description of the term."), "type": "string", "context": ["view", "edit"]},
                "link": {"description": t("URL of the term."), "type": "string", "format": "uri", "context": ["view", "embed", "edit"], "readonly": true},
                "name": {"description": t("HTML title for the term."), "type": "string", "context": ["view", "embed", "edit"], "arg_options": {"sanitize_callback": "sanitize_text_field"}, "required": true},
                "slug": {"description": t("An alphanumeric identifier for the term unique to its type."), "type": "string", "context": ["view", "embed", "edit"], "arg_options": {"sanitize_callback": "WP_REST_Terms_Controller::sanitize_slug"}},
                "taxonomy": {"description": t("Type attribution for the term."), "type": "string", "enum": [self.taxonomy], "context": ["view", "embed", "edit"], "readonly": true}
            }
        });
        let props = schema["properties"].as_object_mut().expect("properties");
        if rf_models::taxonomies::get_taxonomy(ctx, &self.taxonomy).is_some_and(|t| t.hierarchical)
        {
            props.insert("parent".into(), json!({"description": t("The parent term ID."), "type": "integer", "context": ["view", "edit"]}));
        }
        props.insert("meta".into(), self.meta.get_field_schema(ctx));
        schema
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut q = base_collection_params(self, ctx);
        let hierarchical = rf_models::taxonomies::get_taxonomy(ctx, &self.taxonomy)
            .is_some_and(|t| t.hierarchical);
        if let Some(Value::Object(c)) = q.get_mut("context") {
            c.insert("default".into(), json!("view"));
        }
        q.insert("exclude".into(), json!({"description": tr(ctx, "Ensure result set excludes specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        q.insert("include".into(), json!({"description": tr(ctx, "Limit result set to specific IDs."), "type": "array", "items": {"type": "integer"}, "default": []}));
        if !hierarchical {
            q.insert("offset".into(), json!({"description": tr(ctx, "Offset the result set by a specific number of items."), "type": "integer"}));
        }
        q.insert("order".into(), json!({"description": tr(ctx, "Order sort attribute ascending or descending."), "type": "string", "default": "asc", "enum": ["asc", "desc"]}));
        q.insert(
            "orderby".into(),
            json!({"description": tr(ctx, "Sort collection by term attribute."), "type": "string", "default": "name", "enum": ["id", "include", "name", "slug", "include_slugs", "term_group", "description", "count"]}),
        );
        q.insert("hide_empty".into(), json!({"description": tr(ctx, "Whether to hide terms not assigned to any posts."), "type": "boolean", "default": false}));
        if hierarchical {
            q.insert("parent".into(), json!({"description": tr(ctx, "Limit result set to terms assigned to a specific parent."), "type": "integer"}));
        }
        q.insert("post".into(), json!({"description": tr(ctx, "Limit result set to terms assigned to a specific post."), "type": "integer", "default": null}));
        q.insert("slug".into(), json!({"description": tr(ctx, "Limit result set to terms with one or more specific slugs."), "type": "array", "items": {"type": "string"}}));
        let tag = format!("rest_{}_collection_params", self.taxonomy);
        if has_filter(ctx, &tag) {
            let tax = rf_models::taxonomies::get_taxonomy(ctx, &self.taxonomy)
                .map(|t| rf_models::taxonomies::taxonomy_to_value(&t))
                .unwrap_or(Value::Null);
            return crate::util::to_map(&apply_filters(ctx, &tag, Value::Object(q), &[tax]));
        }
        q
    }
}

fn is_error_value(v: &Value) -> Option<WpError> {
    rf_models::terms::wp_error_from_value(v)
}

impl TermsController {
    /// `__construct( $taxonomy )`.
    pub fn new(ctx: &Ctx, taxonomy: &str) -> TermsController {
        let tax = rf_models::taxonomies::get_taxonomy(ctx, taxonomy);
        let rest_base = tax
            .as_ref()
            .map(|t| super::posts::tax_base(t))
            .unwrap_or_else(|| taxonomy.to_string());
        let namespace = tax
            .as_ref()
            .map(|t| t.rest_namespace.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "wp/v2".into());
        TermsController {
            taxonomy: taxonomy.to_string(),
            namespace,
            rest_base,
            meta: MetaFields::term(taxonomy),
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
                "WP_REST_Terms_Controller::sanitize_slug" => {
                    Rc::new(move |ctx, v, _, _| Ok(json!(c.sanitize_slug(ctx, &to_php_string(v)))))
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
        let ra = RouteArgs::new(eps)
            .schema_rc(schema_cb.clone())
            .allow_batch(self.allow_batch.clone());
        crate::api::register_rest_route(
            ctx,
            &self.namespace,
            &format!("/{}", self.rest_base),
            ra,
            false,
        );

        let mut get_args = Map::new();
        get_args.insert(
            "context".into(),
            self.get_context_param(ctx, json!({"default": "view"})),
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
                .args_value(json!({"force": {"type": "boolean", "default": false, "description": tr(ctx, "Required to be true, as terms do not support trashing.")}})),
        ];
        let mut ra = RouteArgs::new(eps)
            .schema_rc(schema_cb)
            .allow_batch(self.allow_batch.clone());
        ra.args = args_from_value(
            &json!({"id": {"description": tr(ctx, "Unique identifier for the term."), "type": "integer"}}),
            None,
        );
        crate::api::register_rest_route(
            ctx,
            &self.namespace,
            &format!("/{}/(?P<id>[\\d]+)", self.rest_base),
            ra,
            false,
        );
    }

    /// `check_read_terms_permission_for_post( $post, $request )`.
    pub fn check_read_terms_permission_for_post(
        &self,
        ctx: &Ctx,
        post: &rf_models::Post,
    ) -> RfResult<bool> {
        if !rf_models::taxonomies::is_object_in_taxonomy(ctx, &post.post_type, &self.taxonomy) {
            return Ok(false);
        }
        if rf_models::posts::is_post_publicly_viewable(ctx, post.id)? {
            return Ok(true);
        }
        Ok(current_user_can(ctx, "read_post", &[json!(post.id)]))
    }

    fn cap(&self, ctx: &Ctx, key: &str) -> String {
        rf_models::taxonomies::get_taxonomy(ctx, &self.taxonomy)
            .and_then(|t| t.cap.get(key).cloned())
            .unwrap_or_default()
    }

    /// `check_is_taxonomy_allowed( $taxonomy )`.
    pub fn check_is_taxonomy_allowed(&self, ctx: &Ctx, taxonomy: &str) -> bool {
        rf_models::taxonomies::get_taxonomy(ctx, taxonomy).is_some_and(|t| t.show_in_rest)
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if rf_models::taxonomies::get_taxonomy(ctx, &self.taxonomy).is_none()
            || !self.check_is_taxonomy_allowed(ctx, &self.taxonomy)
        {
            return Ok(false);
        }
        if request.param_str("context") == "edit"
            && !current_user_can(ctx, &self.cap(ctx, "edit_terms"), &[])
        {
            return rest_error(
                "rest_forbidden_context",
                tr(
                    ctx,
                    "Sorry, you are not allowed to edit terms in this taxonomy.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        let post = request.get_param("post");
        if truthy(&post) {
            let Some(p) = rf_models::posts::get_post(ctx, crate::util::absint(&post))? else {
                return rest_error("rest_post_invalid_id", tr(ctx, "Invalid post ID."), 400);
            };
            if !self.check_read_terms_permission_for_post(ctx, &p)? {
                return rest_error(
                    "rest_forbidden_context",
                    tr(
                        ctx,
                        "Sorry, you are not allowed to view terms for this post.",
                    ),
                    rest_authorization_required_code(ctx),
                );
            }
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
            ("orderby", "orderby"),
            ("post", "post"),
            ("hide_empty", "hide_empty"),
            ("per_page", "number"),
            ("search", "search"),
            ("slug", "slug"),
        ];
        let mut args = Map::new();
        args.insert("taxonomy".into(), json!(self.taxonomy));
        for (api, wp) in mappings {
            if registered.contains_key(api) && request.isset(api) {
                args.insert(wp.into(), request.get_param(api));
            }
        }
        if args.contains_key("orderby")
            && request.isset("orderby")
            && request.param_str("orderby") == "include_slugs"
        {
            args.insert("orderby".into(), json!("slug__in"));
        }
        if registered.contains_key("offset") && truthy(&request.get_param("offset")) {
            args.insert("offset".into(), request.get_param("offset"));
        } else {
            let page = crate::util::int(&request.get_param("page"));
            let number = args.get("number").map(crate::util::int).unwrap_or(0);
            args.insert("offset".into(), json!((page - 1) * number));
        }
        let tax = rf_models::taxonomies::get_taxonomy(ctx, &self.taxonomy);
        if tax.as_ref().is_some_and(|t| t.hierarchical)
            && registered.contains_key("parent")
            && request.isset("parent")
        {
            let p = request.get_param("parent");
            if p == json!(0) {
                args.insert("parent".into(), json!(0));
            } else if truthy(&p) {
                args.insert("parent".into(), p);
            }
        }
        if !args.get("post").is_some_and(truthy)
            && let Some(Value::Object(targs)) = tax.as_ref().and_then(|t| t.props.get("args"))
        {
            for (k, v) in targs {
                args.insert(k.clone(), v.clone());
            }
        }
        let is_head = request.is_method("HEAD");
        if is_head {
            args.insert("fields".into(), json!("ids"));
            args.insert("update_term_meta_cache".into(), json!(false));
        }
        let tag = format!("rest_{}_query", self.taxonomy);
        let mut argsv = Value::Object(args);
        if has_filter(ctx, &tag) {
            argsv = apply_filters(ctx, &tag, argsv, &[request.summary_value()]);
        }
        let mut args = crate::util::to_map(&argsv);
        let post = args.get("post").cloned().unwrap_or(Value::Null);
        let result = if truthy(&post) {
            let pid = crate::util::absint(&post);
            let r = rf_models::terms::wp_get_object_terms(
                ctx,
                &[pid],
                &[self.taxonomy.as_str()],
                &Value::Object(args.clone()),
            )?;
            args.insert("object_ids".into(), post.clone());
            r
        } else {
            rf_models::terms::get_terms(ctx, &Value::Object(args.clone()))?
        };
        let mut count_args = args.clone();
        count_args.shift_remove("number");
        count_args.shift_remove("offset");
        let total = rf_models::terms::wp_count_terms(ctx, &Value::Object(count_args))?.unwrap_or(0);
        let mut response = if is_head {
            RestResponse::new(json!([]))
        } else {
            let mut out = Vec::new();
            if let Ok(TermsResult::Terms(terms)) = result {
                for term in terms {
                    if request.param_str("context") == "edit"
                        && !current_user_can(ctx, "edit_term", &[json!(term.term_id)])
                    {
                        continue;
                    }
                    let r = self.prepare_item_for_response(ctx, &term, request)?;
                    out.push(self.prepare_response_for_collection(ctx, &r)?);
                }
            }
            RestResponse::new(Value::Array(out))
        };
        let per_page = args.get("number").map(crate::util::int).unwrap_or(0).max(1);
        let offset = args.get("offset").map(crate::util::int).unwrap_or(0);
        let page = ((offset as f64 / per_page as f64) + 1.0).ceil() as u64;
        let max_pages = (total as f64 / per_page as f64).ceil() as u64;
        add_pagination(
            ctx,
            &mut response,
            request,
            &rest_get_route_for_taxonomy_items(ctx, &self.taxonomy),
            total,
            max_pages,
            page,
        );
        Ok(response)
    }

    /// `get_term( $id )`.
    pub fn get_term(&self, ctx: &Ctx, id: &Value) -> RfResult<Term> {
        let err = || rest_error("rest_term_invalid", tr(ctx, "Term does not exist."), 404);
        if !self.check_is_taxonomy_allowed(ctx, &self.taxonomy) {
            return err();
        }
        let id = crate::util::int(id);
        if id <= 0 {
            return err();
        }
        match rf_models::terms::get_term(ctx, id as u64, &self.taxonomy)? {
            Some(t) if t.taxonomy == self.taxonomy => Ok(t),
            _ => err(),
        }
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let term = self.get_term(ctx, &request.get_param("id"))?;
        if request.param_str("context") == "edit"
            && !current_user_can(ctx, "edit_term", &[json!(term.term_id)])
        {
            return rest_error(
                "rest_forbidden_context",
                tr(ctx, "Sorry, you are not allowed to edit this term."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let term = self.get_term(ctx, &request.get_param("id"))?;
        self.prepare_item_for_response(ctx, &term, request)
    }

    /// `create_item_permissions_check( $request )`.
    pub fn create_item_permissions_check(
        &self,
        ctx: &Ctx,
        _request: &RestRequest,
    ) -> RfResult<bool> {
        if !self.check_is_taxonomy_allowed(ctx, &self.taxonomy) {
            return Ok(false);
        }
        let hier = rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &self.taxonomy);
        if (hier && !current_user_can(ctx, &self.cap(ctx, "edit_terms"), &[]))
            || (!hier && !current_user_can(ctx, &self.cap(ctx, "assign_terms"), &[]))
        {
            return rest_error(
                "rest_cannot_create",
                tr(
                    ctx,
                    "Sorry, you are not allowed to create terms in this taxonomy.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    fn check_parent(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<()> {
        if request.isset("parent") {
            if !rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &self.taxonomy) {
                return rest_error(
                    "rest_taxonomy_not_hierarchical",
                    tr(ctx, "Cannot set parent term, taxonomy is not hierarchical."),
                    400,
                );
            }
            let pid = crate::util::int(&request.get_param("parent"));
            let parent = if pid > 0 {
                rf_models::terms::get_term(ctx, pid as u64, &self.taxonomy)?
            } else {
                None
            };
            if parent.is_none() {
                return rest_error(
                    "rest_term_invalid",
                    tr(ctx, "Parent term does not exist."),
                    400,
                );
            }
        }
        Ok(())
    }

    fn slash_args(prepared: &Map<String, Value>) -> Value {
        let mut out = Map::new();
        for (k, v) in prepared {
            let v = match v {
                Value::String(s) => json!(rf_formatting::escape::wp_slash(s)),
                other => other.clone(),
            };
            out.insert(k.clone(), v);
        }
        Value::Object(out)
    }

    fn after_save(
        &self,
        ctx: &Ctx,
        term: &Term,
        request: &RestRequest,
        creating: bool,
    ) -> RfResult<()> {
        do_action(
            ctx,
            &format!("rest_insert_{}", self.taxonomy),
            &[
                term_hook_value(term),
                request.summary_value(),
                json!(creating),
            ],
        );
        let schema = self.get_item_schema(ctx);
        if schema.pointer("/properties/meta").is_some_and(truthy)
            && request.isset("meta")
            && let Err(e) = self
                .meta
                .update_value(ctx, &request.get_param("meta"), term.term_id)?
        {
            return wp_err(e);
        }
        if let Err(e) =
            self.update_additional_fields_for_object(ctx, &term_hook_value(term), request)?
        {
            return wp_err(e);
        }
        request.set_param("context", json!("edit"));
        do_action(
            ctx,
            &format!("rest_after_insert_{}", self.taxonomy),
            &[
                term_hook_value(term),
                request.summary_value(),
                json!(creating),
            ],
        );
        Ok(())
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        self.check_parent(ctx, request)?;
        let prepared = self.prepare_item_for_database(ctx, request)?;
        let name = prepared.get("name").map(to_php_string).unwrap_or_default();
        let res = rf_models::terms::wp_insert_term(
            ctx,
            &rf_formatting::escape::wp_slash(&name),
            &self.taxonomy,
            &Self::slash_args(&prepared),
        )?;
        let (term_id, _) = match res {
            Ok(r) => r,
            Err(mut e) => {
                if let Some(tid) = e
                    .get_error_data(Some("term_exists"))
                    .cloned()
                    .filter(truthy)
                {
                    let existing =
                        rf_models::terms::get_term(ctx, crate::util::absint(&tid), &self.taxonomy)?;
                    crate::util::wp_error_add_data(
                        &mut e,
                        json!(existing.map(|t| t.term_id).unwrap_or(0)),
                        Some("term_exists"),
                    );
                    crate::util::wp_error_add_data(
                        &mut e,
                        json!({"status": 400, "term_id": tid}),
                        None,
                    );
                }
                return wp_err(e);
            }
        };
        let Some(term) = rf_models::terms::get_term(ctx, term_id, &self.taxonomy)? else {
            return rest_error("rest_term_invalid", tr(ctx, "Term does not exist."), 404);
        };
        self.after_save(ctx, &term, request, true)?;
        let mut response = self.prepare_item_for_response(ctx, &term, request)?;
        response.set_status(201);
        response.header(
            "Location",
            json!(rf_core::links::rest_url(
                ctx,
                &format!("{}/{}/{}", self.namespace, self.rest_base, term.term_id)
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
        let term = self.get_term(ctx, &request.get_param("id"))?;
        if !current_user_can(ctx, "edit_term", &[json!(term.term_id)]) {
            return rest_error(
                "rest_cannot_update",
                tr(ctx, "Sorry, you are not allowed to edit this term."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `update_item( $request )`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let term = self.get_term(ctx, &request.get_param("id"))?;
        self.check_parent(ctx, request)?;
        let prepared = self.prepare_item_for_database(ctx, request)?;
        if !prepared.is_empty()
            && let Err(e) = rf_models::terms::wp_update_term(
                ctx,
                term.term_id,
                &term.taxonomy,
                &Self::slash_args(&prepared),
            )?
        {
            return wp_err(e);
        }
        let Some(term) = rf_models::terms::get_term(ctx, term.term_id, &self.taxonomy)? else {
            return rest_error("rest_term_invalid", tr(ctx, "Term does not exist."), 404);
        };
        self.after_save(ctx, &term, request, false)?;
        self.prepare_item_for_response(ctx, &term, request)
    }

    /// `delete_item_permissions_check( $request )`.
    pub fn delete_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let term = self.get_term(ctx, &request.get_param("id"))?;
        if !current_user_can(ctx, "delete_term", &[json!(term.term_id)]) {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "Sorry, you are not allowed to delete this term."),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let term = self.get_term(ctx, &request.get_param("id"))?;
        let force = request.isset("force") && truthy(&request.get_param("force"));
        if !force {
            return rest_error(
                "rest_trash_not_supported",
                crate::util::sprintf(
                    &tr(ctx, "Terms do not support trashing. Set '%s' to delete."),
                    &["force=true"],
                ),
                501,
            );
        }
        request.set_param("context", json!("view"));
        let previous = self.prepare_item_for_response(ctx, &term, request)?;
        let ok = matches!(
            rf_models::terms::wp_delete_term(ctx, term.term_id, &term.taxonomy, &json!({}))?,
            Ok(true)
        );
        if !ok {
            return rest_error(
                "rest_cannot_delete",
                tr(ctx, "The term cannot be deleted."),
                500,
            );
        }
        let response = RestResponse::new(json!({"deleted": true, "previous": previous.get_data()}));
        do_action(
            ctx,
            &format!("rest_delete_{}", self.taxonomy),
            &[
                term_hook_value(&term),
                response.to_value(),
                request.summary_value(),
            ],
        );
        Ok(response)
    }

    /// `prepare_item_for_database( $request )` (an object as a map).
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
        for k in ["name", "slug", "taxonomy", "description"] {
            if request.isset(k) && has(k) {
                p.insert(k.into(), request.get_param(k));
            }
        }
        if request.isset("parent") && has("parent") {
            let mut parent_id = 0u64;
            let requested = crate::util::int(&request.get_param("parent"));
            if requested != 0
                && requested > 0
                && let Some(t) = rf_models::terms::get_term(ctx, requested as u64, &self.taxonomy)?
            {
                parent_id = t.term_id;
            }
            p.insert("parent".into(), json!(parent_id));
        }
        let tag = format!("rest_pre_insert_{}", self.taxonomy);
        if has_filter(ctx, &tag) {
            let v = apply_filters(ctx, &tag, Value::Object(p), &[request.summary_value()]);
            if let Some(e) = is_error_value(&v) {
                return wp_err(e);
            }
            return Ok(crate::util::to_map(&v));
        }
        Ok(p)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        item: &Term,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let tag = format!("rest_prepare_{}", self.taxonomy);
        let filter = |mut r: RestResponse| -> RestResponse {
            if has_filter(ctx, &tag) {
                let v = apply_filters(
                    ctx,
                    &tag,
                    r.to_value(),
                    &[term_hook_value(item), request.summary_value()],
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
            data.insert("id".into(), json!(item.term_id));
        }
        if has("count") {
            data.insert("count".into(), json!(item.count));
        }
        if has("description") {
            data.insert("description".into(), json!(item.description));
        }
        if has("link") {
            data.insert(
                "link".into(),
                json!(crate::bridges::get_term_link(ctx, item)),
            );
        }
        if has("name") {
            data.insert("name".into(), json!(item.name));
        }
        if has("slug") {
            data.insert("slug".into(), json!(item.slug));
        }
        if has("taxonomy") {
            data.insert("taxonomy".into(), json!(item.taxonomy));
        }
        if has("parent") {
            data.insert("parent".into(), json!(item.parent));
        }
        if has("meta") {
            data.insert("meta".into(), self.meta.get_value(ctx, item.term_id)?);
        }
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let mut response = RestResponse::new(data);
        if rest_is_field_included("_links", &fields) || rest_is_field_included("_embedded", &fields)
        {
            response.add_links(&self.prepare_links(ctx, item)?);
        }
        Ok(filter(response))
    }

    /// `prepare_links( $term )`.
    pub fn prepare_links(&self, ctx: &Ctx, term: &Term) -> RfResult<Map<String, Value>> {
        let mut links = Map::new();
        links.insert("self".into(), json!({"href": rf_core::links::rest_url(ctx, &rest_get_route_for_term(ctx, term.term_id))}));
        links.insert("collection".into(), json!({"href": rf_core::links::rest_url(ctx, &rest_get_route_for_taxonomy_items(ctx, &self.taxonomy))}));
        links.insert("about".into(), json!({"href": rf_core::links::rest_url(ctx, &format!("wp/v2/taxonomies/{}", self.taxonomy))}));
        if term.parent > 0
            && let Some(p) = rf_models::terms::get_term(ctx, term.parent, &term.taxonomy)?
        {
            links.insert("up".into(), json!({"href": rf_core::links::rest_url(ctx, &rest_get_route_for_term(ctx, p.term_id)), "embeddable": true}));
        }
        let Some(tax) = rf_models::taxonomies::get_taxonomy(ctx, &term.taxonomy) else {
            return Ok(links);
        };
        if tax.object_type.is_empty() {
            return Ok(links);
        }
        let mut pt_links = Vec::new();
        for ty in &tax.object_type {
            let path = rest_get_route_for_post_type_items(ctx, ty);
            if path.is_empty() {
                continue;
            }
            pt_links.push(json!({"href": crate::util::add_query_arg(&self.rest_base, &term.term_id.to_string(), &rf_core::links::rest_url(ctx, &path))}));
        }
        if !pt_links.is_empty() {
            links.insert("https://api.w.org/post_type".into(), Value::Array(pt_links));
        }
        Ok(links)
    }
}
