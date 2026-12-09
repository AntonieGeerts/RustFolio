//! `WP_REST_Autosaves_Controller` (class-wp-rest-autosaves-controller.php).

use crate::api::rest_authorization_required_code;
use crate::controller::{RestController, SchemaCache, context_of, rest_error, wp_err};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{
    CREATABLE, EDITABLE, READABLE, RestEndpoint, RouteArgs, SchemaCallback, args_from_value,
};
use crate::util::{int, post_hook_value, to_map, tr};
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::Post;
use rf_models::capabilities::current_user_can;
use std::rc::Rc;

use super::revisions::{ParentController, RevisionsController};

/// `WP_REST_Autosaves_Controller`.
pub struct AutosavesController {
    /// `$parent_post_type`.
    pub parent_post_type: String,
    /// `$parent_controller`.
    pub parent_controller: Rc<dyn ParentController>,
    /// `$revisions_controller`.
    pub revisions_controller: Rc<RevisionsController>,
    /// `$parent_base`.
    pub parent_base: String,
    /// `$namespace`.
    pub namespace: String,
    schema: SchemaCache,
}

/// `define( 'DOING_AUTOSAVE', true )` for the rest of the request (`Ctx::define`):
/// `wp_save_post_revision()` (rf-models) then returns early. A no-op when already defined.
pub fn define_doing_autosave(ctx: &Ctx) {
    ctx.define("DOING_AUTOSAVE", Value::Bool(true));
}

/// `wp_check_post_lock( $post )` (wp-admin/includes/post.php): the user id holding the
/// lock, `None` for `false`.
pub fn wp_check_post_lock(ctx: &Ctx, post_id: u64) -> RfResult<Option<u64>> {
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
        return Ok(None);
    };
    let lock = rf_models::meta::get_post_meta(ctx, post.id, "_edit_lock", true)?;
    if !truthy(&lock) {
        return Ok(None);
    }
    let lock = to_php_string(&lock);
    let mut parts = lock.split(':');
    let time = parts.next().unwrap_or("").to_string();
    let user = match parts.next() {
        Some(u) => int(&json!(u)),
        None => int(&rf_models::meta::get_post_meta(
            ctx,
            post.id,
            "_edit_last",
            true,
        )?),
    };
    if user <= 0 || rf_models::users::get_userdata(ctx, user as u64)?.is_none() {
        return Ok(None);
    }
    let window = rf_core::hooks::apply_filters_i64(ctx, "wp_check_post_lock_window", 150, &[]);
    let time_n = int(&json!(time));
    let now = chrono::Utc::now().timestamp();
    if truthy(&json!(time)) && time_n > now - window && ctx.current_user_id() != user as u64 {
        return Ok(Some(user as u64));
    }
    Ok(None)
}

