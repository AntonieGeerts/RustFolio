//! `register_setting()` / `get_registered_settings()` / `register_initial_settings()`
//! (option.php) and `WP_REST_Settings_Controller`.
//!
//! The registry itself is rf-core's (`rf_core::options::register_setting*`, shared with
//! rf-admin's settings screens); the functions here are thin wrappers kept for API
//! compatibility, plus `register_initial_settings()` and the REST controller. Settings
//! registered at boot through [`register_setting_boot`] are added to every request's
//! registry before the first lookup.

use crate::controller::{RestController, SchemaCache, wp_err};
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{EDITABLE, READABLE, RestEndpoint, RouteArgs, args_from_value};
use crate::util::{to_map, tr};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{AppBuilder, Ctx, Map, RfResult, Value, json};
use rf_models::capabilities::current_user_can;
use std::rc::Rc;
use std::sync::Arc;

/// A Rust sanitize callback for `sanitize_option_{$name}`.
pub type SettingSanitizer = Arc<dyn Fn(&Ctx, Value) -> Value + Send + Sync>;

/// Settings registered at boot: `(group, name, args, sanitizer)`.
#[derive(Default)]
pub struct SettingsBootRegistry {
    pub settings: Vec<(String, String, Value, Option<SettingSanitizer>)>,
}

/// Formerly this crate's per-request `$wp_registered_settings`; the registry is now
/// `rf_core::options` (this type is unused, kept for API compatibility).
#[derive(Default)]
pub struct RegisteredSettings {
    pub settings: IndexMap<String, Value>,
    pub allowed_options: IndexMap<String, Vec<String>>,
}

/// Boolean values written through the settings endpoint in this request (see
/// [`SettingsController::get_item`]): WordPress' option cache returns them unchanged.
#[derive(Default)]
struct RawSettingValues(IndexMap<String, Value>);

/// `register_setting()` at boot (applied to each request): the shared registry of
/// `rf_core::options` (also kept in [`SettingsBootRegistry`] for API compatibility).
pub fn register_setting_boot(
    b: &mut AppBuilder,
    group: &str,
    name: &str,
    args: Value,
    sanitizer: Option<SettingSanitizer>,
) {
    b.registry::<SettingsBootRegistry>().settings.push((
        group.into(),
        name.into(),
        args.clone(),
        sanitizer.clone(),
    ));
    rf_core::options::register_setting_boot(b, group, name, args, sanitizer.map(core_sanitizer));
}

fn core_sanitizer(s: SettingSanitizer) -> rf_core::options::SettingSanitizer {
    Arc::new(move |ctx, v, _| s(ctx, v))
}

/// Resolves the `sanitize_callback` names this crate knows (`sanitize_text_field`,
/// `absint`, ...) for `rf_core::options::register_setting()`. Installed by
/// [`crate::register`].
pub fn sanitizer_resolver() -> rf_core::options::SanitizerResolverFn {
    Arc::new(|name: &str| named_sanitizer(name).map(core_sanitizer))
}

fn named_sanitizer(name: &str) -> Option<SettingSanitizer> {
    let f: SettingSanitizer = match name {
        "sanitize_text_field" => Arc::new(|ctx, v| {
            json!(rf_formatting::sanitize::sanitize_text_field(
                ctx,
                &rf_core::php::to_php_string(&v)
            ))
        }),
        "sanitize_textarea_field" => Arc::new(|ctx, v| {
            json!(rf_formatting::sanitize::sanitize_textarea_field(
                ctx,
                &rf_core::php::to_php_string(&v)
            ))
        }),
        "absint" => Arc::new(|_, v| json!(crate::util::absint(&v))),
        "intval" => Arc::new(|_, v| json!(crate::util::int(&v))),
        "rest_sanitize_boolean" => Arc::new(|_, v| json!(crate::schema::rest_sanitize_boolean(&v))),
        "sanitize_key" => Arc::new(|ctx, v| {
            json!(rf_formatting::sanitize::sanitize_key(
                ctx,
                &rf_core::php::to_php_string(&v)
            ))
        }),
        "esc_url_raw" | "sanitize_url" => Arc::new(|ctx, v| {
            json!(rf_formatting::escape::sanitize_url(
                ctx,
                &rf_core::php::to_php_string(&v),
                None
            ))
        }),
        _ => return None,
    };
    Some(f)
}

