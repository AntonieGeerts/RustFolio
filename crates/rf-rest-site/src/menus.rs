//! `WP_REST_Menu_Locations_Controller`, `WP_REST_Menus_Controller` (extends
//! `WP_REST_Terms_Controller`) and `WP_REST_Menu_Items_Controller` (extends
//! `WP_REST_Posts_Controller`).
//!
//! The PHP subclasses override methods their parents call internally; the Rust parents
//! are concrete structs, so the collection callbacks run the parent `get_items()` (for
//! query, pagination and permission filtering) restricted to `_fields=id` and then prepare
//! every item again with the subclass' `prepare_item_for_response()`. Deviation: the
//! parent's `rest_prepare_*` filter also sees that intermediate response.

use crate::base::*;
use crate::nav_menu::*;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::{Post, Term};
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::controllers::posts::{PostsController, rest_taxonomies, tax_base};
use rf_rest::controllers::terms::TermsController;
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{CREATABLE, DELETABLE, EDITABLE, READABLE, RestEndpoint, RouteArgs, args_from_value};
use std::rc::Rc;

fn batch() -> Value {
    json!({"v1": true})
}

/// Run a parent collection callback with `_fields=id`, then re-prepare every item.
fn reprepare_collection(
    request: &RestRequest,
    parent: impl FnOnce() -> RfResult<RestResponse>,
    mut prepare: impl FnMut(u64) -> RfResult<Option<Value>>,
) -> RfResult<RestResponse> {
    if request.is_method("HEAD") {
        return parent();
    }
    let mut res = with_params(request, &[("_fields", Some(json!("id")))], parent)?;
    let mut out = Vec::new();
    for item in res.data.as_array().cloned().unwrap_or_default() {
        let id = item.get("id").map(rf_rest::util::absint).unwrap_or(0);
        if let Some(v) = prepare(id)? {
            out.push(v);
        }
    }
    res.data = Value::Array(out);
    Ok(res)
}

/// `check_has_read_only_access()` of the menus and menu items controllers.
fn check_menus_read_access(ctx: &Ctx, request: &RestRequest, message: &str) -> RfResult<bool> {
    if rest_menu_read_access(ctx, request) || can(ctx, "edit_theme_options") || can(ctx, "edit_posts") || can_edit_any_rest_post_type(ctx) {
        return Ok(true);
    }
    err("rest_cannot_view", t(ctx, message), auth_code(ctx))
}

// ---------------------------------------------------------------------------------------
// Menu locations
// ---------------------------------------------------------------------------------------

/// `WP_REST_Menu_Locations_Controller`.
#[derive(Default)]
pub struct MenuLocationsController {
    schema: SchemaCache,
}

impl RestController for MenuLocationsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "menu-locations".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        jschema(ctx, include_str!("schemas/menu_location.json"))
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("context".into(), self.get_context_param(ctx, json!({"default": "view"})));
        m
    }
}

impl MenuLocationsController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx))));
        route(ctx, "wp/v2", "/menu-locations", RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self)));
        let e = ep(self, READABLE, Self::get_item, Self::get_item_permissions_check)
            .args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))})));
        let ra = route_args(
            vec![e],
            json!({"location": {"description": t(ctx, "An alphanumeric identifier for the menu location."), "type": "string"}}),
            Some(public_schema_cb(self)),
        );
        route(ctx, "wp/v2", "/menu-locations/(?P<location>[\\w-]+)", ra);
    }

    fn check_has_read_only_access(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if rest_menu_read_access(ctx, request) || can(ctx, "edit_theme_options") {
            return Ok(true);
        }
        err("rest_cannot_view", t(ctx, "Sorry, you are not allowed to view menu locations."), auth_code(ctx))
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.check_has_read_only_access(ctx, r)
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.check_has_read_only_access(ctx, r)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let mut data = Map::new();
        for (name, description) in get_registered_nav_menus(ctx) {
            let r = self.prepare_item_for_response(ctx, &name, &description, request)?;
            data.insert(name, self.prepare_response_for_collection(ctx, &r)?);
        }
        Ok(RestResponse::new(map_or_list(data)))
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let location = param(request, "location");
        let registered = get_registered_nav_menus(ctx);
        let Some(description) = registered.get(&location) else {
            return err("rest_menu_location_invalid", t(ctx, "Invalid menu location."), 404);
        };
        self.prepare_item_for_response(ctx, &location, description, request)
    }

    /// `prepare_item_for_response( $location, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, name: &str, description: &str, request: &RestRequest) -> RfResult<RestResponse> {
        let locations = get_nav_menu_locations(ctx);
        let menu = locations.get(name).map(loc_id).unwrap_or(0);
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        if inc(&fields, "name") {
            data.insert("name".into(), json!(name));
        }
        if inc(&fields, "description") {
            data.insert("description".into(), json!(description));
        }
        if inc(&fields, "menu") {
            data.insert("menu".into(), json!(menu));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let base = "wp/v2/menu-locations";
            let mut links = Map::new();
            links.insert("self".into(), link(rest_url(ctx, &format!("{base}/{name}"))));
            links.insert("collection".into(), link(rest_url(ctx, base)));
            if menu > 0 {
                let path = rf_rest::api::rest_get_route_for_term(ctx, menu);
                if !path.is_empty() {
                    links.insert("https://api.w.org/menu".into(), json!([{"href": rest_url(ctx, &path), "embeddable": true}]));
                }
            }
            response.add_links(&links);
        }
        Ok(filter_response(ctx, "rest_prepare_menu_location", response, json!({"name": name, "description": description}), request))
    }
}

