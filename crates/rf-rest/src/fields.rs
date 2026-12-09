//! Additional REST fields (`register_rest_field()`, `$wp_rest_additional_fields`) and
//! `WP_REST_Meta_Fields` with its post/term/user/comment subclasses
//! (wp-includes/rest-api/fields/*).

use crate::request::RestRequest;
use crate::schema::{
    rest_default_additional_properties_to_false, rest_sanitize_value_from_schema,
    rest_validate_value_from_schema,
};
use crate::util::{array_values, to_map, tr};
use indexmap::IndexMap;
use rf_core::php::{maybe_serialize, to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use std::rc::Rc;
use std::sync::Arc;

/// `get_callback( $prepared, $field_name, $request, $object_type )`.
pub type FieldGetCallback = Rc<dyn Fn(&Ctx, &Value, &str, &RestRequest, &str) -> RfResult<Value>>;
/// `update_callback( $value, $object, $field_name, $request, $object_type )`; the object is
/// passed as its hook value (e.g. `WP_Post` properties).
pub type FieldUpdateCallback =
    Rc<dyn Fn(&Ctx, &Value, &Value, &str, &RestRequest, &str) -> RfResult<Result<(), WpError>>>;

/// Thread-safe variants for boot-time registration.
pub type FieldGetCallbackBoot =
    Arc<dyn Fn(&Ctx, &Value, &str, &RestRequest, &str) -> RfResult<Value> + Send + Sync>;
pub type FieldUpdateCallbackBoot = Arc<
    dyn Fn(&Ctx, &Value, &Value, &str, &RestRequest, &str) -> RfResult<Result<(), WpError>>
        + Send
        + Sync,
>;

/// `register_rest_field()` args.
#[derive(Clone, Default)]
pub struct RestFieldArgs {
    pub get_callback: Option<FieldGetCallback>,
    pub update_callback: Option<FieldUpdateCallback>,
    /// `schema` (`None` = PHP `null`).
    pub schema: Option<Value>,
}

/// Boot-time `register_rest_field()` args.
#[derive(Clone, Default)]
pub struct RestFieldArgsBoot {
    pub get_callback: Option<FieldGetCallbackBoot>,
    pub update_callback: Option<FieldUpdateCallbackBoot>,
    pub schema: Option<Value>,
}

/// Boot registry of additional fields (object type → field → args).
#[derive(Default)]
pub struct RestFieldRegistry {
    pub fields: IndexMap<String, IndexMap<String, RestFieldArgsBoot>>,
}

/// Per-request additional fields (`$wp_rest_additional_fields`).
#[derive(Default)]
pub struct AdditionalFields {
    pub fields: IndexMap<String, IndexMap<String, RestFieldArgs>>,
}

/// `register_rest_field( $object_type, $attribute, $args )` at request time (e.g. in a
/// `rest_api_init` action).
pub fn register_rest_field(ctx: &Ctx, object_types: &[&str], attribute: &str, args: RestFieldArgs) {
    let st = ctx.st::<AdditionalFields>();
    let mut st = st.borrow_mut();
    for t in object_types {
        st.fields
            .entry((*t).to_string())
            .or_default()
            .insert(attribute.to_string(), args.clone());
    }
}

/// `register_rest_field()` at boot.
pub fn register_rest_field_boot(
    b: &mut rf_core::AppBuilder,
    object_types: &[&str],
    attribute: &str,
    args: RestFieldArgsBoot,
) {
    let reg = b.registry::<RestFieldRegistry>();
    for t in object_types {
        reg.fields
            .entry((*t).to_string())
            .or_default()
            .insert(attribute.to_string(), args.clone());
    }
}

/// The additional fields of an object type (boot registrations, then request ones).
pub fn get_additional_fields(ctx: &Ctx, object_type: &str) -> IndexMap<String, RestFieldArgs> {
    let mut out: IndexMap<String, RestFieldArgs> = IndexMap::new();
    if let Some(reg) = ctx.reg::<RestFieldRegistry>()
        && let Some(f) = reg.fields.get(object_type)
    {
        for (name, a) in f {
            let get = a
                .get_callback
                .clone()
                .map(|g| -> FieldGetCallback { Rc::new(move |c, d, n, r, t| g(c, d, n, r, t)) });
            let upd = a.update_callback.clone().map(|u| -> FieldUpdateCallback {
                Rc::new(move |c, v, o, n, r, t| u(c, v, o, n, r, t))
            });
            out.insert(
                name.clone(),
                RestFieldArgs {
                    get_callback: get,
                    update_callback: upd,
                    schema: a.schema.clone(),
                },
            );
        }
    }
    if let Some(f) = ctx
        .st::<AdditionalFields>()
        .borrow()
        .fields
        .get(object_type)
    {
        for (name, a) in f {
            out.insert(name.clone(), a.clone());
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// WP_REST_Meta_Fields
// ---------------------------------------------------------------------------------------

/// One registered REST meta field (`get_registered_fields()` entry).
#[derive(Debug, Clone)]
pub struct MetaFieldArgs {
    pub name: String,
    pub single: bool,
    pub r#type: Value,
    pub schema: Value,
    /// The registered meta `type` (for `is_meta_value_same_as_stored_value`).
    pub meta_type: String,
}

/// `WP_REST_Meta_Fields` (`WP_REST_Post_Meta_Fields`, `WP_REST_Term_Meta_Fields`,
/// `WP_REST_User_Meta_Fields`, `WP_REST_Comment_Meta_Fields`).
#[derive(Debug, Clone)]
pub struct MetaFields {
    /// `get_meta_type()`: `post`, `term`, `user`, `comment`.
    pub meta_type: String,
    /// `get_meta_subtype()`: post type / taxonomy, `''` otherwise.
    pub meta_subtype: String,
    /// `get_rest_field_type()`.
    pub rest_field_type: String,
}

impl MetaFields {
    /// `new WP_REST_Post_Meta_Fields( $post_type )`.
    pub fn post(post_type: &str) -> MetaFields {
        MetaFields {
            meta_type: "post".into(),
            meta_subtype: post_type.into(),
            rest_field_type: post_type.into(),
        }
    }
    /// `new WP_REST_Term_Meta_Fields( $taxonomy )` (rest field type `post_tag` for tags).
    pub fn term(taxonomy: &str) -> MetaFields {
        let rft = if taxonomy == "post_tag" {
            "tag".to_string()
        } else {
            taxonomy.to_string()
        };
        MetaFields {
            meta_type: "term".into(),
            meta_subtype: taxonomy.into(),
            rest_field_type: rft,
        }
    }
    /// `new WP_REST_User_Meta_Fields()`.
    pub fn user() -> MetaFields {
        MetaFields {
            meta_type: "user".into(),
            meta_subtype: String::new(),
            rest_field_type: "user".into(),
        }
    }
    /// `new WP_REST_Comment_Meta_Fields()`.
    pub fn comment() -> MetaFields {
        MetaFields {
            meta_type: "comment".into(),
            meta_subtype: String::new(),
            rest_field_type: "comment".into(),
        }
    }

    /// `get_empty_value_for_type( $type )`.
    pub fn get_empty_value_for_type(ty: &str) -> Value {
        match ty {
            "string" => json!(""),
            "boolean" => json!(false),
            "integer" => json!(0),
            "number" => crate::util::float_value(0.0),
            "array" | "object" => json!([]),
            _ => Value::Null,
        }
    }

    /// `get_registered_fields()`.
    pub fn get_registered_fields(&self, ctx: &Ctx) -> IndexMap<String, MetaFieldArgs> {
        let mut keys = rf_models::meta::get_registered_meta_keys(ctx, &self.meta_type, "");
        if !self.meta_subtype.is_empty() {
            for (k, v) in
                rf_models::meta::get_registered_meta_keys(ctx, &self.meta_type, &self.meta_subtype)
            {
                keys.insert(k, v);
            }
        }
        let mut out = IndexMap::new();
        for (name, args) in keys {
            if !truthy(&args.show_in_rest) {
                continue;
            }
            let rest_args = if args.show_in_rest.is_object() {
                to_map(&args.show_in_rest)
            } else {
                Map::new()
            };
            let default_type = if args.r#type.is_empty() {
                Value::Null
            } else {
                json!(args.r#type)
            };
            let mut ra = Map::new();
            ra.insert("name".into(), json!(name));
            ra.insert("single".into(), json!(args.single));
            ra.insert("type".into(), default_type.clone());
            ra.insert("schema".into(), json!([]));
            for (k, v) in rest_args {
                ra.insert(k, v);
            }
            let mut schema = Map::new();
            schema.insert("type".into(), default_type);
            schema.insert("title".into(), json!(args.label));
            schema.insert("description".into(), json!(args.description));
            schema.insert(
                "default".into(),
                if args.has_default {
                    args.default.clone()
                } else {
                    Value::Null
                },
            );
            for (k, v) in to_map(ra.get("schema").unwrap_or(&Value::Null)) {
                schema.insert(k, v);
            }
            let mut ty = ra
                .get("type")
                .filter(|v| truthy(v))
                .cloned()
                .unwrap_or(Value::Null);
            if let Some(t) = schema.get("type").filter(|v| truthy(v)) {
                ty = t.clone();
            }
            if schema.get("default").is_none_or(Value::is_null) {
                schema.insert(
                    "default".into(),
                    Self::get_empty_value_for_type(&to_php_string(&ty)),
                );
            }
            let mut schema = rest_default_additional_properties_to_false(&Value::Object(schema));
            let tys = to_php_string(&ty);
            if !["string", "boolean", "integer", "number", "array", "object"]
                .contains(&tys.as_str())
                || ty.is_null()
            {
                continue;
            }
            let single = ra.get("single").is_some_and(truthy);
            if !single {
                schema = json!({"type": "array", "items": schema});
            }
            let n = ra.get("name").map(to_php_string).unwrap_or(name.clone());
            out.insert(
                name.clone(),
                MetaFieldArgs {
                    name: n,
                    single,
                    r#type: ty,
                    schema,
                    meta_type: args.r#type.clone(),
                },
            );
        }
        out
    }

    /// `get_field_schema()` (the `meta` property of the item schema). The
    /// `validate_callback` is named `WP_REST_Meta_Fields::check_meta_is_array`.
    pub fn get_field_schema(&self, ctx: &Ctx) -> Value {
        let fields = self.get_registered_fields(ctx);
        let mut props = Map::new();
        for a in fields.values() {
            props.insert(a.name.clone(), a.schema.clone());
        }
        json!({
            "description": tr(ctx, "Meta fields."),
            "type": "object",
            "context": ["view", "edit"],
            "properties": if props.is_empty() { json!([]) } else { Value::Object(props) },
            "arg_options": {
                "sanitize_callback": null,
                "validate_callback": "WP_REST_Meta_Fields::check_meta_is_array",
            },
        })
    }

    /// `check_meta_is_array( $value, $request, $param )`.
    pub fn check_meta_is_array(value: &Value) -> Value {
        if !matches!(value, Value::Object(_) | Value::Array(_)) {
            return Value::Bool(false);
        }
        value.clone()
    }

    /// `prepare_value( $value, $request, $args )`.
    pub fn prepare_value(ctx: &Ctx, value: Value, args: &MetaFieldArgs) -> Value {
        let schema = if args.single {
            args.schema.clone()
        } else {
            args.schema.get("items").cloned().unwrap_or(Value::Null)
        };
        let st = schema.get("type").map(to_php_string).unwrap_or_default();
        let mut value = value;
        if value == json!("") && ["boolean", "integer", "number"].contains(&st.as_str()) {
            value = Self::get_empty_value_for_type(&st);
        }
        if rest_validate_value_from_schema(ctx, &value, &schema, "").is_err() {
            return Value::Null;
        }
        rest_sanitize_value_from_schema(ctx, &value, &schema, "").unwrap_or(Value::Null)
    }

    /// `get_value( $object_id, $request )`.
    pub fn get_value(&self, ctx: &Ctx, object_id: u64) -> RfResult<Value> {
        let fields = self.get_registered_fields(ctx);
        let mut response = Map::new();
        for (meta_key, args) in &fields {
            let all =
                rf_models::meta::get_metadata(ctx, &self.meta_type, object_id, meta_key, false)?;
            let all_values = array_values(&all);
            let value = if args.single {
                let v = if !truthy(&all) || all_values.is_empty() {
                    args.schema.get("default").cloned().unwrap_or(Value::Null)
                } else {
                    all_values[0].clone()
                };
                Self::prepare_value(ctx, v, args)
            } else {
                Value::Array(
                    all_values
                        .into_iter()
                        .map(|row| Self::prepare_value(ctx, row, args))
                        .collect(),
                )
            };
            response.insert(args.name.clone(), value);
        }
        Ok(if response.is_empty() {
            json!([])
        } else {
            Value::Object(response)
        })
    }

    /// `update_value( $meta, $object_id )`.
    pub fn update_value(
        &self,
        ctx: &Ctx,
        meta: &Value,
        object_id: u64,
    ) -> RfResult<Result<(), WpError>> {
        let fields = self.get_registered_fields(ctx);
        let meta = to_map(meta);
        let mut error = WpError::default();
        for (meta_key, args) in &fields {
            let name = &args.name;
            let Some(value) = meta.get(name) else {
                continue;
            };
            let empty_list = matches!(value, Value::Array(a) if a.is_empty())
                || matches!(value, Value::Object(o) if o.is_empty());
            if value.is_null() || (empty_list && !args.single) {
                if args.single {
                    let current = rf_models::meta::get_metadata(
                        ctx,
                        &self.meta_type,
                        object_id,
                        meta_key,
                        true,
                    )?;
                    if rest_validate_value_from_schema(ctx, &current, &args.schema, "").is_err() {
                        crate::util::wp_error_add(
                            &mut error,
                            "rest_invalid_stored_value",
                            crate::util::sprintf(
                                &tr(ctx, "The %s property has an invalid stored value, and cannot be updated to null."),
                                &[name],
                            ),
                            Some(json!({"status": 500})),
                        );
                        continue;
                    }
                }
                if let Err(e) = self.delete_meta_value(ctx, object_id, meta_key, name)? {
                    crate::util::wp_error_merge_from(&mut error, &e);
                }
                continue;
            }
            if !args.single
                && matches!(value, Value::Array(_) | Value::Object(_))
                && array_values(value).iter().any(Value::is_null)
            {
                crate::util::wp_error_add(
                    &mut error,
                    "rest_invalid_stored_value",
                    crate::util::sprintf(&tr(ctx, "The %s property has an invalid stored value, and cannot be updated to null."), &[name]),
                    Some(json!({"status": 500})),
                );
                continue;
            }
            if let Err(mut e) =
                rest_validate_value_from_schema(ctx, value, &args.schema, &format!("meta.{name}"))
            {
                crate::util::wp_error_add_data(&mut e, json!({"status": 400}), None);
                crate::util::wp_error_merge_from(&mut error, &e);
                continue;
            }
            let value = rest_sanitize_value_from_schema(ctx, value, &args.schema, "")
                .unwrap_or(Value::Null);
            let result = if args.single {
                self.update_meta_value(ctx, object_id, meta_key, name, value)?
            } else {
                self.update_multi_meta_value(ctx, object_id, meta_key, name, value)?
            };
            if let Err(e) = result {
                crate::util::wp_error_merge_from(&mut error, &e);
            }
        }
        if error.has_errors() {
            return Ok(Err(error));
        }
        Ok(Ok(()))
    }

    fn cannot(&self, ctx: &Ctx, code: &str, name: &str) -> WpError {
        WpError::with_data(
            code,
            crate::util::sprintf(
                &tr(
                    ctx,
                    "Sorry, you are not allowed to edit the %s custom field.",
                ),
                &[name],
            ),
            json!({"key": name, "status": crate::api::rest_authorization_required_code(ctx)}),
        )
    }

    fn db_error(&self, ctx: &Ctx, meta_key: &str, name: &str) -> WpError {
        WpError::with_data(
            "rest_meta_database_error",
            crate::util::sprintf(
                &tr(ctx, "Could not update the meta value of %s in database."),
                &[meta_key],
            ),
            json!({"key": name, "status": 500}),
        )
    }

    /// `delete_meta_value( $object_id, $meta_key, $name )`.
    pub fn delete_meta_value(
        &self,
        ctx: &Ctx,
        object_id: u64,
        meta_key: &str,
        name: &str,
    ) -> RfResult<Result<(), WpError>> {
        let mt = &self.meta_type;
        if !rf_models::capabilities::current_user_can(
            ctx,
            &format!("delete_{mt}_meta"),
            &[json!(object_id), json!(meta_key)],
        ) {
            return Ok(Err(self.cannot(ctx, "rest_cannot_delete", name)));
        }
        if rf_models::meta::get_metadata_raw(ctx, mt, object_id, meta_key, false)?.is_none() {
            return Ok(Ok(()));
        }
        if !rf_models::meta::delete_metadata(ctx, mt, object_id, meta_key, &json!(""), false)? {
            return Ok(Err(WpError::with_data(
                "rest_meta_database_error",
                tr(ctx, "Could not delete meta value from database."),
                json!({"key": name, "status": 500}),
            )));
        }
        Ok(Ok(()))
    }

    /// `update_multi_meta_value( $object_id, $meta_key, $name, $values )`.
    pub fn update_multi_meta_value(
        &self,
        ctx: &Ctx,
        object_id: u64,
        meta_key: &str,
        name: &str,
        values: Value,
    ) -> RfResult<Result<(), WpError>> {
        let mt = &self.meta_type;
        if !rf_models::capabilities::current_user_can(
            ctx,
            &format!("edit_{mt}_meta"),
            &[json!(object_id), json!(meta_key)],
        ) {
            return Ok(Err(self.cannot(ctx, "rest_cannot_update", name)));
        }
        let current = rf_models::meta::get_metadata_raw(ctx, mt, object_id, meta_key, false)?
            .unwrap_or(json!([]));
        let current_values: Vec<Value> = if matches!(current, Value::Array(_) | Value::Object(_)) {
            array_values(&current)
        } else {
            vec![]
        };
        let subtype = rf_models::meta::get_object_subtype(ctx, mt, object_id);
        let mut to_remove: Vec<Option<Value>> = current_values.iter().cloned().map(Some).collect();
        let mut to_add: Vec<Option<Value>> = array_values(&values).into_iter().map(Some).collect();
        for add in to_add.iter_mut() {
            let Some(value) = add.clone() else { continue };
            let keys: Vec<usize> = current_values
                .iter()
                .enumerate()
                .filter(|(_, stored)| {
                    self.is_meta_value_same_as_stored_value(ctx, meta_key, &subtype, stored, &value)
                })
                .map(|(i, _)| i)
                .collect();
            if keys.len() != 1 {
                continue;
            }
            to_remove[keys[0]] = None;
            *add = None;
        }
        let mut seen: Vec<String> = Vec::new();
        for v in to_remove.into_iter().flatten() {
            let s = maybe_serialize(&v);
            if seen.contains(&s) {
                continue;
            }
            seen.push(s);
            if !rf_models::meta::delete_metadata(ctx, mt, object_id, meta_key, &v, false)? {
                return Ok(Err(self.db_error(ctx, meta_key, name)));
            }
        }
        for v in to_add.into_iter().flatten() {
            if rf_models::meta::add_metadata(ctx, mt, object_id, meta_key, v, false)?.is_none() {
                return Ok(Err(self.db_error(ctx, meta_key, name)));
            }
        }
        Ok(Ok(()))
    }

    /// `update_meta_value( $object_id, $meta_key, $name, $value )`.
    pub fn update_meta_value(
        &self,
        ctx: &Ctx,
        object_id: u64,
        meta_key: &str,
        name: &str,
        value: Value,
    ) -> RfResult<Result<(), WpError>> {
        let mt = &self.meta_type;
        let old = rf_models::meta::get_metadata_raw(ctx, mt, object_id, meta_key, false)?;
        let subtype = rf_models::meta::get_object_subtype(ctx, mt, object_id);
        if let Some(Value::Array(old)) = &old
            && old.len() == 1
            && self.is_meta_value_same_as_stored_value(ctx, meta_key, &subtype, &old[0], &value)
        {
            return Ok(Ok(()));
        }
        if !rf_models::capabilities::current_user_can(
            ctx,
            &format!("edit_{mt}_meta"),
            &[json!(object_id), json!(meta_key)],
        ) {
            return Ok(Err(self.cannot(ctx, "rest_cannot_update", name)));
        }
        if !rf_models::meta::update_metadata(ctx, mt, object_id, meta_key, value, &json!(""))? {
            return Ok(Err(self.db_error(ctx, meta_key, name)));
        }
        Ok(Ok(()))
    }

    /// `is_meta_value_same_as_stored_value( $meta_key, $subtype, $stored_value, $user_value )`.
    pub fn is_meta_value_same_as_stored_value(
        &self,
        ctx: &Ctx,
        meta_key: &str,
        subtype: &str,
        stored: &Value,
        user: &Value,
    ) -> bool {
        let fields = self.get_registered_fields(ctx);
        let ty = fields
            .get(meta_key)
            .map(|a| a.meta_type.clone())
            .unwrap_or_default();
        let mut sanitized =
            rf_models::meta::sanitize_meta(ctx, meta_key, user.clone(), &self.meta_type, subtype);
        if ["string", "number", "integer", "boolean"].contains(&ty.as_str()) {
            sanitized = Value::String(to_php_string(&sanitized));
        }
        sanitized == *stored
    }
}