impl RestController for AutosavesController {
    fn namespace(&self) -> String {
        self.namespace.clone()
    }
    fn rest_base(&self) -> String {
        "autosaves".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut schema = self.revisions_controller.get_item_schema(ctx);
        schema["properties"]["preview_link"] = json!({
            "description": tr(ctx, "Preview link for the post."), "type": "string", "format": "uri",
            "context": ["edit"], "readonly": true
        });
        schema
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

impl AutosavesController {
    /// `new WP_REST_Autosaves_Controller( $parent_post_type )`. The revisions controller is
    /// the native one (a bridged `revisions_rest_controller_class` is not consulted).
    pub fn new(ctx: &Ctx, parent_post_type: &str) -> AutosavesController {
        let revisions_controller = Rc::new(RevisionsController::new(ctx, parent_post_type));
        AutosavesController {
            parent_post_type: parent_post_type.to_string(),
            parent_controller: revisions_controller.parent_controller.clone(),
            parent_base: revisions_controller.parent_base.clone(),
            namespace: revisions_controller.namespace.clone(),
            revisions_controller,
            schema: SchemaCache::default(),
        }
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema_cb = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as SchemaCallback
        };
        let parent_arg = json!({"description": tr(ctx, "The ID for the parent of the autosave."), "type": "integer"});
        let c = (self.clone(), self.clone(), self.clone(), self.clone());
        let eps = vec![
            RestEndpoint::new(READABLE)
                .callback(move |ctx, r| c.0.get_items(ctx, r))
                .permission(move |ctx, r| c.1.get_items_permissions_check(ctx, r))
                .args(args_from_value(
                    &Value::Object(self.get_collection_params(ctx)),
                    None,
                )),
            RestEndpoint::new(CREATABLE)
                .callback(move |ctx, r| c.2.create_item(ctx, r))
                .permission(move |ctx, r| c.3.create_item_permissions_check(ctx, r))
                .args(
                    self.parent_controller
                        .get_endpoint_args_for_item_schema(ctx, EDITABLE),
                ),
        ];
        let mut ra = RouteArgs::new(eps).schema_rc(schema_cb.clone());
        ra.args = args_from_value(&json!({"parent": parent_arg}), None);
        crate::api::register_rest_route(
            ctx,
            &self.namespace,
            &format!("/{}/(?P<id>[\\d]+)/autosaves", self.parent_base),
            ra,
            false,
        );

        let (c1, c2) = (self.clone(), self.revisions_controller.clone());
        let ep = RestEndpoint::new(READABLE)
            .callback(move |ctx, r| c1.get_item(ctx, r))
            .permission(move |ctx, r| c2.get_item_permissions_check(ctx, r))
            .args_value(
                json!({"context": self.get_context_param(ctx, json!({"default": "view"}))}),
            );
        let mut ra = RouteArgs::new(vec![ep]).schema_rc(schema_cb);
        ra.args = args_from_value(
            &json!({"parent": parent_arg, "id": {"description": tr(ctx, "The ID for the autosave."), "type": "integer"}}),
            None,
        );
        crate::api::register_rest_route(
            ctx,
            &self.namespace,
            &format!(
                "/{}/(?P<parent>[\\d]+)/autosaves/(?P<id>[\\d]+)",
                self.parent_base
            ),
            ra,
            false,
        );
    }

    /// `get_parent( $parent_id )`.
    pub fn get_parent(&self, ctx: &Ctx, parent_id: &Value) -> RfResult<Post> {
        self.revisions_controller.get_parent(ctx, parent_id)
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let parent = self.get_parent(ctx, &request.get_param("id"))?;
        if !current_user_can(ctx, "edit_post", &[json!(parent.id)]) {
            return rest_error(
                "rest_cannot_read",
                tr(
                    ctx,
                    "Sorry, you are not allowed to view autosaves of this post.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `create_item_permissions_check( $request )`.
    pub fn create_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        if !truthy(&request.get_param("id")) {
            return rest_error("rest_post_invalid_id", tr(ctx, "Invalid item ID."), 404);
        }
        self.parent_controller
            .update_item_permissions_check(ctx, request)
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        define_doing_autosave(ctx);
        let post = self.get_parent(ctx, &request.get_param("id"))?;
        let mut prepared = match self
            .parent_controller
            .prepare_item_for_database(ctx, request)?
        {
            Ok(p) => p,
            Err(e) => return wp_err(e),
        };
        prepared.insert("ID".into(), json!(post.id));
        let user_id = ctx.current_user_id();
        let lock_active = wp_check_post_lock(ctx, post.id)?.is_some();
        let is_draft = post.post_status == "draft" || post.post_status == "auto-draft";
        let can_update_author_draft = is_draft && post.post_author == user_id;
        let autosave_id = if !lock_active && can_update_author_draft {
            // Draft by the current author: update the post itself.
            match rf_models::posts::wp_update_post(ctx, &Value::Object(prepared), true)? {
                Ok(id) => id,
                Err(e) => return wp_err(e),
            }
        } else {
            let meta = to_map(&request.get_param("meta"));
            match self.create_post_autosave(ctx, prepared, &meta)? {
                Ok(id) => id,
                Err(e) => return wp_err(e),
            }
        };
        let autosave = rf_models::posts::get_post(ctx, autosave_id)?;
        request.set_param("context", json!("edit"));
        match autosave {
            Some(a) => self.prepare_item_for_response(ctx, &a, request),
            // PHP would fail on `null`; report the missing post.
            None => rest_error("rest_post_invalid_id", tr(ctx, "Invalid post ID."), 404),
        }
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let parent_id = int(&request.get_param("parent"));
        if parent_id <= 0 {
            return rest_error(
                "rest_post_invalid_id",
                tr(ctx, "Invalid post parent ID."),
                404,
            );
        }
        let Some(autosave) = rf_models::revisions::wp_get_post_autosave(ctx, parent_id as u64, 0)?
        else {
            return rest_error(
                "rest_post_no_autosave",
                tr(ctx, "There is no autosave revision for this post."),
                404,
            );
        };
        self.prepare_item_for_response(ctx, &autosave, request)
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let parent = self.get_parent(ctx, &request.get_param("id"))?;
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        let revisions = rf_models::revisions::wp_get_post_revisions(
            ctx,
            parent.id,
            &json!({"check_enabled": false}),
        )?;
        let mut data = Vec::new();
        let needle = format!("{}-autosave", parent.id);
        for revision in revisions.values() {
            if revision.post_name.contains(&needle) {
                let r = self.prepare_item_for_response(ctx, revision, request)?;
                data.push(self.prepare_response_for_collection(ctx, &r)?);
            }
        }
        Ok(RestResponse::new(Value::Array(data)))
    }

    /// `create_post_autosave( $post_data, $meta )`: the autosave id (`0` when
    /// `wp_update_post()` failed), or a `WP_Error`.
    pub fn create_post_autosave(
        &self,
        ctx: &Ctx,
        post_data: Map<String, Value>,
        meta: &Map<String, Value>,
    ) -> RfResult<Result<u64, rf_core::WpError>> {
        let post_id = post_data.get("ID").map(int).unwrap_or(0).max(0) as u64;
        let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
            // get_post() returned null: PHP goes on with `$post->field` = null.
            return Ok(Err(rf_core::WpError::new(
                "invalid_post",
                tr(ctx, "Invalid post ID."),
            )));
        };
        let mut is_different = false;
        let mut new_autosave = rf_models::revisions::_wp_post_revision_data(ctx, &post_data, true);
        let pv = post.to_value();
        let fields = rf_models::revisions::_wp_post_revision_fields(ctx, &pv);
        for field in new_autosave.keys().filter(|k| fields.contains_key(*k)) {
            let new =
                rf_models::revisions::normalize_whitespace(&to_php_string(&new_autosave[field]));
            let old = rf_models::revisions::normalize_whitespace(
                &pv.get(field).map(to_php_string).unwrap_or_default(),
            );
            if new != old {
                is_different = true;
                break;
            }
        }
        let mut revisioned_meta_keys = Vec::new();
        if !meta.is_empty() {
            revisioned_meta_keys =
                rf_models::revisions::wp_post_revision_meta_keys(ctx, &post.post_type);
            for key in &revisioned_meta_keys {
                let old = rf_models::meta::get_metadata_raw(ctx, "post", post_id, key, true)?
                    .unwrap_or(Value::Null);
                let new = meta
                    .get(key)
                    .filter(|v| !v.is_null())
                    .cloned()
                    .unwrap_or(json!(""));
                if new != old {
                    is_different = true;
                    break;
                }
            }
        }
        let user_id = ctx.current_user_id();
        let old_autosave = rf_models::revisions::wp_get_post_autosave(ctx, post_id, user_id)?;
        if let Some(old) = &old_autosave
            && !is_different
        {
            return Ok(Ok(old.id));
        }
        let revision_id = if let Some(old) = &old_autosave {
            new_autosave.insert("ID".into(), json!(old.id));
            new_autosave.insert("post_author".into(), json!(user_id));
            do_action(
                ctx,
                "wp_creating_autosave",
                &[Value::Object(new_autosave.clone()), json!(true)],
            );
            // wp_update_post() without `$wp_error`: 0 on failure.
            rf_models::posts::wp_update_post(ctx, &Value::Object(new_autosave), true)?.unwrap_or(0)
        } else {
            // _wp_put_post_revision( $post_data, true ) with the array as given.
            if post_data.get("post_type").and_then(Value::as_str) == Some("revision") {
                return Ok(Err(rf_core::WpError::new(
                    "post_type",
                    tr(ctx, "Cannot create a revision of a revision"),
                )));
            }
            let data = rf_models::revisions::_wp_post_revision_data(ctx, &post_data, true);
            let parent = data.get("post_parent").cloned().unwrap_or(json!(0));
            match rf_models::posts::wp_insert_post(ctx, &Value::Object(data), true)? {
                Ok(id) => {
                    if id > 0 {
                        do_action(ctx, "_wp_put_post_revision", &[json!(id), parent]);
                    }
                    id
                }
                Err(e) => return Ok(Err(e)),
            }
        };
        if revision_id == 0 {
            return Ok(Ok(0));
        }
        if !meta.is_empty() {
            for key in &revisioned_meta_keys {
                if let Some(v) = meta.get(key).filter(|v| !v.is_null()) {
                    rf_models::meta::update_metadata(
                        ctx,
                        "post",
                        revision_id,
                        key,
                        v.clone(),
                        &Value::Null,
                    )?;
                }
            }
        }
        Ok(Ok(revision_id))
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        post: &Post,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let filter = |mut r: RestResponse| -> RestResponse {
            if has_filter(ctx, "rest_prepare_autosave") {
                let v = apply_filters(
                    ctx,
                    "rest_prepare_autosave",
                    r.to_value(),
                    &[post_hook_value(post), request.summary_value()],
                );
                r.update_from_value(v);
            }
            r
        };
        if request.is_method("HEAD") {
            return Ok(filter(RestResponse::new(json!([]))));
        }
        let mut response = self
            .revisions_controller
            .prepare_item_for_response(ctx, post, request)?;
        let fields = self.get_fields_for_response(ctx, request);
        if fields.iter().any(|f| f == "preview_link") {
            let parent_id = rf_models::revisions::wp_is_post_autosave(ctx, post.id)?;
            let preview_post_id = parent_id.unwrap_or(post.id);
            let mut args = Map::new();
            if let Some(pid) = parent_id {
                args.insert("preview_id".into(), json!(pid));
                args.insert(
                    "preview_nonce".into(),
                    json!(rf_auth::nonces::wp_create_nonce(
                        ctx,
                        &format!("post_preview_{pid}")
                    )),
                );
            }
            let link = match rf_models::posts::get_post(ctx, preview_post_id)? {
                Some(p) => json!(crate::bridges::get_preview_post_link(ctx, &p, &args)?),
                None => Value::Null,
            };
            if let Value::Object(m) = &mut response.data {
                m.insert("preview_link".into(), link);
            } else if response.data.as_array().is_some_and(|a| a.is_empty()) {
                response.data = json!({"preview_link": link});
            }
        }
        let context = context_of(request);
        let data = self.add_additional_fields_to_object(ctx, response.data.clone(), request)?;
        response.data = self.filter_response_by_context(ctx, data, &context);
        Ok(filter(response))
    }
}