// ---------------------------------------------------------------------------------------
// Menus
// ---------------------------------------------------------------------------------------

/// `WP_REST_Menus_Controller`.
pub struct MenusController {
    /// The `WP_REST_Terms_Controller` parent.
    pub inner: Rc<TermsController>,
    schema: SchemaCache,
}

impl RestController for MenusController {
    fn namespace(&self) -> String {
        self.inner.namespace()
    }
    fn rest_base(&self) -> String {
        self.inner.rest_base()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut schema = self.inner.build_item_schema(ctx);
        if let Some(Value::Object(p)) = schema.get_mut("properties") {
            p.shift_remove("count");
            p.shift_remove("link");
            p.shift_remove("taxonomy");
            p.insert("locations".into(), json!({
                "description": t(ctx, "The locations assigned to the menu."),
                "type": "array",
                "items": {"type": "string"},
                "context": ["view", "edit"],
                "arg_options": {"validate_callback": "rf_rest_site::validate_menu_locations"}
            }));
            p.insert("auto_add".into(), json!({
                "description": t(ctx, "Whether to automatically add top level pages to this menu."),
                "context": ["view", "edit"],
                "type": "boolean"
            }));
        }
        schema
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        self.inner.get_collection_params(ctx)
    }
}

impl MenusController {
    /// `new WP_REST_Menus_Controller( $taxonomy )`.
    pub fn new(ctx: &Ctx, taxonomy: &str) -> MenusController {
        MenusController { inner: Rc::new(TermsController::new(ctx, taxonomy)), schema: SchemaCache::default() }
    }

    fn rargs(&self, v: Map<String, Value>) -> indexmap::IndexMap<String, rf_rest::server::RestArg> {
        let r = self.inner.resolver();
        args_from_value(&Value::Object(v), Some(&r))
    }

