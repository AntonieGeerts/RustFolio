//! `WP_REST_Application_Passwords_Controller`
//! (class-wp-rest-application-passwords-controller.php).

use crate::api::{
    rest_authorization_required_code, rest_get_authenticated_app_password, rest_is_field_included,
};
use crate::controller::{RestController, SchemaCache, rest_error, wp_err};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{
    CREATABLE, DELETABLE, EDITABLE, READABLE, RestEndpoint, RouteArgs, SchemaCallback,
    args_from_value,
};
use crate::util::tr;
use rf_auth::app_passwords::ApplicationPasswords;
use rf_auth::users::AuthUser;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::capabilities::current_user_can;
use std::rc::Rc;

const REST_BASE: &str = "users/(?P<user_id>(?:[\\d]+|me))/application-passwords";

/// `WP_REST_Application_Passwords_Controller`.
#[derive(Default)]
pub struct ApplicationPasswordsController {
    schema: SchemaCache,
}

impl RestController for ApplicationPasswordsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        REST_BASE.into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "application-password",
            "type": "object",
            "properties": {
                "uuid": {"description": t("The unique identifier for the application password."), "type": "string", "format": "uuid", "context": ["view", "edit", "embed"], "readonly": true},
                "app_id": {"description": t("A UUID provided by the application to uniquely identify it. It is recommended to use an UUID v5 with the URL or DNS namespace."), "type": "string",
                    "oneOf": [{"type": "string", "format": "uuid"}, {"type": "string", "enum": [""]}], "context": ["view", "edit", "embed"]},
                "name": {"description": t("The name of the application password."), "type": "string", "required": true, "context": ["view", "edit", "embed"], "minLength": 1, "pattern": ".*\\S.*"},
                "password": {"description": t("The generated password. Only available after adding an application."), "type": "string", "context": ["edit"], "readonly": true},
                "created": {"description": t("The GMT date the application password was created."), "type": "string", "format": "date-time", "context": ["view", "edit"], "readonly": true},
                "last_used": {"description": t("The GMT date the application password was last used."), "type": ["string", "null"], "format": "date-time", "context": ["view", "edit"], "readonly": true},
                "last_ip": {"description": t("The IP address the application password was last used by."), "type": ["string", "null"], "format": "ip", "context": ["view", "edit"], "readonly": true}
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

fn gm(ts: &Value) -> String {
    chrono::DateTime::from_timestamp(crate::util::int(ts), 0)
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string())
        .unwrap_or_default()
}

