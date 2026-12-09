//! Theme features (theme.php): `add_theme_support()`, `get_theme_support()`,
//! `remove_theme_support()`, `current_theme_supports()`, `register_theme_feature()`,
//! `create_initial_theme_features()`, `_add_default_theme_supports()`,
//! `wp_setup_widgets_block_editor()`, `wp_enable_block_templates()`,
//! `_custom_header_background_just_in_time()`, `_custom_logo_header_styles()`, plus the
//! synchronisation of the active theme facts into rf-themejson's [`ThemeEnv`].
//!
//! `$_wp_theme_features` is per-request state ([`ThemeFeatures`]); it starts with
//! `core-block-patterns` (added when block-patterns.php is loaded).

use indexmap::IndexMap;
use rf_core::hooks::{add_filter, apply_filters, did_action, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, WpError, json};
use rf_themejson::theme_env::ThemeEnv;
use std::collections::HashMap;
use std::sync::Arc;

/// `$_wp_theme_features`: feature → `true` or the list of arguments.
#[derive(Debug, Clone)]
pub struct ThemeFeatures {
    pub features: IndexMap<String, Value>,
}

impl Default for ThemeFeatures {
    fn default() -> Self {
        let mut features = IndexMap::new();
        // block-patterns.php: add_theme_support( 'core-block-patterns' );
        features.insert("core-block-patterns".to_string(), Value::Bool(true));
        ThemeFeatures { features }
    }
}

/// Constants a theme may `define()` at runtime (`NO_HEADER_TEXT`, `HEADER_IMAGE_WIDTH`,
/// `BACKGROUND_COLOR` ...), on top of the wp-config.php constants.
#[derive(Debug, Clone, Default)]
pub struct RuntimeConstants(pub HashMap<String, Value>);

/// `defined( $name )` (runtime or wp-config constant).
pub fn defined(ctx: &Ctx, name: &str) -> Option<Value> {
    if let Some(v) = ctx.st::<RuntimeConstants>().borrow().0.get(name) {
        return Some(v.clone());
    }
    ctx.cfg().constant(name).map(|s| Value::String(s.to_string()))
}

/// `define( $name, $value )` (no-op if already defined).
pub fn define(ctx: &Ctx, name: &str, value: Value) {
    if defined(ctx, name).is_some() {
        return;
    }
    ctx.st::<RuntimeConstants>().borrow_mut().0.insert(name.to_string(), value);
}

/// A snapshot of `$_wp_theme_features`.
pub fn theme_features(ctx: &Ctx) -> IndexMap<String, Value> {
    ctx.st::<ThemeFeatures>().borrow().features.clone()
}

fn set_feature(ctx: &Ctx, feature: &str, v: Value) {
    ctx.st::<ThemeFeatures>().borrow_mut().features.insert(feature.to_string(), v);
    push_supports_to_theme_env(ctx);
}

fn feature(ctx: &Ctx, feature: &str) -> Option<Value> {
    ctx.st::<ThemeFeatures>().borrow().features.get(feature).cloned()
}