    /// `register_routes()` (inherited from `WP_REST_Terms_Controller`).
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let ns = self.namespace();
        let base = self.rest_base();
        let eps = vec![
            ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(self.rargs(self.get_collection_params(ctx))),
            ep(self, CREATABLE, Self::create_item, Self::create_item_permissions_check).args(self.rargs(self.get_endpoint_args_for_item_schema(ctx, CREATABLE))),
        ];
        route(ctx, &ns, &format!("/{base}"), RouteArgs::new(eps).schema_rc(public_schema_cb(self)).allow_batch(batch()));
        let mut get_args = Map::new();
        get_args.insert("context".into(), self.get_context_param(ctx, json!({"default": "view"})));
        let eps = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(self.rargs(get_args)),
            ep(self, EDITABLE, Self::update_item, Self::update_item_permissions_check).args(self.rargs(self.get_endpoint_args_for_item_schema(ctx, EDITABLE))),
            ep(self, DELETABLE, Self::delete_item, Self::delete_item_permissions_check).args(args(
                json!({"force": {"type": "boolean", "default": false, "description": t(ctx, "Required to be true, as terms do not support trashing.")}}),
            )),
        ];
        let ra = route_args(eps, json!({"id": {"description": t(ctx, "Unique identifier for the term."), "type": "integer"}}), Some(public_schema_cb(self)));
        route(ctx, &ns, &format!("/{base}/(?P<id>[\\d]+)"), ra.allow_batch(batch()));
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.get_items_permissions_check(ctx, r)?;
        check_menus_read_access(ctx, r, "Sorry, you are not allowed to view menus.")
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.get_item_permissions_check(ctx, r)?;
        check_menus_read_access(ctx, r, "Sorry, you are not allowed to view menus.")
    }

    /// `create_item_permissions_check()`.
    pub fn create_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.create_item_permissions_check(ctx, r)
    }

    /// `update_item_permissions_check()`.
    pub fn update_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.update_item_permissions_check(ctx, r)
    }

    /// `delete_item_permissions_check()`.
    pub fn delete_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.delete_item_permissions_check(ctx, r)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        reprepare_collection(request, || self.inner.get_items(ctx, request), |id| {
            let Some(term) = rf_models::terms::get_term(ctx, id, &self.inner.taxonomy)? else { return Ok(None) };
            let r = self.prepare_item_for_response(ctx, &term, request)?;
            Ok(Some(self.prepare_response_for_collection(ctx, &r)?))
        })
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let term = self.inner.get_term(ctx, &request.get_param("id"))?;
        self.prepare_item_for_response(ctx, &term, request)
    }

    /// `get_menu_auto_add( $menu_id )`.
    pub fn get_menu_auto_add(&self, ctx: &Ctx, menu_id: u64) -> bool {
        let opt = rf_core::options::get_option_or(ctx, "nav_menu_options", json!({"auto_add": []}));
        opt.get("auto_add")
            .map(rf_rest::util::array_values)
            .unwrap_or_default()
            .iter()
            .any(|v| v.as_u64() == Some(menu_id))
    }

    /// `get_menu_locations( $menu_id )`.
    pub fn get_menu_locations(&self, ctx: &Ctx, menu_id: u64) -> Vec<String> {
        get_nav_menu_locations(ctx)
            .into_iter()
            .filter(|(_, v)| v.as_u64() == Some(menu_id))
            .map(|(k, _)| k)
            .collect()
    }

    /// `prepare_item_for_response( $term, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, term: &Term, request: &RestRequest) -> RfResult<RestResponse> {
        let response = self.inner.prepare_item_for_response(ctx, term, request)?;
        if request.is_method("HEAD") {
            return Ok(response);
        }
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = obj(response.get_data().clone());
        data.retain(|k, _| inc(&fields, k));
        if inc(&fields, "locations") {
            data.insert("locations".into(), json!(self.get_menu_locations(ctx, term.term_id)));
        }
        if inc(&fields, "auto_add") {
            data.insert("auto_add".into(), json!(self.get_menu_auto_add(ctx, term.term_id)));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let mut links = self.inner.prepare_links(ctx, term)?;
            let locs: Vec<Value> = self
                .get_menu_locations(ctx, term.term_id)
                .iter()
                .map(|l| json!({"href": rest_url(ctx, &format!("wp/v2/menu-locations/{l}")), "embeddable": true}))
                .collect();
            if !locs.is_empty() {
                links.insert("https://api.w.org/menu-location".into(), Value::Array(locs));
            }
            response.add_links(&links);
        }
        Ok(filter_response(ctx, &format!("rest_prepare_{}", self.inner.taxonomy), response, json!(term), request))
    }

    /// `prepare_item_for_database( $request )`.
    pub fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Map<String, Value>> {
        let mut p = self.inner.prepare_item_for_database(ctx, request)?;
        let schema = self.get_item_schema(ctx);
        if request.isset("name") && schema.pointer("/properties/name").is_some_and(truthy) {
            p.insert("menu-name".into(), request.get_param("name"));
        }
        Ok(p)
    }

    fn handle_locations(&self, ctx: &Ctx, menu_id: u64, request: &RestRequest) -> RfResult<()> {
        if !request.isset("locations") {
            return Ok(());
        }
        let registered = get_registered_nav_menus(ctx);
        let mut new_locations = Map::new();
        for l in rf_rest::util::array_values(&request.get_param("locations")) {
            let l = to_php_string(&l);
            if !registered.contains_key(&l) {
                return wp_err(WpError::with_data("rest_invalid_menu_location", t(ctx, "Invalid menu location."), json!({"status": 400, "location": l})));
            }
            new_locations.insert(l, json!(menu_id));
        }
        let mut assigned: Map<String, Value> = get_nav_menu_locations(ctx).into_iter().filter(|(_, v)| v.as_u64() != Some(menu_id)).collect();
        for (k, v) in new_locations {
            assigned.insert(k, v);
        }
        rf_theme::mods::set_theme_mod(ctx, "nav_menu_locations", Value::Object(assigned))?;
        Ok(())
    }

    fn handle_auto_add(&self, ctx: &Ctx, menu_id: u64, request: &RestRequest) -> RfResult<()> {
        if !request.isset("auto_add") {
            return Ok(());
        }
        let mut opt = obj(rf_core::options::get_option_or(ctx, "nav_menu_options", json!({"auto_add": []})));
        let mut list = opt.get("auto_add").map(rf_rest::util::array_values).unwrap_or_default();
        let i = list.iter().position(|v| v.as_u64() == Some(menu_id));
        let auto_add = truthy(&request.get_param("auto_add"));
        if auto_add && i.is_none() {
            list.push(json!(menu_id));
        } else if !auto_add && let Some(i) = i {
            list.remove(i);
        }
        opt.insert("auto_add".into(), Value::Array(list));
        rf_core::options::update_option(ctx, "nav_menu_options", Value::Object(opt), None)?;
        do_action(ctx, "wp_update_nav_menu", &[json!(menu_id), json!([])]);
        Ok(())
    }

    fn after_save(&self, ctx: &Ctx, term: &Term, request: &RestRequest, creating: bool) -> RfResult<()> {
        let tax = &self.inner.taxonomy;
        do_action(ctx, &format!("rest_insert_{tax}"), &[json!(term), request.summary_value(), json!(creating)]);
        let schema = self.get_item_schema(ctx);
        if schema.pointer("/properties/meta").is_some_and(truthy)
            && request.isset("meta")
            && let Err(e) = self.inner.meta.update_value(ctx, &request.get_param("meta"), term.term_id)?
        {
            return wp_err(e);
        }
        self.handle_locations(ctx, term.term_id, request)?;
        self.handle_auto_add(ctx, term.term_id, request)?;
        if let Err(e) = self.update_additional_fields_for_object(ctx, &json!(term), request)? {
            return wp_err(e);
        }
        request.set_param("context", json!("view"));
        do_action(ctx, &format!("rest_after_insert_{tax}"), &[json!(term), request.summary_value(), json!(creating)]);
        Ok(())
    }

    fn check_parent_not_supported(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<()> {
        if request.isset("parent") && !rf_models::taxonomies::get_taxonomy(ctx, &self.inner.taxonomy).is_some_and(|t| t.hierarchical) {
            return err("rest_taxonomy_not_hierarchical", t(ctx, "Cannot set parent term, taxonomy is not hierarchical."), 400);
        }
        Ok(())
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        self.check_parent_not_supported(ctx, request)?;
        let prepared = self.prepare_item_for_database(ctx, request)?;
        let slashed = slash_map(&prepared);
        let term_id = match wp_update_nav_menu_object(ctx, 0, &slashed)? {
            Ok(id) => id,
            Err(mut e) => {
                if e.get_error_code() == "menu_exists" {
                    let name = prepared.get("menu-name").cloned().unwrap_or(Value::Null);
                    let existing = rf_models::terms::get_term_by(ctx, "name", &name, &self.inner.taxonomy)?.map(|t| t.term_id).unwrap_or(0);
                    e.add_data(json!(existing), None);
                    e.add_data(json!({"status": 400, "term_id": existing}), None);
                } else {
                    e.add_data(json!({"status": 400}), None);
                }
                return wp_err(e);
            }
        };
        let term = self.inner.get_term(ctx, &json!(term_id))?;
        self.after_save(ctx, &term, request, true)?;
        let mut response = self.prepare_item_for_response(ctx, &term, request)?;
        response.set_status(201);
        response.header("Location", rest_url(ctx, &format!("{}/{}/{}", self.namespace(), self.rest_base(), term.term_id)), true);
        Ok(response)
    }

    /// `update_item( $request )`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let term = self.inner.get_term(ctx, &request.get_param("id"))?;
        self.check_parent_not_supported(ctx, request)?;
        let mut prepared = self.prepare_item_for_database(ctx, request)?;
        if !prepared.is_empty() {
            if !prepared.contains_key("menu-name") {
                prepared.insert("menu-name".into(), json!(term.name));
            }
            if let Err(e) = wp_update_nav_menu_object(ctx, term.term_id, &slash_map(&prepared))? {
                return wp_err(e);
            }
        }
        let term = rf_models::terms::get_term(ctx, term.term_id, &self.inner.taxonomy)?.unwrap_or(term);
        self.after_save(ctx, &term, request, false)?;
        self.prepare_item_for_response(ctx, &term, request)
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let term = self.inner.get_term(ctx, &request.get_param("id"))?;
        if !truthy(&request.get_param("force")) {
            return err("rest_trash_not_supported", t(ctx, "Menus do not support trashing. Set '%s' to delete.").replace("%s", "force=true"), 501);
        }
        request.set_param("context", json!("view"));
        let previous = self.prepare_item_for_response(ctx, &term, request)?;
        if !wp_delete_nav_menu(ctx, &term)? {
            return err("rest_cannot_delete", t(ctx, "The menu cannot be deleted."), 500);
        }
        let response = RestResponse::new(json!({"deleted": true, "previous": previous.get_data()}));
        do_action(ctx, &format!("rest_delete_{}", self.inner.taxonomy), &[json!(term), response.to_value(), request.summary_value()]);
        Ok(response)
    }
}