impl ApplicationPasswordsController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let schema_cb = {
            let c = self.clone();
            Rc::new(move |ctx: &Ctx| c.get_public_item_schema(ctx)) as SchemaCallback
        };
        let ctx_args = || {
            let mut m = Map::new();
            m.insert(
                "context".into(),
                self.get_context_param(ctx, json!({"default": "view"})),
            );
            Value::Object(m)
        };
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
                .callback(move |ctx, r| c.0.get_items(ctx, r))
                .permission(move |ctx, r| c.1.get_items_permissions_check(ctx, r))
                .args(args_from_value(
                    &Value::Object(self.get_collection_params(ctx)),
                    None,
                )),
            RestEndpoint::new(CREATABLE)
                .callback(move |ctx, r| c.2.create_item(ctx, r))
                .permission(move |ctx, r| c.3.create_item_permissions_check(ctx, r))
                .args(args_from_value(
                    &Value::Object(self.get_endpoint_args_for_item_schema(ctx, CREATABLE)),
                    None,
                )),
            RestEndpoint::new(DELETABLE)
                .callback(move |ctx, r| c.4.delete_items(ctx, r))
                .permission(move |ctx, r| c.5.delete_items_permissions_check(ctx, r)),
        ];
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            &format!("/{REST_BASE}"),
            RouteArgs::new(eps).schema_rc(schema_cb.clone()),
            false,
        );
        let c = (self.clone(), self.clone());
        let eps = vec![
            RestEndpoint::new(READABLE)
                .callback(move |ctx, r| c.0.get_current_item(ctx, r))
                .permission(move |ctx, r| c.1.get_current_item_permissions_check(ctx, r))
                .args_value(ctx_args()),
        ];
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            &format!("/{REST_BASE}/introspect"),
            RouteArgs::new(eps).schema_rc(schema_cb.clone()),
            false,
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
                .args_value(ctx_args()),
            RestEndpoint::new(EDITABLE)
                .callback(move |ctx, r| c.2.update_item(ctx, r))
                .permission(move |ctx, r| c.3.update_item_permissions_check(ctx, r))
                .args(args_from_value(
                    &Value::Object(self.get_endpoint_args_for_item_schema(ctx, EDITABLE)),
                    None,
                )),
            RestEndpoint::new(DELETABLE)
                .callback(move |ctx, r| c.4.delete_item(ctx, r))
                .permission(move |ctx, r| c.5.delete_item_permissions_check(ctx, r)),
        ];
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            &format!("/{REST_BASE}/(?P<uuid>[\\w\\-]+)"),
            RouteArgs::new(eps).schema_rc(schema_cb),
            false,
        );
    }

    fn check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
        cap: &str,
        with_uuid: bool,
        code: &str,
        msg: &str,
    ) -> RfResult<bool> {
        let user = self.get_user(ctx, request)?;
        let mut args = vec![json!(user.id)];
        if with_uuid {
            args.push(request.get_param("uuid"));
        }
        if !current_user_can(ctx, cap, &args) {
            return rest_error(code, tr(ctx, msg), rest_authorization_required_code(ctx));
        }
        Ok(true)
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.check(
            ctx,
            request,
            "list_app_passwords",
            false,
            "rest_cannot_list_application_passwords",
            "Sorry, you are not allowed to list application passwords for this user.",
        )
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, request)?;
        let mut out = Vec::new();
        for p in ApplicationPasswords::get_user_application_passwords(ctx, user.id)? {
            let r = self.prepare_item_for_response(ctx, &p, request)?;
            out.push(self.prepare_response_for_collection(ctx, &r)?);
        }
        Ok(RestResponse::new(Value::Array(out)))
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.check(
            ctx,
            request,
            "read_app_password",
            true,
            "rest_cannot_read_application_password",
            "Sorry, you are not allowed to read this application password.",
        )
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let p = self.get_application_password(ctx, request)?;
        self.prepare_item_for_response(ctx, &p, request)
    }

    /// `create_item_permissions_check( $request )`.
    pub fn create_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        self.check(
            ctx,
            request,
            "create_app_password",
            false,
            "rest_cannot_create_application_passwords",
            "Sorry, you are not allowed to create application passwords for this user.",
        )
    }

    /// `create_item( $request )`.
    pub fn create_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, request)?;
        let prepared = self.prepare_item_for_database(ctx, request)?;
        let (password, created) =
            match ApplicationPasswords::create_new_application_password(ctx, user.id, &prepared)? {
                Ok(r) => r,
                Err(e) => return wp_err(e),
            };
        let uuid = created.get("uuid").map(to_php_string).unwrap_or_default();
        let mut item = ApplicationPasswords::get_user_application_password(ctx, user.id, &uuid)?
            .unwrap_or(Value::Null);
        if let Value::Object(m) = &mut item {
            m.insert(
                "new_password".into(),
                json!(ApplicationPasswords::chunk_password(&password)),
            );
        }
        if let Err(e) = self.update_additional_fields_for_object(ctx, &item, request)? {
            return wp_err(e);
        }
        do_action(
            ctx,
            "rest_after_insert_application_password",
            &[item.clone(), request.summary_value(), json!(true)],
        );
        request.set_param("context", json!("edit"));
        let mut response = self.prepare_item_for_response(ctx, &item, request)?;
        response.set_status(201);
        let href = response
            .get_links()
            .get("self")
            .and_then(|l| l.first())
            .map(|l| l.href.clone())
            .unwrap_or_default();
        response.header("Location", json!(href), true);
        Ok(response)
    }

    /// `update_item_permissions_check( $request )`.
    pub fn update_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        self.check(
            ctx,
            request,
            "edit_app_password",
            true,
            "rest_cannot_edit_application_password",
            "Sorry, you are not allowed to edit this application password.",
        )
    }

    /// `update_item( $request )`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, request)?;
        let item = self.get_application_password(ctx, request)?;
        let prepared = self.prepare_item_for_database(ctx, request)?;
        let uuid = item.get("uuid").map(to_php_string).unwrap_or_default();
        if let Err(e) =
            ApplicationPasswords::update_application_password(ctx, user.id, &uuid, &prepared)?
        {
            return wp_err(e);
        }
        if let Err(e) = self.update_additional_fields_for_object(ctx, &item, request)? {
            return wp_err(e);
        }
        let item = ApplicationPasswords::get_user_application_password(ctx, user.id, &uuid)?
            .unwrap_or(Value::Null);
        do_action(
            ctx,
            "rest_after_insert_application_password",
            &[item.clone(), request.summary_value(), json!(false)],
        );
        request.set_param("context", json!("edit"));
        self.prepare_item_for_response(ctx, &item, request)
    }

    /// `delete_items_permissions_check( $request )`.
    pub fn delete_items_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        self.check(
            ctx,
            request,
            "delete_app_passwords",
            false,
            "rest_cannot_delete_application_passwords",
            "Sorry, you are not allowed to delete application passwords for this user.",
        )
    }

    /// `delete_items( $request )`.
    pub fn delete_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, request)?;
        match ApplicationPasswords::delete_all_application_passwords(ctx, user.id)? {
            Ok(n) => Ok(RestResponse::new(json!({"deleted": true, "count": n}))),
            Err(e) => wp_err(e),
        }
    }

    /// `delete_item_permissions_check( $request )`.
    pub fn delete_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        self.check(
            ctx,
            request,
            "delete_app_password",
            true,
            "rest_cannot_delete_application_password",
            "Sorry, you are not allowed to delete this application password.",
        )
    }

    /// `delete_item( $request )`.
    pub fn delete_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, request)?;
        let p = self.get_application_password(ctx, request)?;
        request.set_param("context", json!("edit"));
        let previous = self.prepare_item_for_response(ctx, &p, request)?;
        let uuid = p.get("uuid").map(to_php_string).unwrap_or_default();
        if let Err(e) = ApplicationPasswords::delete_application_password(ctx, user.id, &uuid)? {
            return wp_err(e);
        }
        Ok(RestResponse::new(
            json!({"deleted": true, "previous": previous.get_data()}),
        ))
    }

    /// `get_current_item_permissions_check( $request )`.
    pub fn get_current_item_permissions_check(
        &self,
        ctx: &Ctx,
        request: &RestRequest,
    ) -> RfResult<bool> {
        let user = self.get_user(ctx, request)?;
        if ctx.current_user_id() != user.id {
            return rest_error(
                "rest_cannot_introspect_app_password_for_non_authenticated_user",
                tr(
                    ctx,
                    "The authenticated application password can only be introspected for the current user.",
                ),
                rest_authorization_required_code(ctx),
            );
        }
        Ok(true)
    }

    /// `get_current_item( $request )`.
    pub fn get_current_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, request)?;
        let Some(uuid) = rest_get_authenticated_app_password(ctx).filter(|u| !u.is_empty()) else {
            return rest_error(
                "rest_no_authenticated_app_password",
                tr(ctx, "Cannot introspect application password."),
                404,
            );
        };
        let Some(p) = ApplicationPasswords::get_user_application_password(ctx, user.id, &uuid)?
        else {
            return rest_error(
                "rest_application_password_not_found",
                tr(ctx, "Application password not found."),
                500,
            );
        };
        self.prepare_item_for_response(ctx, &p, request)
    }

    /// `prepare_item_for_database( $request )`.
    pub fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Value> {
        let mut p = Map::new();
        p.insert("name".into(), request.get_param("name"));
        if truthy(&request.get_param("app_id")) && !truthy(&request.get_param("uuid")) {
            p.insert("app_id".into(), request.get_param("app_id"));
        }
        let mut v = Value::Object(p);
        if has_filter(ctx, "rest_pre_insert_application_password") {
            v = apply_filters(
                ctx,
                "rest_pre_insert_application_password",
                v,
                &[request.summary_value()],
            );
            if let Some(e) = rf_auth::users::wp_error_from_value(&v) {
                return wp_err(e);
            }
        }
        Ok(v)
    }

    /// `prepare_item_for_response( $item, $request )`.
    pub fn prepare_item_for_response(
        &self,
        ctx: &Ctx,
        item: &Value,
        request: &RestRequest,
    ) -> RfResult<RestResponse> {
        let user = self.get_user(ctx, request)?;
        let fields = self.get_fields_for_response(ctx, request);
        let g = |k: &str| item.get(k).cloned().unwrap_or(Value::Null);
        let mut data = Map::new();
        data.insert("uuid".into(), g("uuid"));
        data.insert(
            "app_id".into(),
            if truthy(&g("app_id")) {
                g("app_id")
            } else {
                json!("")
            },
        );
        data.insert("name".into(), g("name"));
        data.insert("created".into(), json!(gm(&g("created"))));
        data.insert(
            "last_used".into(),
            if truthy(&g("last_used")) {
                json!(gm(&g("last_used")))
            } else {
                Value::Null
            },
        );
        data.insert(
            "last_ip".into(),
            if truthy(&g("last_ip")) {
                g("last_ip")
            } else {
                Value::Null
            },
        );
        if let Some(np) = item.get("new_password").filter(|v| !v.is_null()) {
            data.insert("password".into(), np.clone());
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &request.param_str("context"));
        let mut response = RestResponse::new(data);
        if rest_is_field_included("_links", &fields) || rest_is_field_included("_embedded", &fields)
        {
            let href = rf_core::links::rest_url(
                ctx,
                &format!(
                    "wp/v2/users/{}/application-passwords/{}",
                    user.id,
                    to_php_string(&g("uuid"))
                ),
            );
            response.add_link("self", &href, Map::new());
        }
        if has_filter(ctx, "rest_prepare_application_password") {
            let v = apply_filters(
                ctx,
                "rest_prepare_application_password",
                response.to_value(),
                &[item.clone(), request.summary_value()],
            );
            response.update_from_value(v);
        }
        Ok(response)
    }

    /// `get_user( $request )`.
    pub fn get_user(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<AuthUser> {
        if !rf_auth::app_passwords::wp_is_application_passwords_available(ctx) {
            return rest_error(
                "application_passwords_disabled",
                tr(ctx, "Application passwords are not available."),
                501,
            );
        }
        let err = || rest_error("rest_user_invalid_id", tr(ctx, "Invalid user ID."), 404);
        let id = request.get_param("user_id");
        let user = if id == json!("me") {
            if !ctx.is_user_logged_in() {
                return rest_error(
                    "rest_not_logged_in",
                    tr(ctx, "You are not currently logged in."),
                    401,
                );
            }
            rf_auth::users::get_userdata(ctx, ctx.current_user_id())?
        } else {
            let id = crate::util::int(&id);
            if id <= 0 {
                return err();
            }
            rf_auth::users::get_userdata(ctx, id as u64)?
        };
        let Some(user) = user.filter(|u| u.exists()) else {
            return err();
        };
        if !rf_auth::app_passwords::wp_is_application_passwords_available_for_user(ctx, &user) {
            return rest_error(
                "application_passwords_disabled_for_user",
                tr(
                    ctx,
                    "Application passwords are not available for your account. Please contact the site administrator for assistance.",
                ),
                501,
            );
        }
        Ok(user)
    }

    /// `get_application_password( $request )`.
    pub fn get_application_password(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Value> {
        let user = self.get_user(ctx, request)?;
        match ApplicationPasswords::get_user_application_password(
            ctx,
            user.id,
            &request.param_str("uuid"),
        )? {
            Some(p) => Ok(p),
            None => rest_error(
                "rest_application_password_not_found",
                tr(ctx, "Application password not found."),
                404,
            ),
        }
    }
}