/// `register_setting( $option_group, $option_name, $args )`.
pub fn register_setting(ctx: &Ctx, option_group: &str, option_name: &str, args: Value) {
    register_setting_with(ctx, option_group, option_name, args, None);
}

/// `register_setting()` with a Rust sanitize callback (shared registry: `rf_core::options`).
pub fn register_setting_with(
    ctx: &Ctx,
    option_group: &str,
    option_name: &str,
    args: Value,
    sanitizer: Option<SettingSanitizer>,
) {
    let sanitizer = sanitizer.or_else(|| {
        args.get("sanitize_callback")
            .and_then(Value::as_str)
            .and_then(named_sanitizer)
    });
    rf_core::options::register_setting_with(ctx, option_group, option_name, args, sanitizer.map(core_sanitizer));
}

/// `unregister_setting( $option_group, $option_name )`.
pub fn unregister_setting(ctx: &Ctx, option_group: &str, option_name: &str) {
    rf_core::options::unregister_setting(ctx, option_group, option_name);
}

/// `get_registered_settings()`.
pub fn get_registered_settings(ctx: &Ctx) -> IndexMap<String, Value> {
    rf_core::options::get_registered_settings(ctx)
}

/// `register_initial_settings()`.
pub fn register_initial_settings(ctx: &Ctx) {
    let t = |s: &str| tr(ctx, s);
    let rs = |g: &str, n: &str, a: Value| register_setting(ctx, g, n, a);
    rs(
        "general",
        "blogname",
        json!({"show_in_rest": {"name": "title"}, "type": "string", "label": t("Title"), "description": t("Site title.")}),
    );
    rs(
        "general",
        "blogdescription",
        json!({"show_in_rest": {"name": "description"}, "type": "string", "label": t("Tagline"), "description": t("Site tagline.")}),
    );
    rs(
        "general",
        "siteurl",
        json!({"show_in_rest": {"name": "url", "schema": {"format": "uri"}}, "type": "string", "description": t("Site URL.")}),
    );
    rs(
        "general",
        "admin_email",
        json!({"show_in_rest": {"name": "email", "schema": {"format": "email"}}, "type": "string", "description": t("This address is used for admin purposes, like new user notification.")}),
    );
    rs(
        "general",
        "timezone_string",
        json!({"show_in_rest": {"name": "timezone"}, "type": "string", "description": t("A city in the same timezone as you.")}),
    );
    rs(
        "general",
        "date_format",
        json!({"show_in_rest": true, "type": "string", "description": t("A date format for all date strings.")}),
    );
    rs(
        "general",
        "time_format",
        json!({"show_in_rest": true, "type": "string", "description": t("A time format for all time strings.")}),
    );
    rs(
        "general",
        "start_of_week",
        json!({"show_in_rest": true, "type": "integer", "description": t("A day number of the week that the week should start on.")}),
    );
    rs(
        "general",
        "WPLANG",
        json!({"show_in_rest": {"name": "language"}, "type": "string", "description": t("WordPress locale code."), "default": "en_US"}),
    );
    rs(
        "writing",
        "use_smilies",
        json!({"show_in_rest": true, "type": "boolean", "description": t("Convert emoticons like :-) and :-P to graphics on display."), "default": true}),
    );
    rs(
        "writing",
        "default_category",
        json!({"show_in_rest": true, "type": "integer", "description": t("Default post category.")}),
    );
    rs(
        "writing",
        "default_post_format",
        json!({"show_in_rest": true, "type": "string", "description": t("Default post format.")}),
    );
    rs(
        "reading",
        "posts_per_page",
        json!({"show_in_rest": true, "type": "integer", "label": t("Maximum posts per page"), "description": t("Blog pages show at most."), "default": 10}),
    );
    rs(
        "reading",
        "show_on_front",
        json!({"show_in_rest": true, "type": "string", "label": t("Show on front"), "description": t("What to show on the front page")}),
    );
    rs(
        "reading",
        "page_on_front",
        json!({"show_in_rest": true, "type": "integer", "label": t("Page on front"), "description": t("The ID of the page that should be displayed on the front page")}),
    );
    rs(
        "reading",
        "page_for_posts",
        json!({"show_in_rest": true, "type": "integer", "description": t("The ID of the page that should display the latest posts")}),
    );
    rs(
        "discussion",
        "default_ping_status",
        json!({"show_in_rest": {"schema": {"enum": ["open", "closed"]}}, "type": "string", "description": t("Allow link notifications from other blogs (pingbacks and trackbacks) on new articles.")}),
    );
    rs(
        "discussion",
        "default_comment_status",
        json!({"show_in_rest": {"schema": {"enum": ["open", "closed"]}}, "type": "string", "label": t("Allow comments on new posts"), "description": t("Allow people to submit comments on new posts.")}),
    );
}