fn slash_map(m: &Map<String, Value>) -> Map<String, Value> {
    m.iter()
        .map(|(k, v)| {
            let v = match v {
                Value::String(s) => json!(rf_formatting::escape::wp_slash(s)),
                o => o.clone(),
            };
            (k.clone(), v)
        })
        .collect()
}

/// `locations` `validate_callback` of the menus schema.
pub fn validate_menu_locations(ctx: &Ctx, value: &Value, request: &RestRequest, param: &str) -> RfResult<Value> {
    if let Err(e) = rf_rest::api::rest_validate_request_arg(ctx, value, request, param) {
        return wp_err(e);
    }
    let v = match rf_rest::api::rest_sanitize_request_arg(ctx, value, request, param) {
        Ok(v) => v,
        Err(e) => return wp_err(e),
    };
    let registered = get_registered_nav_menus(ctx);
    for l in rf_rest::util::array_values(&v) {
        let l = to_php_string(&l);
        if !registered.contains_key(&l) {
            return wp_err(WpError::with_data("rest_invalid_menu_location", t(ctx, "Invalid menu location."), json!({"location": l})));
        }
    }
    Ok(Value::Bool(true))
}

// ---------------------------------------------------------------------------------------
// Menu items
// ---------------------------------------------------------------------------------------

/// `WP_REST_Menu_Items_Controller`.
pub struct MenuItemsController {
    /// The `WP_REST_Posts_Controller` parent.
    pub inner: Rc<PostsController>,
    schema: SchemaCache,
}

impl RestController for MenuItemsController {
    fn namespace(&self) -> String {
        self.inner.namespace.clone()
    }
    fn rest_base(&self) -> String {
        self.inner.rest_base.clone()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut schema = jschema(ctx, include_str!("schemas/menu_item.json"));
        schema["title"] = json!(self.inner.post_type);
        let stati = rf_models::post_types::get_post_stati(ctx, &json!({"internal": false}), "and");
        schema["properties"]["status"]["enum"] = json!(stati);
        let props = schema["properties"].as_object_mut().expect("properties");
        for tax in rest_taxonomies(ctx, &self.inner.post_type) {
            let base = tax_base(&tax);
            let desc = t(ctx, "The terms assigned to the object in the %s taxonomy.").replace("%s", &tax.name);
            let p = if tax.name == "nav_menu" {
                json!({"description": desc, "type": "integer", "context": ["view", "edit"]})
            } else {
                json!({"description": desc, "type": "array", "items": {"type": "integer"}, "context": ["view", "edit"]})
            };
            props.insert(base, p);
        }
        props.insert("meta".into(), self.inner.meta.get_field_schema(ctx));
        let mut links = self.inner.get_schema_links(ctx);
        links.push(json!({
            "rel": "https://api.w.org/menu-item-object",
            "title": t(ctx, "Get linked object."),
            "href": rest_url(ctx, &format!("{}/{}/{{id}}", self.inner.namespace, self.inner.rest_base)),
            "targetSchema": {"type": "object", "properties": {"object": {"type": "integer"}}}
        }));
        schema["links"] = Value::Array(links);
        schema
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut q = self.inner.get_collection_params(ctx);
        q.insert("menu_order".into(), json!({"description": t(ctx, "Limit result set to posts with a specific menu_order value."), "type": "integer"}));
        q.insert("order".into(), json!({"description": t(ctx, "Order sort attribute ascending or descending."), "type": "string", "default": "asc", "enum": ["asc", "desc"]}));
        q.insert(
            "orderby".into(),
            json!({"description": t(ctx, "Sort collection by object attribute."), "type": "string", "default": "menu_order", "enum": ["author", "date", "id", "include", "modified", "parent", "relevance", "slug", "include_slugs", "title", "menu_order"]}),
        );
        if let Some(Value::Object(pp)) = q.get_mut("per_page") {
            pp.insert("default".into(), json!(100));
        }
        q
    }
}