/// `$_wp_theme_features[ $feature ][0]` as an object (or `{}`).
fn first_arg(v: &Value) -> Value {
    match v {
        Value::Array(a) => a.first().cloned().unwrap_or(Value::Null),
        Value::Object(o) => o.get("0").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn as_obj(v: &Value) -> Map<String, Value> {
    match v {
        Value::Object(o) => o.clone(),
        Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
        _ => Map::new(),
    }
}

fn list_values(v: &Value) -> Vec<Value> {
    crate::theme::values_of(v)
}

/// `array_intersect`/`array_unique` results: a list when keys are sequential.
fn keyed(items: Vec<(usize, Value)>) -> Value {
    if items.iter().enumerate().all(|(i, (k, _))| i == *k) {
        Value::Array(items.into_iter().map(|(_, v)| v).collect())
    } else {
        Value::Object(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
}

/// `add_theme_support( $feature, ...$args )`. Returns `false` when WordPress returns
/// `false` (invalid `post-formats` / `html5` arguments, late `title-tag`).
pub fn add_theme_support(ctx: &Ctx, feature: &str, args: Vec<Value>) -> bool {
    let mut args: Value = if args.is_empty() { Value::Bool(true) } else { Value::Array(args) };
    match feature {
        "post-thumbnails" => {
            // All post types are already supported.
            if get_theme_support(ctx, "post-thumbnails") == Value::Bool(true) {
                return true;
            }
            // Merge post types with any that already declared their support.
            if let Value::Array(a) = &mut args
                && let Some(Value::Array(new_types)) = a.first().cloned()
                && let Some(existing) = feature_get(ctx, "post-thumbnails")
            {
                let mut merged = list_values(&first_arg(&existing));
                merged.extend(new_types);
                let mut seen: Vec<Value> = Vec::new();
                let mut items = Vec::new();
                for (i, v) in merged.into_iter().enumerate() {
                    if seen.contains(&v) {
                        continue;
                    }
                    seen.push(v.clone());
                    items.push((i, v));
                }
                a[0] = keyed(items);
            }
        }
        "post-formats" => {
            let first = match &args {
                Value::Array(a) => a.first().cloned(),
                _ => None,
            };
            match first {
                Some(f @ (Value::Array(_) | Value::Object(_))) => {
                    let valid: Vec<&str> = rf_models::posts::formats::get_post_format_slugs().into_iter().filter(|s| *s != "standard").collect();
                    let items: Vec<(usize, Value)> = match &f {
                        Value::Array(a) => a.iter().cloned().enumerate().filter(|(_, v)| valid.contains(&to_php_string(v).as_str())).collect(),
                        Value::Object(o) => o
                            .iter()
                            .enumerate()
                            .filter(|(_, (_, v))| valid.contains(&to_php_string(v).as_str()))
                            .map(|(i, (_, v))| (i, v.clone()))
                            .collect(),
                        _ => Vec::new(),
                    };
                    if let Value::Array(a) = &mut args {
                        a[0] = keyed(items);
                    }
                }
                _ => {
                    crate::util::doing_it_wrong(
                        ctx,
                        "add_theme_support( 'post-formats' )",
                        &rf_l10n::__(ctx, "You need to pass an array of post formats.", "default"),
                        "5.6.0",
                    );
                    return false;
                }
            }
        }
        "html5" => {
            let first = match &args {
                Value::Array(a) => a.first().cloned(),
                _ => None,
            };
            let first_ok = matches!(&first, Some(Value::Array(a)) if !a.is_empty()) || matches!(&first, Some(Value::Object(o)) if !o.is_empty());
            if !first_ok {
                crate::util::doing_it_wrong(ctx, "add_theme_support( 'html5' )", &rf_l10n::__(ctx, "You need to pass an array of types.", "default"), "3.6.1");
                if first.as_ref().is_some_and(truthy) {
                    return false;
                }
                // Build an array of types for back-compat.
                args = json!([["comment-list", "comment-form", "search-form"]]);
            }
            // Calling 'html5' again merges, rather than overwrites.
            if let Some(existing) = feature_get(ctx, "html5")
                && let Value::Array(a) = &mut args
            {
                let mut merged = list_values(&first_arg(&existing));
                merged.extend(list_values(&a[0]));
                a[0] = Value::Array(merged);
            }
        }
        "custom-logo" => {
            if args == Value::Bool(true) {
                args = json!([{}]);
            }
            let defaults = json!({
                "width": null, "height": null, "flex-width": false, "flex-height": false,
                "header-text": "", "unlink-homepage-logo": false,
            });
            if let Value::Array(a) = &mut args {
                let given = as_obj(&a[0]);
                let intersect: Map<String, Value> = given.into_iter().filter(|(k, _)| defaults.get(k.as_str()).is_some()).collect();
                let mut merged = as_obj(&rf_core::util::wp_parse_args(&Value::Object(intersect), &defaults));
                // Allow full flexibility if no size is specified.
                if merged.get("width").is_none_or(Value::is_null) && merged.get("height").is_none_or(Value::is_null) {
                    merged.insert("flex-width".into(), Value::Bool(true));
                    merged.insert("flex-height".into(), Value::Bool(true));
                }
                a[0] = Value::Object(merged);
            }
        }
        "custom-header-uploads" => {
            return add_theme_support(ctx, "custom-header", vec![json!({"uploads": true})]);
        }
        "custom-header" => {
            if args == Value::Bool(true) {
                args = json!([{}]);
            }
            let defaults = json!({
                "default-image": "", "random-default": false, "width": 0, "height": 0,
                "flex-height": false, "flex-width": false, "default-text-color": "",
                "header-text": true, "uploads": true, "wp-head-callback": "",
                "admin-head-callback": "", "admin-preview-callback": "", "video": false,
                "video-active-callback": "is_front_page",
            });
            if let Value::Array(a) = &mut args {
                let mut a0 = as_obj(&a[0]);
                let jit = a0.contains_key("__jit");
                a0.shift_remove("__jit");
                // Merge in data from previous add_theme_support() calls. The first value registered wins.
                if let Some(existing) = feature_get(ctx, "custom-header") {
                    a0 = as_obj(&rf_core::util::wp_parse_args(&first_arg(&existing), &Value::Object(a0)));
                }
                // If a constant was defined, use that value. Otherwise, define the constant
                // to ensure the constant is always accurate (and is not defined later).
                if jit {
                    a0 = as_obj(&rf_core::util::wp_parse_args(&Value::Object(a0), &defaults));
                }
                if let Some(v) = defined(ctx, "NO_HEADER_TEXT") {
                    a0.insert("header-text".into(), Value::Bool(!truthy(&v)));
                } else if let Some(v) = a0.get("header-text").filter(|v| !v.is_null()) {
                    define(ctx, "NO_HEADER_TEXT", Value::Bool(!truthy(v)));
                }
                if let Some(v) = defined(ctx, "HEADER_IMAGE_WIDTH") {
                    a0.insert("width".into(), json!(rf_core::php::value_intval(&v)));
                } else if let Some(v) = a0.get("width").filter(|v| !v.is_null()) {
                    define(ctx, "HEADER_IMAGE_WIDTH", json!(rf_core::php::value_intval(v)));
                }
                if let Some(v) = defined(ctx, "HEADER_IMAGE_HEIGHT") {
                    a0.insert("height".into(), json!(rf_core::php::value_intval(&v)));
                } else if let Some(v) = a0.get("height").filter(|v| !v.is_null()) {
                    define(ctx, "HEADER_IMAGE_HEIGHT", json!(rf_core::php::value_intval(v)));
                }
                if let Some(v) = defined(ctx, "HEADER_TEXTCOLOR") {
                    a0.insert("default-text-color".into(), v);
                } else if let Some(v) = a0.get("default-text-color").filter(|v| !v.is_null()) {
                    define(ctx, "HEADER_TEXTCOLOR", v.clone());
                }
                if let Some(v) = defined(ctx, "HEADER_IMAGE") {
                    a0.insert("default-image".into(), v);
                } else if let Some(v) = a0.get("default-image").filter(|v| !v.is_null()) {
                    define(ctx, "HEADER_IMAGE", v.clone());
                }
                if jit && a0.get("default-image").is_some_and(truthy) {
                    a0.insert("random-default".into(), Value::Bool(false));
                }
                // If headers are supported, and we still don't have a defined width or height,
                // we have implicit flex sizes.
                if jit {
                    if !a0.get("width").is_some_and(truthy) && !a0.get("flex-width").is_some_and(truthy) {
                        a0.insert("flex-width".into(), Value::Bool(true));
                    }
                    if !a0.get("height").is_some_and(truthy) && !a0.get("flex-height").is_some_and(truthy) {
                        a0.insert("flex-height".into(), Value::Bool(true));
                    }
                }
                a[0] = Value::Object(a0);
            }
        }
        "custom-background" => {
            if args == Value::Bool(true) {
                args = json!([{}]);
            }
            let defaults = json!({
                "default-image": "", "default-preset": "default", "default-position-x": "left",
                "default-position-y": "top", "default-size": "auto", "default-repeat": "repeat",
                "default-attachment": "scroll", "default-color": "",
                "wp-head-callback": "_custom_background_cb", "admin-head-callback": "",
                "admin-preview-callback": "",
            });
            if let Value::Array(a) = &mut args {
                let mut a0 = as_obj(&a[0]);
                let jit = a0.contains_key("__jit");
                a0.shift_remove("__jit");
                if let Some(existing) = feature_get(ctx, "custom-background") {
                    a0 = as_obj(&rf_core::util::wp_parse_args(&first_arg(&existing), &Value::Object(a0)));
                }
                if jit {
                    a0 = as_obj(&rf_core::util::wp_parse_args(&Value::Object(a0), &defaults));
                }
                if let Some(v) = defined(ctx, "BACKGROUND_COLOR") {
                    a0.insert("default-color".into(), v);
                } else if a0.get("default-color").is_some_and(|v| !v.is_null()) || jit {
                    define(ctx, "BACKGROUND_COLOR", a0.get("default-color").cloned().unwrap_or(Value::Null));
                }
                if let Some(v) = defined(ctx, "BACKGROUND_IMAGE") {
                    a0.insert("default-image".into(), v);
                } else if a0.get("default-image").is_some_and(|v| !v.is_null()) || jit {
                    define(ctx, "BACKGROUND_IMAGE", a0.get("default-image").cloned().unwrap_or(Value::Null));
                }
                a[0] = Value::Object(a0);
            }
        }
        // Ensure that 'title-tag' is accessible in the admin.
        "title-tag" => {
            // Can be called in functions.php but must happen before wp_loaded, i.e. not in header.php.
            if did_action(ctx, "wp_loaded") > 0 {
                crate::util::doing_it_wrong(
                    ctx,
                    "add_theme_support( 'title-tag' )",
                    &crate::sprintf::sprintf(
                        &rf_l10n::__(ctx, "Theme support for %1$s should be registered before the %2$s hook.", "default"),
                        &["<code>title-tag</code>", "<code>wp_loaded</code>"],
                    ),
                    "4.1.0",
                );
                return false;
            }
        }
        _ => {}
    }
    set_feature(ctx, feature, args);
    true
}

fn feature_get(ctx: &Ctx, f: &str) -> Option<Value> {
    feature(ctx, f)
}

/// `get_theme_support( $feature )`: the stored value (`false` when unsupported).
pub fn get_theme_support(ctx: &Ctx, feature_name: &str) -> Value {
    feature(ctx, feature_name).unwrap_or(Value::Bool(false))
}

/// `get_theme_support( $feature, $arg )`: for `custom-logo`, `custom-header` and
/// `custom-background` the value of one argument (`false` when unset); the whole value for
/// other features.
pub fn get_theme_support_arg(ctx: &Ctx, feature_name: &str, arg: &str) -> Value {
    let Some(v) = feature(ctx, feature_name) else { return Value::Bool(false) };
    match feature_name {
        "custom-logo" | "custom-header" | "custom-background" => match first_arg(&v) {
            Value::Object(o) => o.get(arg).cloned().filter(|x| !x.is_null()).unwrap_or(Value::Bool(false)),
            _ => Value::Bool(false),
        },
        _ => v,
    }
}

/// `remove_theme_support( $feature )` (refuses `editor-style`, `widgets`, `menus`).
pub fn remove_theme_support(ctx: &Ctx, feature_name: &str) -> bool {
    if ["editor-style", "widgets", "menus"].contains(&feature_name) {
        return false;
    }
    _remove_theme_support(ctx, feature_name)
}

/// `_remove_theme_support( $feature )`.
pub fn _remove_theme_support(ctx: &Ctx, feature_name: &str) -> bool {
    if feature_name == "custom-header-uploads" {
        if feature(ctx, "custom-header").is_none() {
            return false;
        }
        add_theme_support(ctx, "custom-header", vec![json!({"uploads": false})]);
        return true; // Do not continue - custom-header-uploads no longer exists.
    }
    let Some(_) = feature(ctx, feature_name) else { return false };
    match feature_name {
        "custom-header" | "custom-background" if did_action(ctx, "wp_loaded") > 0 => {
            let cb = get_theme_support_arg(ctx, feature_name, "wp-head-callback");
            if truthy(&cb) {
                remove_filter(ctx, "wp_head", &to_php_string(&cb), None);
            }
        }
        _ => {}
    }
    ctx.st::<ThemeFeatures>().borrow_mut().features.shift_remove(feature_name);
    push_supports_to_theme_env(ctx);
    true
}

/// `current_theme_supports( $feature, ...$args )` (filter `current_theme_supports-{$feature}`).
pub fn current_theme_supports(ctx: &Ctx, feature_name: &str, args: &[Value]) -> bool {
    if feature_name == "custom-header-uploads" {
        return current_theme_supports(ctx, "custom-header", &[json!("uploads")]);
    }
    let Some(stored) = feature(ctx, feature_name) else { return false };
    let filter = |ctx: &Ctx| -> bool {
        let v = apply_filters(ctx, &format!("current_theme_supports-{feature_name}"), Value::Bool(true), &[Value::Array(args.to_vec()), stored.clone()]);
        truthy(&v)
    };
    // If no args passed then no extra checks need to be performed.
    if args.is_empty() {
        return filter(ctx);
    }
    match feature_name {
        "post-thumbnails" => {
            // Registered for all types.
            if stored == Value::Bool(true) {
                return true;
            }
            list_values(&first_arg(&stored)).contains(&args[0])
        }
        "html5" | "post-formats" => list_values(&first_arg(&stored)).contains(&args[0]),
        "custom-logo" | "custom-header" | "custom-background" => {
            let key = to_php_string(&args[0]);
            match first_arg(&stored) {
                Value::Object(o) => o.get(&key).is_some_and(truthy),
                _ => false,
            }
        }
        _ => filter(ctx),
    }
}

// ---------------------------------------------------------------------------------------
// Registered theme features
// ---------------------------------------------------------------------------------------

/// A `prepare_callback` of a registered feature's `show_in_rest`.
pub type FeaturePrepareFn = Arc<dyn Fn(&Value) -> Value + Send + Sync>;

/// `$_wp_registered_theme_features` (per request).
#[derive(Default, Clone)]
pub struct RegisteredThemeFeatures {
    pub features: IndexMap<String, Value>,
    pub prepare_callbacks: HashMap<String, FeaturePrepareFn>,
}

/// `rest_default_additional_properties_to_false( $schema )`.
pub fn rest_default_additional_properties_to_false(schema: Value) -> Value {
    let Value::Object(mut s) = schema else { return schema };
    let types: Vec<String> = match s.get("type") {
        Some(Value::Array(a)) => a.iter().map(to_php_string).collect(),
        Some(v) if !v.is_null() => vec![to_php_string(v)],
        _ => Vec::new(),
    };
    if types.iter().any(|t| t == "object") {
        for key in ["properties", "patternProperties"] {
            if let Some(Value::Object(props)) = s.get(key).cloned() {
                let new: Map<String, Value> = props.into_iter().map(|(k, v)| (k, rest_default_additional_properties_to_false(v))).collect();
                s.insert(key.into(), Value::Object(new));
            }
        }
        if s.get("additionalProperties").is_none_or(Value::is_null) {
            s.insert("additionalProperties".into(), Value::Bool(false));
        }
    }
    if types.iter().any(|t| t == "array")
        && let Some(items) = s.get("items").cloned()
    {
        s.insert("items".into(), rest_default_additional_properties_to_false(items));
    }
    Value::Object(s)
}

/// `register_theme_feature( $feature, $args )`. `prepare_callback` stands for
/// `show_in_rest.prepare_callback`.
pub fn register_theme_feature(ctx: &Ctx, feature_name: &str, args: Value, prepare_callback: Option<FeaturePrepareFn>) -> Result<(), WpError> {
    let defaults = json!({"type": "boolean", "variadic": false, "description": "", "show_in_rest": false});
    let mut args = as_obj(&rf_core::util::wp_parse_args(&args, &defaults));
    if args.get("show_in_rest") == Some(&Value::Bool(true)) {
        args.insert("show_in_rest".into(), Value::Object(Map::new()));
    }
    if let Some(sir @ (Value::Object(_) | Value::Array(_))) = args.get("show_in_rest").cloned() {
        let sir = rf_core::util::wp_parse_args(&sir, &json!({"schema": [], "name": feature_name, "prepare_callback": null}));
        args.insert("show_in_rest".into(), sir);
    }
    let ty = args.get("type").map(to_php_string).unwrap_or_default();
    if !["string", "boolean", "integer", "number", "array", "object"].contains(&ty.as_str()) {
        return Err(WpError::new("invalid_type", rf_l10n::__(ctx, "The feature \"type\" is not valid JSON Schema type.", "default")));
    }
    if args.get("variadic") == Some(&Value::Bool(true)) && ty != "array" {
        return Err(WpError::new(
            "variadic_must_be_array",
            rf_l10n::__(ctx, "When registering a \"variadic\" theme feature, the \"type\" must be an \"array\".", "default"),
        ));
    }
    let sir = args.get("show_in_rest").cloned().unwrap_or(Value::Bool(false));
    if sir != Value::Bool(false) && (ty == "array" || ty == "object") {
        let schema = sir.get("schema").cloned().unwrap_or(Value::Null);
        if !sir.is_object() || !truthy(&schema) {
            return Err(WpError::new(
                "missing_schema",
                rf_l10n::__(ctx, "When registering an \"array\" or \"object\" feature to show in the REST API, the feature's schema must also be defined.", "default"),
            ));
        }
        if ty == "array" && schema.get("items").is_none() {
            return Err(WpError::new(
                "missing_schema_items",
                rf_l10n::__(ctx, "When registering an \"array\" feature, the feature's schema must include the \"items\" keyword.", "default"),
            ));
        }
        if ty == "object" && schema.get("properties").is_none() {
            return Err(WpError::new(
                "missing_schema_properties",
                rf_l10n::__(ctx, "When registering an \"object\" feature, the feature's schema must include the \"properties\" keyword.", "default"),
            ));
        }
    }
    if let Some(Value::Object(mut sir)) = args.get("show_in_rest").cloned() {
        let schema = sir.get("schema").cloned().unwrap_or(Value::Array(Vec::new()));
        let mut schema = as_obj(&rf_core::util::wp_parse_args(&schema, &json!({"description": args.get("description").cloned().unwrap_or_default(), "type": ty, "default": false})));
        if schema.get("default").is_some_and(Value::is_boolean) {
            let types: Vec<Value> = match schema.get("type") {
                Some(Value::Array(a)) => a.clone(),
                Some(v) => vec![v.clone()],
                None => Vec::new(),
            };
            if !types.iter().any(|t| t == "boolean") {
                // Automatically include the "boolean" type when the default value is a boolean.
                let mut t = vec![json!("boolean")];
                t.extend(types);
                schema.insert("type".into(), Value::Array(t));
            }
        }
        sir.insert("schema".into(), rest_default_additional_properties_to_false(Value::Object(schema)));
        if prepare_callback.is_some() {
            sir.insert("prepare_callback".into(), json!("callable"));
        }
        args.insert("show_in_rest".into(), Value::Object(sir));
    }
    let st = ctx.st::<RegisteredThemeFeatures>();
    let mut st = st.borrow_mut();
    st.features.insert(feature_name.to_string(), Value::Object(args));
    if let Some(cb) = prepare_callback {
        st.prepare_callbacks.insert(feature_name.to_string(), cb);
    }
    Ok(())
}

/// `get_registered_theme_features()`.
pub fn get_registered_theme_features(ctx: &Ctx) -> IndexMap<String, Value> {
    ctx.st::<RegisteredThemeFeatures>().borrow().features.clone()
}

/// `get_registered_theme_feature( $feature )`.
pub fn get_registered_theme_feature(ctx: &Ctx, feature_name: &str) -> Option<Value> {
    ctx.st::<RegisteredThemeFeatures>().borrow().features.get(feature_name).cloned()
}

/// The `show_in_rest.prepare_callback` of a registered feature.
pub fn get_registered_theme_feature_prepare_callback(ctx: &Ctx, feature_name: &str) -> Option<FeaturePrepareFn> {
    ctx.st::<RegisteredThemeFeatures>().borrow().prepare_callbacks.get(feature_name).cloned()
}

/// Per-App cache of [`create_initial_theme_features`]' registrations by translation state
/// (the function is pure apart from `__()`; registered by [`crate::register`]).
#[derive(Default)]
pub struct InitialThemeFeaturesCache {
    built: std::sync::Mutex<HashMap<(String, bool), RegisteredThemeFeatures>>,
    /// Ids of `gettext` / `gettext_default` callbacks known not to change what
    /// `__()` returns (the integrator's gettext bridge); any other callback disables the
    /// cache.
    pub transparent_gettext_callbacks: Vec<String>,
}

/// `create_initial_theme_features()` (on `setup_theme`, priority 0).
///
/// The result only depends on the `default` text domain's translations: without `gettext`
/// filters and with nothing registered yet, it is built once per locale and copied.
pub fn create_initial_theme_features(ctx: &Ctx) {
    let Some(cache) = ctx.reg::<InitialThemeFeaturesCache>() else {
        return create_initial_theme_features_uncached(ctx);
    };
    let transparent = |tag: &str| {
        ctx.hooks.borrow().callback_ids(tag).iter().all(|(id, _)| cache.transparent_gettext_callbacks.iter().any(|t| t == id))
    };
    let cacheable = transparent("gettext")
        && transparent("gettext_default")
        && {
            let st = ctx.st::<RegisteredThemeFeatures>();
            let st = st.borrow();
            st.features.is_empty() && st.prepare_callbacks.is_empty()
        };
    if !cacheable {
        return create_initial_theme_features_uncached(ctx);
    }
    let key = (rf_l10n::translation_controller_locale(ctx), rf_l10n::is_textdomain_loaded(ctx, "default"));
    let hit = cache.built.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
    if let Some(features) = hit {
        *ctx.st::<RegisteredThemeFeatures>().borrow_mut() = features;
        return;
    }
    create_initial_theme_features_uncached(ctx);
    let built = ctx.st::<RegisteredThemeFeatures>().borrow().clone();
    cache.built.lock().unwrap_or_else(|e| e.into_inner()).insert(key, built);
}

fn create_initial_theme_features_uncached(ctx: &Ctx) {
    let t = |s: &str| rf_l10n::__(ctx, s, "default");
    let simple = |name: &str, desc: &str| {
        let _ = register_theme_feature(ctx, name, json!({"description": t(desc), "show_in_rest": true}), None);
    };
    simple("align-wide", "Whether theme opts in to wide alignment CSS class.");
    simple("automatic-feed-links", "Whether posts and comments RSS feed links are added to head.");
    simple("block-templates", "Whether a theme uses block-based templates.");
    simple("block-template-parts", "Whether a theme uses block-based template parts.");
    let _ = register_theme_feature(
        ctx,
        "custom-background",
        json!({
            "description": t("Custom background if defined by the theme."),
            "type": "object",
            "show_in_rest": {"schema": {"properties": {
                "default-image": {"type": "string", "format": "uri"},
                "default-preset": {"type": "string", "enum": ["default", "fill", "fit", "repeat", "custom"]},
                "default-position-x": {"type": "string", "enum": ["left", "center", "right"]},
                "default-position-y": {"type": "string", "enum": ["left", "center", "right"]},
                "default-size": {"type": "string", "enum": ["auto", "contain", "cover"]},
                "default-repeat": {"type": "string", "enum": ["repeat-x", "repeat-y", "repeat", "no-repeat"]},
                "default-attachment": {"type": "string", "enum": ["scroll", "fixed"]},
                "default-color": {"type": "string"}
            }}}
        }),
        None,
    );
    let _ = register_theme_feature(
        ctx,
        "custom-header",
        json!({
            "description": t("Custom header if defined by the theme."),
            "type": "object",
            "show_in_rest": {"schema": {"properties": {
                "default-image": {"type": "string", "format": "uri"},
                "random-default": {"type": "boolean"},
                "width": {"type": "integer"},
                "height": {"type": "integer"},
                "flex-height": {"type": "boolean"},
                "flex-width": {"type": "boolean"},
                "default-text-color": {"type": "string"},
                "header-text": {"type": "boolean"},
                "uploads": {"type": "boolean"},
                "video": {"type": "boolean"}
            }}}
        }),
        None,
    );
    let _ = register_theme_feature(
        ctx,
        "custom-logo",
        json!({
            "type": "object",
            "description": t("Custom logo if defined by the theme."),
            "show_in_rest": {"schema": {"properties": {
                "width": {"type": "integer"},
                "height": {"type": "integer"},
                "flex-width": {"type": "boolean"},
                "flex-height": {"type": "boolean"},
                "header-text": {"type": "array", "items": {"type": "string"}},
                "unlink-homepage-logo": {"type": "boolean"}
            }}}
        }),
        None,
    );
    simple("customize-selective-refresh-widgets", "Whether the theme enables Selective Refresh for Widgets being managed with the Customizer.");
    simple("dark-editor-style", "Whether theme opts in to the dark editor style UI.");
    simple("disable-custom-colors", "Whether the theme disables custom colors.");
    simple("disable-custom-font-sizes", "Whether the theme disables custom font sizes.");
    simple("disable-custom-gradients", "Whether the theme disables custom gradients.");
    simple("disable-layout-styles", "Whether the theme disables generated layout styles.");
    let array_feature = |name: &str, desc: &str, props: Value| {
        let _ = register_theme_feature(
            ctx,
            name,
            json!({"type": "array", "description": t(desc), "show_in_rest": {"schema": {"items": {"type": "object", "properties": props}}}}),
            None,
        );
    };
    array_feature(
        "editor-color-palette",
        "Custom color palette if defined by the theme.",
        json!({"name": {"type": "string"}, "slug": {"type": "string"}, "color": {"type": "string"}}),
    );
    array_feature(
        "editor-font-sizes",
        "Custom font sizes if defined by the theme.",
        json!({"name": {"type": "string"}, "size": {"type": "number"}, "slug": {"type": "string"}}),
    );
    array_feature(
        "editor-gradient-presets",
        "Custom gradient presets if defined by the theme.",
        json!({"name": {"type": "string"}, "gradient": {"type": "string"}, "slug": {"type": "string"}}),
    );
    array_feature(
        "editor-spacing-sizes",
        "Custom spacing sizes if defined by the theme.",
        json!({"name": {"type": "string"}, "size": {"type": "string"}, "slug": {"type": "string"}}),
    );
    simple("editor-styles", "Whether theme opts in to the editor styles CSS wrapper.");
    let _ = register_theme_feature(
        ctx,
        "html5",
        json!({
            "type": "array",
            "description": t("Allows use of HTML5 markup for search forms, comment forms, comment lists, gallery, and caption."),
            "show_in_rest": {"schema": {"items": {"type": "string", "enum": ["search-form", "comment-form", "comment-list", "gallery", "caption", "script", "style"]}}}
        }),
        None,
    );
    let _ = register_theme_feature(
        ctx,
        "post-formats",
        json!({
            "type": "array",
            "description": t("Post formats supported."),
            "show_in_rest": {
                "name": "formats",
                "schema": {"items": {"type": "string", "enum": rf_models::posts::formats::get_post_format_slugs().into_iter().map(|s| (s.to_string(), json!(s))).collect::<Map<String, Value>>()}, "default": ["standard"]}
            }
        }),
        Some(Arc::new(|formats: &Value| {
            let mut out = vec![json!("standard")];
            if let Value::Array(_) | Value::Object(_) = formats {
                out.extend(list_values(&first_arg(formats)));
            }
            Value::Array(out)
        })),
    );
    let _ = register_theme_feature(
        ctx,
        "post-thumbnails",
        json!({
            "type": "array",
            "description": t("The post types that support thumbnails or true if all post types are supported."),
            "show_in_rest": {"type": ["boolean", "array"], "schema": {"items": {"type": "string"}}}
        }),
        None,
    );
    simple("responsive-embeds", "Whether the theme supports responsive embedded content.");
    simple("title-tag", "Whether the theme can manage the document title tag.");
    simple("wp-block-styles", "Whether theme opts in to default WordPress block styles for viewing.");
}

/// `_add_default_theme_supports()` (on `after_setup_theme`, priority 1): the automatic
/// supports of block themes.
pub fn _add_default_theme_supports(ctx: &Ctx) {
    if !crate::wp_is_block_theme(ctx) {
        return;
    }
    add_theme_support(ctx, "post-thumbnails", vec![]);
    add_theme_support(ctx, "responsive-embeds", vec![]);
    add_theme_support(ctx, "editor-styles", vec![]);
    // Makes block themes support HTML5 by default for the comment block and search form
    // (which use default template functions) and `[caption]` and `[gallery]` shortcodes.
    // Other blocks contain their own HTML5 markup.
    add_theme_support(ctx, "html5", vec![json!(["comment-form", "comment-list", "search-form", "gallery", "caption", "style", "script"])]);
    add_theme_support(ctx, "automatic-feed-links", vec![]);
    add_filter(ctx, "should_load_separate_core_block_assets", "__return_true", 10, |_, _, _| Value::Bool(true));
    add_filter(ctx, "should_load_block_assets_on_demand", "__return_true", 10, |_, _, _| Value::Bool(true));
    // Remove the Menus panel from the Customizer for block themes that support neither
    // menus nor widgets (`customize_panel_active` receives `( $active, $panel_id )`).
    add_filter(ctx, "customize_panel_active", "_add_default_theme_supports::customize_panel_active", 10, |ctx, active, args| {
        let panel_id = args.first().map(to_php_string).unwrap_or_default();
        if panel_id == "nav_menus" && !current_theme_supports(ctx, "menus", &[]) && !current_theme_supports(ctx, "widgets", &[]) {
            return Value::Bool(false);
        }
        active
    });
}

/// `wp_setup_widgets_block_editor()` (on `after_setup_theme`, priority 1).
pub fn wp_setup_widgets_block_editor(ctx: &Ctx) {
    add_theme_support(ctx, "widgets-block-editor", vec![]);
}

/// `wp_enable_block_templates()` (on `after_setup_theme`, priority 1).
pub fn wp_enable_block_templates(ctx: &Ctx) {
    if crate::wp_is_block_theme(ctx) || rf_themejson::theme_env::wp_theme_has_theme_json(ctx) {
        add_theme_support(ctx, "block-templates", vec![]);
    }
}

/// Named callbacks for theme-support arguments that hold PHP callables
/// (`wp-head-callback`, `video-active-callback` ...). `_custom_background_cb` and
/// `is_front_page` are installed by [`crate::register`]; themes add theirs at boot.
#[derive(Default, Clone)]
pub struct ThemeCallbacks {
    pub callbacks: HashMap<String, NamedCallback>,
}

/// A named PHP callable without arguments (`call_user_func( $name )`).
pub type NamedCallback = Arc<dyn Fn(&Ctx) -> Value + Send + Sync>;

/// Calls a named callback (`call_user_func( $name )`); `None` when it is not callable.
pub fn call_named(ctx: &Ctx, name: &str) -> Option<Value> {
    let f = ctx.reg::<ThemeCallbacks>().and_then(|r| r.callbacks.get(name).cloned())?;
    Some(f(ctx))
}

/// Whether a named callback exists (`is_callable( $name )`).
pub fn is_callable(ctx: &Ctx, name: &str) -> bool {
    ctx.reg::<ThemeCallbacks>().is_some_and(|r| r.callbacks.contains_key(name))
}

/// `_custom_header_background_just_in_time()` (on `wp_loaded`).
pub fn _custom_header_background_just_in_time(ctx: &Ctx) {
    if current_theme_supports(ctx, "custom-header", &[]) {
        // In case any constants were defined after an add_custom_image_header() call, re-run.
        add_theme_support(ctx, "custom-header", vec![json!({"__jit": true})]);
        let cb = get_theme_support_arg(ctx, "custom-header", "wp-head-callback");
        if truthy(&cb) {
            add_named_wp_head(ctx, &to_php_string(&cb));
        }
    }
    if current_theme_supports(ctx, "custom-background", &[]) {
        // In case any constants were defined after an add_custom_background() call, re-run.
        add_theme_support(ctx, "custom-background", vec![json!({"__jit": true})]);
        let cb = get_theme_support_arg(ctx, "custom-background", "wp-head-callback");
        add_named_wp_head(ctx, &to_php_string(&cb));
    }
}

fn add_named_wp_head(ctx: &Ctx, name: &str) {
    if name.is_empty() {
        return;
    }
    let owned = name.to_string();
    rf_core::hooks::add_action(ctx, "wp_head", name, 10, move |ctx, _| {
        if call_named(ctx, &owned).is_none() {
            tracing::warn!("wp_head callback {owned} is not callable");
        }
    });
}

/// `_custom_logo_header_styles()` (on `wp_head`).
pub fn _custom_logo_header_styles(ctx: &Ctx) {
    if !current_theme_supports(ctx, "custom-header", &[json!("header-text")])
        && truthy(&get_theme_support_arg(ctx, "custom-logo", "header-text"))
        && !truthy(&crate::mods::get_theme_mod(ctx, "header_text", Value::Bool(true)))
    {
        let classes = match get_theme_support_arg(ctx, "custom-logo", "header-text") {
            v @ (Value::Array(_) | Value::Object(_)) => list_values(&v),
            v => vec![v],
        };
        let classes: Vec<String> = classes.iter().map(|c| rf_formatting::sanitize::sanitize_html_class(ctx, &to_php_string(c), "")).collect();
        let classes = format!(".{}", classes.join(", ."));
        ctx.echo("\t\t<!-- Custom Logo: hide header text -->\n\t\t<style id=\"custom-logo-css\">\n\t\t\t");
        ctx.echo(&classes);
        ctx.echo(" {\n\t\t\t\tposition: absolute;\n\t\t\t\tclip-path: inset(50%);\n\t\t\t}\n\t\t</style>\n\t\t");
    }
}

// ---------------------------------------------------------------------------------------
// rf-themejson integration
// ---------------------------------------------------------------------------------------

fn push_supports_to_theme_env(ctx: &Ctx) {
    let features = theme_features(ctx);
    rf_themejson::theme_env::update_theme_env(ctx, |e| e.theme_supports = features);
}

/// Builds rf-themejson's [`ThemeEnv`] from this crate's theme functions (stylesheet,
/// template, directories and URIs with all their filters, text domain, theme features).
pub fn build_theme_env(ctx: &Ctx) -> ThemeEnv {
    let stylesheet = crate::dirs::get_stylesheet(ctx);
    let template = crate::dirs::get_template(ctx);
    let theme = crate::themes::wp_get_theme(ctx, "", "");
    ThemeEnv {
        stylesheet,
        template,
        stylesheet_dir: crate::dirs::get_stylesheet_directory(ctx).into(),
        template_dir: crate::dirs::get_template_directory(ctx).into(),
        stylesheet_uri: crate::dirs::get_stylesheet_directory_uri(ctx),
        template_uri: crate::dirs::get_template_directory_uri(ctx),
        text_domain: {
            let d = theme.get_str(ctx, "TextDomain");
            if d.is_empty() { theme.get_stylesheet().to_string() } else { d }
        },
        theme_supports: theme_features(ctx),
    }
}

/// Installs [`build_theme_env`] as rf-themejson's theme environment for this request (call
/// after `setup_theme`, after switching themes, or whenever theme filters change).
pub fn sync_theme_env(ctx: &Ctx) {
    let env = build_theme_env(ctx);
    rf_themejson::theme_env::set_theme_env(ctx, env);
}