/// `WP_REST_Settings_Controller`.
#[derive(Default)]
pub struct SettingsController {
    schema: SchemaCache,
}

impl RestController for SettingsController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "settings".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut props = Map::new();
        for (name, option) in self.get_registered_options(ctx) {
            let mut s = to_map(&option["schema"]);
            s.insert(
                "arg_options".into(),
                json!({"sanitize_callback": "WP_REST_Settings_Controller::sanitize_callback"}),
            );
            props.insert(name, Value::Object(s));
        }
        json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "settings",
            "type": "object",
            "properties": if props.is_empty() { json!([]) } else { Value::Object(props) },
        })
    }
}

impl SettingsController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let (c1, c2, c3, c4, c5) = (
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
        );
        let resolver = |name: &str| -> Option<crate::server::ArgCallback> {
            (name == "WP_REST_Settings_Controller::sanitize_callback").then(|| {
                Rc::new(|ctx: &Ctx, v: &Value, r: &RestRequest, p: &str| {
                    if v.is_null() {
                        return Ok(Value::Null);
                    }
                    match crate::api::rest_parse_request_arg(ctx, v, r, p) {
                        Ok(v) => Ok(v),
                        Err(e) => wp_err(e),
                    }
                }) as crate::server::ArgCallback
            })
        };
        let args = args_from_value(
            &Value::Object(self.get_endpoint_args_for_item_schema(ctx, EDITABLE)),
            Some(&resolver),
        );
        let eps = vec![
            RestEndpoint::new(READABLE)
                .callback(move |ctx, r| c1.get_item(ctx, r))
                .permission(move |ctx, _| Ok(current_user_can(ctx, "manage_options", &[])))
                .args_value(json!([])),
            RestEndpoint::new(EDITABLE)
                .callback(move |ctx, r| c2.update_item(ctx, r))
                .permission(move |ctx, _| Ok(current_user_can(ctx, "manage_options", &[])))
                .args(args),
        ];
        let _ = (&c3, &c4);
        let schema = Rc::new(move |ctx: &Ctx| c5.get_public_item_schema(ctx))
            as crate::server::SchemaCallback;
        crate::api::register_rest_route(
            ctx,
            "wp/v2",
            "/settings",
            RouteArgs::new(eps).schema_rc(schema),
            false,
        );
    }

    /// `get_item( $request )`.
    pub fn get_item(&self, ctx: &Ctx, _request: &RestRequest) -> RfResult<RestResponse> {
        let mut out = Map::new();
        for (name, args) in self.get_registered_options(ctx) {
            let mut v = if has_filter(ctx, "rest_pre_get_setting") {
                apply_filters(
                    ctx,
                    "rest_pre_get_setting",
                    Value::Null,
                    &[json!(name), args.clone()],
                )
            } else {
                Value::Null
            };
            if v.is_null() {
                let option = args["option_name"].as_str().unwrap_or("").to_string();
                let default = args["schema"]
                    .get("default")
                    .cloned()
                    .unwrap_or(Value::Null);
                v = rf_core::options::get_option_or(ctx, &option, default);
                // PHP's option cache keeps the raw value written earlier in the request;
                // rf-core keeps its serialized form, which loses booleans (`false` → '').
                if let Some(raw) = ctx.st::<RawSettingValues>().borrow().0.get(&option)
                    && to_php_string(raw) == to_php_string(&v)
                {
                    v = raw.clone();
                }
            }
            out.insert(name, Self::prepare_value(ctx, v, &args["schema"]));
        }
        Ok(RestResponse::new(if out.is_empty() {
            json!([])
        } else {
            Value::Object(out)
        }))
    }

    /// `prepare_value( $value, $schema )`.
    pub fn prepare_value(ctx: &Ctx, value: Value, schema: &Value) -> Value {
        if crate::schema::rest_validate_value_from_schema(ctx, &value, schema, "").is_err() {
            return Value::Null;
        }
        crate::schema::rest_sanitize_value_from_schema(ctx, &value, schema, "")
            .unwrap_or(Value::Null)
    }

    /// `update_item( $request )`.
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let params = request.get_params(ctx);
        for (name, args) in self.get_registered_options(ctx) {
            if !params.contains_key(&name) {
                continue;
            }
            let value = request.get_param(&name);
            if has_filter(ctx, "rest_pre_update_setting")
                && truthy(&apply_filters(
                    ctx,
                    "rest_pre_update_setting",
                    json!(false),
                    &[json!(name), value.clone(), args.clone()],
                ))
            {
                continue;
            }
            let option = args["option_name"].as_str().unwrap_or("").to_string();
            if value.is_null() {
                let stored = rf_core::options::get_option_or(ctx, &option, json!(false));
                if crate::schema::rest_validate_value_from_schema(ctx, &stored, &args["schema"], "")
                    .is_err()
                {
                    return crate::controller::rest_error(
                        "rest_invalid_stored_value",
                        crate::util::sprintf(
                            &tr(
                                ctx,
                                "The %s property has an invalid stored value, and cannot be updated to null.",
                            ),
                            &[&name],
                        ),
                        500,
                    );
                }
                rf_core::options::delete_option(ctx, &option)?;
                ctx.st::<RawSettingValues>().borrow_mut().0.shift_remove(&option);
            } else {
                let raw = value.is_boolean().then(|| value.clone());
                rf_core::options::update_option(ctx, &option, value, None)?;
                let st = ctx.st::<RawSettingValues>();
                match raw {
                    Some(raw) => st.borrow_mut().0.insert(option, raw),
                    None => st.borrow_mut().0.shift_remove(&option),
                };
            }
        }
        self.get_item(ctx, request)
    }

    /// `get_registered_options()`.
    pub fn get_registered_options(&self, ctx: &Ctx) -> IndexMap<String, Value> {
        let mut out = IndexMap::new();
        for (name, args) in get_registered_settings(ctx) {
            let sir = args.get("show_in_rest").cloned().unwrap_or(Value::Null);
            if !truthy(&sir) {
                continue;
            }
            let rest_args = if sir.is_object() || sir.is_array() {
                to_map(&sir)
            } else {
                Map::new()
            };
            let rest_name = rest_args
                .get("name")
                .filter(|v| truthy(v))
                .map(rf_core::php::to_php_string)
                .unwrap_or_else(|| name.clone());
            let mut merged = Map::new();
            merged.insert("name".into(), json!(rest_name));
            merged.insert("schema".into(), json!([]));
            for (k, v) in rest_args {
                merged.insert(k, v);
            }
            let ne = |k: &str| args.get(k).filter(|v| truthy(v)).cloned();
            let mut schema = Map::new();
            schema.insert("type".into(), ne("type").unwrap_or(Value::Null));
            schema.insert("title".into(), ne("label").unwrap_or(json!("")));
            schema.insert("description".into(), ne("description").unwrap_or(json!("")));
            schema.insert(
                "default".into(),
                args.get("default").cloned().unwrap_or(Value::Null),
            );
            for (k, v) in to_map(&merged["schema"]) {
                schema.insert(k, v);
            }
            merged.insert("option_name".into(), json!(name));
            let ty = schema.get("type").cloned().unwrap_or(Value::Null);
            if !truthy(&ty) {
                continue;
            }
            if !ty.as_str().is_some_and(|t| {
                ["number", "integer", "string", "boolean", "array", "object"].contains(&t)
            }) {
                continue;
            }
            merged.insert(
                "schema".into(),
                crate::schema::rest_default_additional_properties_to_false(&Value::Object(schema)),
            );
            out.insert(
                rf_core::php::to_php_string(&merged["name"]),
                Value::Object(merged),
            );
        }
        out
    }
}