impl MenuItemsController {
    /// `new WP_REST_Menu_Items_Controller( $post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> MenuItemsController {
        MenuItemsController { inner: Rc::new(PostsController::new(ctx, post_type)), schema: SchemaCache::default() }
    }

    fn rargs(&self, v: Map<String, Value>) -> indexmap::IndexMap<String, rf_rest::server::RestArg> {
        let r = self.inner.resolver();
        args_from_value(&Value::Object(v), Some(&r))
    }

    /// `register_routes()` (inherited from `WP_REST_Posts_Controller`).
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let ns = self.namespace();
        let base = self.rest_base();
        let eps = vec![
            ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(self.rargs(self.get_collection_params(ctx))),
            ep(self, CREATABLE, Self::create_item, Self::create_item_permissions_check).args(self.rargs(self.get_endpoint_args_for_item_schema(ctx, CREATABLE))),
        ];
        route(ctx, &ns, &format!("/{base}"), RouteArgs::new(eps).schema_rc(public_schema_cb(self)).allow_batch(batch()));
        let mut get_args = Map::new();
        get_args.insert("context".into(), self.get_context_param(ctx, json!({"default": "view"})));
        let eps: Vec<RestEndpoint> = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(self.rargs(get_args)),
            ep(self, EDITABLE, Self::update_item, Self::update_item_permissions_check).args(self.rargs(self.get_endpoint_args_for_item_schema(ctx, EDITABLE))),
            ep(self, DELETABLE, Self::delete_item, Self::delete_item_permissions_check)
                .args(args(json!({"force": {"type": "boolean", "default": false, "description": t(ctx, "Whether to bypass Trash and force deletion.")}}))),
        ];
        let ra = route_args(eps, json!({"id": {"description": t(ctx, "Unique identifier for the post."), "type": "integer"}}), Some(public_schema_cb(self)));
        route(ctx, &ns, &format!("/{base}/(?P<id>[\\d]+)"), ra.allow_batch(batch()));
    }

    /// `get_nav_menu_item( $id )`.
    pub fn get_nav_menu_item(&self, ctx: &Ctx, id: &Value) -> RfResult<Result<NavMenuItem, WpError>> {
        Ok(match self.inner.get_post(ctx, id)? {
            Ok(p) => Ok(wp_setup_nav_menu_item(ctx, &p)?),
            Err(e) => Err(e),
        })
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.get_items_permissions_check(ctx, r)?;
        check_menus_read_access(ctx, r, "Sorry, you are not allowed to view menu items.")
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.get_item_permissions_check(ctx, r)?;
        check_menus_read_access(ctx, r, "Sorry, you are not allowed to view menu items.")
    }

    /// `create_item_permissions_check()`.
    pub fn create_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.create_item_permissions_check(ctx, r)
    }

    /// `update_item_permissions_check()`.
    pub fn update_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.update_item_permissions_check(ctx, r)
    }

    /// `delete_item_permissions_check()`.
    pub fn delete_item_permissions_check(&self, ctx: &Ctx, r: &RestRequest) -> RfResult<bool> {
        self.inner.delete_item_permissions_check(ctx, r)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        reprepare_collection(request, || self.inner.get_items(ctx, request), |id| {
            let Some(post) = rf_models::posts::get_post(ctx, id)? else { return Ok(None) };
            let r = self.prepare_item_for_response(ctx, &post, request)?;
            Ok(Some(self.prepare_response_for_collection(ctx, &r)?))
        })
    }

    /// `get_item()` (inherited).
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let post = match self.inner.get_post(ctx, &request.get_param("id"))? {
            Ok(p) => p,
            Err(e) => return wp_err(e),
        };
        let mut response = self.prepare_item_for_response(ctx, &post, request)?;
        if rf_models::post_types::is_post_type_viewable(ctx, &post.post_type) {
            let l = rf_models::posts::get_permalink(ctx, &post)?;
            response.header("Link", format!("<{}>; rel=\"alternate\"; type=text/html", rf_formatting::escape::esc_url(ctx, &l)), false);
        }
        Ok(response)
    }

    fn menu_id(&self, ctx: &Ctx, item_id: u64) -> RfResult<u64> {
        Ok(match rf_models::terms::get_the_terms(ctx, item_id, "nav_menu")? {
            Ok(Some(terms)) => terms.first().map(|t| t.term_id).unwrap_or(0),
            _ => 0,
        })
    }

    /// `prepare_item_for_database( $request )` (the `menu-item-*` array).
    pub fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Result<Map<String, Value>, WpError>> {
        let id = request.get_param("id");
        let mut p = Map::new();
        match self.get_nav_menu_item(ctx, &id)? {
            Ok(m) => {
                let position = if m.post.menu_order == 0 { 1 } else { m.post.menu_order };
                p.insert("menu-item-db-id".into(), id.clone());
                p.insert("menu-item-object-id".into(), json!(m.object_id));
                p.insert("menu-item-object".into(), json!(m.object));
                p.insert("menu-item-parent-id".into(), json!(m.menu_item_parent));
                p.insert("menu-item-position".into(), json!(position));
                p.insert("menu-item-type".into(), json!(m.type_));
                p.insert("menu-item-title".into(), json!(m.title));
                p.insert("menu-item-url".into(), m.url.clone());
                p.insert("menu-item-description".into(), json!(m.description));
                p.insert("menu-item-attr-title".into(), json!(m.attr_title));
                p.insert("menu-item-target".into(), json!(m.target));
                p.insert("menu-item-classes".into(), Value::Array(m.classes.clone()));
                p.insert("menu-item-xfn".into(), json!(m.xfn.split(' ').collect::<Vec<_>>()));
                p.insert("menu-item-status".into(), json!(m.post.post_status));
                p.insert("menu-id".into(), json!(self.menu_id(ctx, m.post.id)?));
            }
            Err(_) => {
                for (k, v) in [
                    ("menu-id", json!(0)),
                    ("menu-item-db-id", json!(0)),
                    ("menu-item-object-id", json!(0)),
                    ("menu-item-object", json!("")),
                    ("menu-item-parent-id", json!(0)),
                    ("menu-item-position", json!(1)),
                    ("menu-item-type", json!("custom")),
                    ("menu-item-title", json!("")),
                    ("menu-item-url", json!("")),
                    ("menu-item-description", json!("")),
                    ("menu-item-attr-title", json!("")),
                    ("menu-item-target", json!("")),
                    ("menu-item-classes", json!([])),
                    ("menu-item-xfn", json!([])),
                    ("menu-item-status", json!("publish")),
                ] {
                    p.insert(k.into(), v);
                }
            }
        }
        for (original, api) in [
            ("menu-item-db-id", "id"),
            ("menu-item-object-id", "object_id"),
            ("menu-item-object", "object"),
            ("menu-item-parent-id", "parent"),
            ("menu-item-position", "menu_order"),
            ("menu-item-type", "type"),
            ("menu-item-url", "url"),
            ("menu-item-description", "description"),
            ("menu-item-attr-title", "attr_title"),
            ("menu-item-target", "target"),
            ("menu-item-classes", "classes"),
            ("menu-item-xfn", "xfn"),
            ("menu-item-status", "status"),
        ] {
            if request.isset(api) {
                p.insert(original.into(), request.get_param(api));
            }
        }
        let base = rf_models::taxonomies::get_taxonomy(ctx, "nav_menu").map(|t| tax_base(&t)).unwrap_or_else(|| "nav_menu".into());
        if request.not_empty(&base) {
            p.insert("menu-id".into(), json!(rf_rest::util::absint(&request.get_param(&base))));
        }
        if request.isset("title") {
            let title = request.get_param("title");
            if let Value::String(s) = &title {
                p.insert("menu-item-title".into(), json!(s));
            } else if title.get("raw").is_some_and(truthy) {
                p.insert("menu-item-title".into(), title["raw"].clone());
            }
        }
        let s = |p: &Map<String, Value>, k: &str| p.get(k).map(to_php_string).unwrap_or_default();
        let mut errors: Vec<(String, String)> = Vec::new();
        let ty = s(&p, "menu-item-type");
        if !p.get("menu-item-object").is_some_and(truthy) {
            let oid = rf_rest::util::absint(p.get("menu-item-object-id").unwrap_or(&Value::Null));
            if ty == "taxonomy" {
                match rf_models::terms::get_term(ctx, oid, "")? {
                    Some(term) => {
                        p.insert("menu-item-object".into(), json!(term.taxonomy));
                    }
                    None => errors.push(("rest_term_invalid_id".into(), t(ctx, "Invalid term ID."))),
                }
            } else if ty == "post_type" {
                match rf_models::posts::get_post(ctx, oid)? {
                    Some(post) => {
                        p.insert("menu-item-object".into(), json!(post.post_type));
                    }
                    None => errors.push(("rest_post_invalid_id".into(), t(ctx, "Invalid post ID."))),
                }
            }
        }
        if ty == "post_type_archive" && rf_models::post_types::get_post_type_object(ctx, &s(&p, "menu-item-object")).is_none() {
            errors.push(("rest_post_invalid_type".into(), t(ctx, "Invalid post type.")));
        }
        if ty == "custom" {
            if s(&p, "menu-item-title").is_empty() {
                errors.push(("rest_title_required".into(), t(ctx, "The title is required when using a custom menu item type.")));
            }
            if !p.get("menu-item-url").is_some_and(truthy) {
                errors.push(("rest_url_required".into(), t(ctx, "The url is required when using a custom menu item type.")));
            }
        }
        if let Some((code, msg)) = errors.first() {
            let mut e = WpError::with_data(code, msg.clone(), json!({"status": 400}));
            for (code, msg) in errors.iter().skip(1) {
                e.add(code, msg.clone(), Some(json!({"status": 400})));
            }
            return Ok(Err(e));
        }
        for key in ["menu-item-xfn", "menu-item-classes"] {
            let joined: Vec<String> = rf_rest::util::array_values(p.get(key).unwrap_or(&Value::Null)).iter().map(to_php_string).collect();
            p.insert(key.into(), json!(joined.join(" ")));
        }
        if s(&p, "menu-item-status") != "publish" {
            p.insert("menu-item-status".into(), json!("draft"));
        }
        if has_filter(ctx, "rest_pre_insert_nav_menu_item") {
            let v = apply_filters(ctx, "rest_pre_insert_nav_menu_item", Value::Object(p), &[request.summary_value()]);
            if let Some(e) = WpError::from_value(&v) {
                return Ok(Err(e));
            }
            return Ok(Ok(obj(v)));
        }
        Ok(Ok(p))
    }

    fn save(&self, ctx: &Ctx, request: &RestRequest, creating: bool) -> RfResult<u64> {
        let prepared = match self.prepare_item_for_database(ctx, request)? {
            Ok(p) => p,
            Err(e) => return wp_err(e),
        };
        let menu_id = rf_rest::util::absint(prepared.get("menu-id").unwrap_or(&Value::Null));
        let db_id = rf_rest::util::absint(prepared.get("menu-item-db-id").unwrap_or(&Value::Null));
        let id = match wp_update_nav_menu_item(ctx, menu_id, db_id, &slash_map(&prepared), false)? {
            Ok(id) => id,
            Err(mut e) => {
                let db_code = if creating { "db_insert_error" } else { "db_update_error" };
                e.add_data(json!({"status": if e.get_error_code() == db_code { 500 } else { 400 }}), None);
                return wp_err(e);
            }
        };
        let item = match self.get_nav_menu_item(ctx, &json!(id))? {
            Ok(i) => i,
            Err(mut e) => {
                e.add_data(json!({"status": 404}), None);
                return wp_err(e);
            }
        };
        do_action(ctx, "rest_insert_nav_menu_item", &[json!(item.post), request.summary_value(), json!(creating)]);
        let schema = self.get_item_schema(ctx);
        if schema.pointer("/properties/meta").is_some_and(truthy)
            && request.isset("meta")
            && let Err(e) = self.inner.meta.update_value(ctx, &request.get_param("meta"), id)?
        {
            return wp_err(e);
        }
        if let Err(e) = self.update_additional_fields_for_object(ctx, &json!(item.post), request)? {
            return wp_err(e);
        }
        request.set_param("context", json!("edit"));
        do_action(ctx, "rest_after_insert_nav_menu_item", &[json!(item.post), request.summary_value(), json!(creating)]);
        Ok(id)
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if request.not_empty("id") {
            return err("rest_post_exists", t(ctx, "Cannot create existing post."), 400);
        }
        let id = self.save(ctx, request, true)?;
        rf_models::posts::insert::wp_after_insert_post(ctx, id, false, None)?;
        let post = rf_models::posts::get_post(ctx, id)?.unwrap_or_default();
        let mut response = self.prepare_item_for_response(ctx, &post, request)?;
        response.set_status(201);
        response.header("Location", rest_url(ctx, &format!("{}/{}/{}", self.namespace(), self.rest_base(), id)), true);
        Ok(response)
    }

    /// `update_item( $request )`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        if let Err(e) = self.get_nav_menu_item(ctx, &request.get_param("id"))? {
            return wp_err(e);
        }
        let before = rf_models::posts::get_post(ctx, rf_rest::util::absint(&request.get_param("id")))?;
        let id = self.save(ctx, request, false)?;
        rf_models::posts::insert::wp_after_insert_post(ctx, id, true, before.as_ref())?;
        let post = rf_models::posts::get_post(ctx, id)?.unwrap_or_default();
        self.prepare_item_for_response(ctx, &post, request)
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let item = match self.get_nav_menu_item(ctx, &request.get_param("id"))? {
            Ok(i) => i,
            Err(e) => return wp_err(e),
        };
        if !truthy(&request.get_param("force")) {
            return err("rest_trash_not_supported", t(ctx, "Menu items do not support trashing. Set '%s' to delete.").replace("%s", "force=true"), 501);
        }
        let previous = self.prepare_item_for_response(ctx, &item.post, request)?;
        if rf_models::posts::delete::wp_delete_post(ctx, item.post.id, true)?.is_none() {
            return err("rest_cannot_delete", t(ctx, "The post cannot be deleted."), 500);
        }
        let response = RestResponse::new(json!({"deleted": true, "previous": previous.get_data()}));
        do_action(ctx, "rest_delete_nav_menu_item", &[json!(item.post), response.to_value(), request.summary_value()]);
        Ok(response)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, post: &Post, request: &RestRequest) -> RfResult<RestResponse> {
        let fields = self.get_fields_for_response(ctx, request);
        let m = wp_setup_nav_menu_item(ctx, post)?;
        let mut data = Map::new();
        if inc(&fields, "id") {
            data.insert("id".into(), json!(post.id));
        }
        if inc(&fields, "title") {
            data.insert("title".into(), json!({}));
        }
        if inc(&fields, "title.raw") {
            set2(&mut data, "title", "raw", json!(m.title));
        }
        if inc(&fields, "title.rendered") {
            let title = apply_filters(ctx, "the_title", json!(m.title), &[json!(post.id)]);
            set2(&mut data, "title", "rendered", title);
        }
        if inc(&fields, "status") {
            data.insert("status".into(), json!(post.post_status));
        }
        if inc(&fields, "url") {
            data.insert("url".into(), m.url.clone());
        }
        if inc(&fields, "attr_title") {
            data.insert("attr_title".into(), json!(m.attr_title));
        }
        if inc(&fields, "description") {
            data.insert("description".into(), json!(m.description));
        }
        if inc(&fields, "type") {
            data.insert("type".into(), json!(m.type_));
        }
        if inc(&fields, "type_label") {
            data.insert("type_label".into(), json!(m.type_label));
        }
        if inc(&fields, "object") {
            data.insert("object".into(), json!(m.object));
        }
        if inc(&fields, "object_id") {
            data.insert("object_id".into(), json!(rf_rest::util::absint(&json!(m.object_id))));
        }
        if inc(&fields, "parent") {
            data.insert("parent".into(), json!(rf_rest::util::int(&json!(m.menu_item_parent))));
        }
        if inc(&fields, "menu_order") {
            data.insert("menu_order".into(), json!(post.menu_order));
        }
        if inc(&fields, "target") {
            data.insert("target".into(), json!(m.target));
        }
        if inc(&fields, "classes") {
            data.insert("classes".into(), Value::Array(m.classes.clone()));
        }
        if inc(&fields, "xfn") {
            let xfn: Vec<String> = m.xfn.split(' ').map(|c| rf_formatting::sanitize::sanitize_html_class(ctx, c, "")).collect();
            data.insert("xfn".into(), json!(xfn));
        }
        if inc(&fields, "invalid") {
            data.insert("invalid".into(), json!(m.invalid));
        }
        if inc(&fields, "meta") {
            data.insert("meta".into(), self.inner.meta.get_value(ctx, post.id)?);
        }
        for tax in rest_taxonomies(ctx, &self.inner.post_type) {
            let base = tax_base(&tax);
            if !inc(&fields, &base) {
                continue;
            }
            let Ok(Some(terms)) = rf_models::terms::get_the_terms(ctx, post.id, &tax.name)? else { continue };
            let ids: Vec<u64> = terms.iter().map(|t| t.term_id).collect();
            if tax.name == "nav_menu" {
                data.insert(base, json!(ids.first().copied().unwrap_or(0)));
            } else {
                data.insert(base, json!(ids));
            }
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let mut links = self.inner.prepare_links(ctx, post)?;
            let oid = rf_rest::util::absint(&json!(m.object_id));
            if oid > 0 {
                let (path, ty) = match m.type_.as_str() {
                    "post_type" => (rf_rest::api::rest_get_route_for_post(ctx, oid), rf_models::posts::get_post(ctx, oid)?.map(|p| p.post_type).unwrap_or_default()),
                    "taxonomy" => (rf_rest::api::rest_get_route_for_term(ctx, oid), rf_models::terms::get_term(ctx, oid, "")?.map(|t| t.taxonomy).unwrap_or_default()),
                    _ => (String::new(), String::new()),
                };
                if !path.is_empty() && !ty.is_empty() {
                    let mut l = Map::new();
                    l.insert("href".into(), json!(rest_url(ctx, &path)));
                    l.insert(m.type_.clone(), json!(ty));
                    l.insert("embeddable".into(), json!(true));
                    links.insert("https://api.w.org/menu-item-object".into(), json!([l]));
                }
            }
            let self_href = links.get("self").and_then(|s| s.get("href")).map(to_php_string).unwrap_or_default();
            response.add_links(&links);
            if !self_href.is_empty() {
                for rel in self.inner.get_available_actions(ctx, post, request) {
                    response.add_link(&rel, &self_href, Map::new());
                }
            }
        }
        Ok(filter_response(ctx, "rest_prepare_nav_menu_item", response, json!(post), request))
    }
}

/// `WP_REST_Menu_Items_Controller` as the parent controller of the native autosaves controller.
pub struct MenuItemsParent(pub Rc<MenuItemsController>);

impl rf_rest::controllers::revisions::ParentController for MenuItemsParent {
    fn get_item_schema(&self, ctx: &Ctx) -> Value {
        RestController::get_item_schema(&*self.0, ctx)
    }
    fn get_endpoint_args_for_item_schema(&self, ctx: &Ctx, method: &str) -> indexmap::IndexMap<String, rf_rest::server::RestArg> {
        self.0.rargs(RestController::get_endpoint_args_for_item_schema(&*self.0, ctx, method))
    }
    fn update_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.0.update_item_permissions_check(ctx, request)
    }
    fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Result<Map<String, Value>, WpError>> {
        self.0.prepare_item_for_database(ctx, request)
    }
}

/// `classes` / `xfn` `sanitize_callback`: `array_map( 'sanitize_html_class', wp_parse_list( $value ) )`.
pub fn sanitize_html_class_list(ctx: &Ctx, value: &Value, _r: &RestRequest, _p: &str) -> RfResult<Value> {
    Ok(Value::Array(
        rf_rest::util::wp_parse_list(value)
            .iter()
            .map(|v| json!(rf_formatting::sanitize::sanitize_html_class(ctx, &to_php_string(v), "")))
            .collect(),
    ))
}

/// `url` `validate_callback` of the menu items schema.
pub fn validate_menu_item_url(ctx: &Ctx, value: &Value, _r: &RestRequest, _p: &str) -> RfResult<Value> {
    let url = to_php_string(value);
    if url.is_empty() || !rf_formatting::escape::sanitize_url(ctx, &url, None).is_empty() {
        return Ok(Value::Bool(true));
    }
    wp_err(WpError::new("rest_invalid_url", t(ctx, "Invalid URL.")))
}
