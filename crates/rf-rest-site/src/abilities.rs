//! The Abilities API (wp-includes/abilities-api.php, abilities.php, abilities-api/*,
//! json-schema.php) and the `wp-abilities/v1` controllers
//! (`WP_REST_Abilities_V1_Categories_Controller`, `WP_REST_Abilities_V1_List_Controller`,
//! `WP_REST_Abilities_V1_Run_Controller`).
//!
//! The registries are per request ([`AbilitiesState`]) and initialised lazily like PHP's
//! `get_instance()`: the first use fires `wp_abilities_api_categories_init` (then
//! `wp_abilities_api_init` for the abilities registry), on which the core categories and
//! abilities are registered at priority 10 (default-filters.php). Other crates register
//! their own on the same actions with [`wp_register_ability_category`] /
//! [`wp_register_ability`].
//!
//! Callbacks return PHP's `mixed`: a `Value`, where a `WP_Error` is its
//! [`WpError::to_value`] form. Filters receive an ability as [`Ability::to_value`].

use crate::base::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, did_action, do_action, doing_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// An ability callback: `( $input )` when the ability has an input schema, `()` otherwise
/// (`None`). Returns PHP's `mixed` (a `WP_Error` as [`WpError::to_value`]).
pub type AbilityCallback = Arc<dyn Fn(&Ctx, Option<&Value>) -> Value + Send + Sync>;

/// `wp_register_ability()` args: the data properties (`label`, `description`, `category`,
/// `input_schema`, `output_schema`, `meta`) and the two callbacks.
#[derive(Clone, Default)]
pub struct AbilityArgs {
    pub props: Map<String, Value>,
    pub execute_callback: Option<AbilityCallback>,
    pub permission_callback: Option<AbilityCallback>,
}

/// `WP_Ability`.
#[derive(Clone)]
pub struct Ability {
    pub name: String,
    pub label: String,
    pub description: String,
    pub category: String,
    pub input_schema: Value,
    pub output_schema: Value,
    pub meta: Map<String, Value>,
    execute_callback: AbilityCallback,
    permission_callback: AbilityCallback,
}

/// `WP_Ability_Category`.
#[derive(Clone, Debug)]
pub struct AbilityCategory {
    pub slug: String,
    pub label: String,
    pub description: String,
    pub meta: Value,
}

/// Per-request registries (`None` until the registry's `get_instance()`).
#[derive(Default)]
pub struct AbilitiesState {
    categories: Option<IndexMap<String, AbilityCategory>>,
    abilities: Option<IndexMap<String, Ability>>,
}

fn state(ctx: &Ctx) -> Rc<RefCell<AbilitiesState>> {
    ctx.st::<AbilitiesState>()
}

fn wp_error_value(code: &str, message: String) -> Value {
    WpError::new(code, message).to_value()
}

/// `WP_Ability_Categories_Registry::get_instance()`: `false` before `init`.
fn categories_registry(ctx: &Ctx) -> bool {
    if did_action(ctx, "init") == 0 {
        return false;
    }
    let first = state(ctx).borrow().categories.is_none();
    if first {
        state(ctx).borrow_mut().categories = Some(IndexMap::new());
        do_action(ctx, "wp_abilities_api_categories_init", &[Value::Null]);
    }
    true
}

/// `WP_Abilities_Registry::get_instance()`: `false` before `init`.
fn abilities_registry(ctx: &Ctx) -> bool {
    if did_action(ctx, "init") == 0 {
        return false;
    }
    let first = state(ctx).borrow().abilities.is_none();
    if first {
        state(ctx).borrow_mut().abilities = Some(IndexMap::new());
        categories_registry(ctx);
        do_action(ctx, "wp_abilities_api_init", &[Value::Null]);
    }
    true
}

fn non_empty_string(v: Option<&Value>) -> Option<String> {
    v.filter(|v| v.is_string() && truthy(v)).map(to_php_string)
}

fn is_php_array(v: &Value) -> bool {
    v.is_object() || v.is_array()
}

// --- categories ---------------------------------------------------------------------------

/// `wp_register_ability_category( $slug, $args )`: only while `wp_abilities_api_categories_init`
/// runs; `None` on invalid input (PHP's `_doing_it_wrong()` notices are not emitted).
pub fn wp_register_ability_category(ctx: &Ctx, slug: &str, args: &Map<String, Value>) -> Option<AbilityCategory> {
    if !doing_action(ctx, Some("wp_abilities_api_categories_init")) || !categories_registry(ctx) {
        return None;
    }
    if wp_has_ability_category(ctx, slug) {
        return None;
    }
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^[a-z0-9]+(?:-[a-z0-9]+)*$").expect("regex"));
    if !RE.is_match(slug) {
        return None;
    }
    let args = obj(apply_filters(ctx, "wp_register_ability_category_args", Value::Object(args.clone()), &[json!(slug)]));
    let label = non_empty_string(args.get("label"))?;
    let description = non_empty_string(args.get("description"))?;
    let meta = args.get("meta").filter(|m| !m.is_null()).cloned().unwrap_or(json!([]));
    if !is_php_array(&meta) {
        return None;
    }
    let category = AbilityCategory { slug: slug.to_string(), label, description, meta };
    state(ctx).borrow_mut().categories.get_or_insert_with(IndexMap::new).insert(slug.to_string(), category.clone());
    Some(category)
}

/// `wp_unregister_ability_category( $slug )`.
pub fn wp_unregister_ability_category(ctx: &Ctx, slug: &str) -> Option<AbilityCategory> {
    if !categories_registry(ctx) {
        return None;
    }
    state(ctx).borrow_mut().categories.as_mut()?.shift_remove(slug)
}

/// `wp_has_ability_category( $slug )`.
pub fn wp_has_ability_category(ctx: &Ctx, slug: &str) -> bool {
    wp_get_ability_category(ctx, slug).is_some()
}

/// `wp_get_ability_category( $slug )`.
pub fn wp_get_ability_category(ctx: &Ctx, slug: &str) -> Option<AbilityCategory> {
    if !categories_registry(ctx) {
        return None;
    }
    state(ctx).borrow().categories.as_ref()?.get(slug).cloned()
}

/// `wp_get_ability_categories()`.
pub fn wp_get_ability_categories(ctx: &Ctx) -> Vec<AbilityCategory> {
    if !categories_registry(ctx) {
        return Vec::new();
    }
    state(ctx).borrow().categories.as_ref().map(|c| c.values().cloned().collect()).unwrap_or_default()
}

// --- abilities ----------------------------------------------------------------------------

/// `WP_Ability::$default_annotations`.
fn default_annotations() -> Map<String, Value> {
    obj(json!({"readonly": null, "destructive": null, "idempotent": null}))
}

/// `wp_parse_args( $args, $defaults )` on maps (`array_merge( $defaults, $args )`).
fn parse_args(args: Map<String, Value>, defaults: Map<String, Value>) -> Map<String, Value> {
    let mut out = defaults;
    for (k, v) in args {
        out.insert(k, v);
    }
    out
}

impl Ability {
    /// `new WP_Ability( $name, $args )` (`prepare_properties()`); `None` where PHP throws
    /// `InvalidArgumentException`.
    fn new(name: &str, args: AbilityArgs) -> Option<Ability> {
        let p = &args.props;
        let label = non_empty_string(p.get("label"))?;
        let description = non_empty_string(p.get("description"))?;
        let category = non_empty_string(p.get("category"))?;
        let execute_callback = args.execute_callback?;
        let permission_callback = args.permission_callback?;
        let set = |k: &str| p.get(k).filter(|v| !v.is_null());
        for k in ["input_schema", "output_schema", "meta"] {
            if set(k).is_some_and(|v| !is_php_array(v)) {
                return None;
            }
        }
        let meta = set("meta").map(rf_rest::util::to_map).unwrap_or_default();
        if meta.get("annotations").is_some_and(|v| !v.is_null() && !is_php_array(v)) {
            return None;
        }
        for k in ["show_in_rest", "public"] {
            if meta.get(k).is_some_and(|v| !v.is_null() && !v.is_boolean()) {
                return None;
            }
        }
        let mut meta = parse_args(meta, obj(json!({"annotations": default_annotations()})));
        let annotations = meta.get("annotations").map(rf_rest::util::to_map).unwrap_or_default();
        meta.insert("annotations".into(), Value::Object(parse_args(annotations, default_annotations())));
        let nn = |v: Option<&Value>| v.filter(|v| !v.is_null()).cloned();
        let show_in_rest = nn(meta.get("show_in_rest")).or_else(|| nn(meta.get("public"))).unwrap_or(json!(false));
        meta.insert("show_in_rest".into(), show_in_rest);
        let public = nn(meta.get("public")).unwrap_or(json!(false));
        meta.insert("public".into(), public);
        Some(Ability {
            name: name.to_string(),
            label,
            description,
            category,
            input_schema: set("input_schema").cloned().unwrap_or(json!([])),
            output_schema: set("output_schema").cloned().unwrap_or(json!([])),
            meta,
            execute_callback,
            permission_callback,
        })
    }

    /// The ability as filters receive it (its public properties).
    pub fn to_value(&self) -> Value {
        json!({
            "name": self.name,
            "label": self.label,
            "description": self.description,
            "category": self.category,
            "input_schema": self.input_schema,
            "output_schema": self.output_schema,
            "meta": self.meta,
        })
    }

    /// `get_meta_item( $key, $default_value )`.
    pub fn get_meta_item(&self, key: &str) -> Value {
        self.meta.get(key).cloned().unwrap_or(Value::Null)
    }

    fn has_input_schema(&self) -> bool {
        truthy(&self.input_schema)
    }

    /// `invoke_callback( $callback, $input )`.
    fn invoke(&self, ctx: &Ctx, cb: &AbilityCallback, input: &Value) -> Value {
        if self.has_input_schema() { cb(ctx, Some(input)) } else { cb(ctx, None) }
    }

    /// `normalize_input( $input )`.
    pub fn normalize_input(&self, ctx: &Ctx, input: Value) -> Value {
        let mut input = input;
        if input.is_null()
            && let Some(d) = self.input_schema.get("default")
        {
            input = d.clone();
        }
        apply_filters(ctx, "wp_ability_normalize_input", input, &[json!(self.name), self.to_value()])
    }

    /// The `wp_ability_validate_{input,output}` tail of `validate_input()` / `validate_output()`.
    fn filter_validity(&self, ctx: &Ctx, kind: &str, is_valid: Value, value: &Value) -> Result<(), WpError> {
        let validity = apply_filters(ctx, &format!("wp_ability_validate_{kind}"), is_valid, &[value.clone(), json!(self.name)]);
        if validity == json!(false) {
            let msg = if kind == "input" { "Invalid input." } else { "Invalid output." };
            return Err(WpError::new(format!("ability_invalid_{kind}"), t(ctx, msg)));
        }
        match WpError::from_value(&validity) {
            Some(e) if e.has_errors() => Err(e),
            _ => Ok(()),
        }
    }

    /// `validate_input( $input )`.
    pub fn validate_input(&self, ctx: &Ctx, input: &Value) -> Result<(), WpError> {
        if !self.has_input_schema() {
            if input.is_null() {
                return Ok(());
            }
            let msg = t(ctx, "Ability \"%s\" does not define an input schema required to validate the provided input.").replace("%s", &self.name);
            return Err(WpError::new("ability_missing_input_schema", msg));
        }
        let is_valid = match rf_rest::schema::rest_validate_value_from_schema(ctx, input, &self.input_schema, "input") {
            Ok(()) => json!(true),
            Err(e) => wp_error_value(
                "ability_invalid_input",
                t(ctx, "Ability \"%1$s\" has invalid input. Reason: %2$s").replace("%1$s", &self.name).replace("%2$s", e.get_error_message()),
            ),
        };
        self.filter_validity(ctx, "input", is_valid, input)
    }

    /// `validate_output( $output )`.
    fn validate_output(&self, ctx: &Ctx, output: &Value) -> Result<(), WpError> {
        let is_valid = if !truthy(&self.output_schema) {
            json!(true)
        } else {
            match rf_rest::schema::rest_validate_value_from_schema(ctx, output, &self.output_schema, "output") {
                Ok(()) => json!(true),
                Err(e) => wp_error_value(
                    "ability_invalid_output",
                    t(ctx, "Ability \"%1$s\" has invalid output. Reason: %2$s").replace("%1$s", &self.name).replace("%2$s", e.get_error_message()),
                ),
            }
        };
        self.filter_validity(ctx, "output", is_valid, output)
    }

    /// `check_permissions( $input )`: `true`, `false` or a `WP_Error` value.
    pub fn check_permissions(&self, ctx: &Ctx, input: &Value) -> Value {
        let permission = self.invoke(ctx, &self.permission_callback, input);
        let result = apply_filters(ctx, "wp_ability_permission_result", permission, &[json!(self.name), input.clone(), self.to_value()]);
        if result.is_boolean() || WpError::is_wp_error(&result) { result } else { json!(false) }
    }

    /// `execute( $input )`: the result, or a `WP_Error` value.
    pub fn execute(&self, ctx: &Ctx, input: Value) -> Value {
        do_action(ctx, "wp_ability_invoked", &[json!(self.name), input.clone(), self.to_value()]);
        if has_filter(ctx, "wp_pre_execute_ability") {
            let sentinel = json!({"__wp_filter_sentinel": format!("{:p}", self)});
            let pre = apply_filters(ctx, "wp_pre_execute_ability", sentinel.clone(), &[json!(self.name), input.clone(), self.to_value()]);
            if pre != sentinel {
                return pre;
            }
        }
        let input = self.normalize_input(ctx, input);
        if WpError::is_wp_error(&input) {
            return input;
        }
        if let Err(e) = self.validate_input(ctx, &input) {
            return e.to_value();
        }
        if self.check_permissions(ctx, &input) != json!(true) {
            return wp_error_value("ability_invalid_permissions", t(ctx, "Ability \"%s\" does not have necessary permission.").replace("%s", &self.name));
        }
        do_action(ctx, "wp_before_execute_ability", &[json!(self.name), input.clone(), self.to_value()]);
        let result = self.invoke(ctx, &self.execute_callback, &input);
        let result = apply_filters(ctx, "wp_ability_execute_result", result, &[json!(self.name), input.clone(), self.to_value()]);
        if WpError::is_wp_error(&result) {
            return result;
        }
        if let Err(e) = self.validate_output(ctx, &result) {
            return e.to_value();
        }
        do_action(ctx, "wp_after_execute_ability", &[json!(self.name), input, result.clone(), self.to_value()]);
        result
    }
}

/// `wp_register_ability( $name, $args )`: only while `wp_abilities_api_init` runs; `None`
/// on invalid input (PHP's `_doing_it_wrong()` notices are not emitted). The
/// `wp_register_ability_args` filter sees `args.props`.
pub fn wp_register_ability(ctx: &Ctx, name: &str, args: AbilityArgs) -> Option<Ability> {
    if !doing_action(ctx, Some("wp_abilities_api_init")) || !abilities_registry(ctx) {
        return None;
    }
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^[a-z0-9-]+/[a-z0-9-]+$").expect("regex"));
    if !RE.is_match(name) || wp_has_ability(ctx, name) {
        return None;
    }
    let mut args = args;
    args.props = obj(apply_filters(ctx, "wp_register_ability_args", Value::Object(args.props), &[json!(name)]));
    if let Some(c) = args.props.get("category").filter(|c| !c.is_null())
        && !wp_has_ability_category(ctx, &to_php_string(c))
    {
        return None;
    }
    let ability = Ability::new(name, args)?;
    state(ctx).borrow_mut().abilities.get_or_insert_with(IndexMap::new).insert(name.to_string(), ability.clone());
    Some(ability)
}

/// `wp_unregister_ability( $name )`.
pub fn wp_unregister_ability(ctx: &Ctx, name: &str) -> Option<Ability> {
    if !abilities_registry(ctx) {
        return None;
    }
    state(ctx).borrow_mut().abilities.as_mut()?.shift_remove(name)
}

/// `wp_has_ability( $name )`.
pub fn wp_has_ability(ctx: &Ctx, name: &str) -> bool {
    wp_get_ability(ctx, name).is_some()
}

/// `wp_get_ability( $name )`.
pub fn wp_get_ability(ctx: &Ctx, name: &str) -> Option<Ability> {
    if !abilities_registry(ctx) {
        return None;
    }
    state(ctx).borrow().abilities.as_ref()?.get(name).cloned()
}

/// `wp_get_abilities( $args )` query args.
#[derive(Clone, Default)]
pub struct AbilitiesQuery {
    pub category: Option<String>,
    pub namespace: Option<String>,
    pub meta: Option<Map<String, Value>>,
    pub item_include_callback: Option<Arc<dyn Fn(&Ability) -> bool>>,
    pub result_callback: Option<Arc<dyn Fn(Vec<Ability>) -> Vec<Ability>>>,
}

impl AbilitiesQuery {
    /// The query as the `wp_get_abilities_*` filters receive it.
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        if let Some(c) = &self.category {
            m.insert("category".into(), json!(c));
        }
        if let Some(n) = &self.namespace {
            m.insert("namespace".into(), json!(n));
        }
        if let Some(x) = &self.meta {
            m.insert("meta".into(), Value::Object(x.clone()));
        }
        map_or_list(m)
    }
}

/// `_wp_get_abilities_match_meta( $meta, $conditions )` (strict comparison).
fn match_meta(meta: &Map<String, Value>, conditions: &Map<String, Value>) -> bool {
    conditions.iter().all(|(key, value)| match meta.get(key) {
        None => false,
        Some(m) if is_php_array(value) => is_php_array(m) && match_meta(&rf_rest::util::to_map(m), &rf_rest::util::to_map(value)),
        Some(m) => m == value,
    })
}

/// `wp_get_abilities( $args )`.
pub fn wp_get_abilities(ctx: &Ctx, args: &AbilitiesQuery) -> Vec<Ability> {
    if !abilities_registry(ctx) {
        return Vec::new();
    }
    let all: Vec<Ability> = state(ctx).borrow().abilities.as_ref().map(|a| a.values().cloned().collect()).unwrap_or_default();
    let category = args.category.clone().unwrap_or_default();
    let namespace = args.namespace.as_ref().map(|n| format!("{}/", n.trim_end_matches('/'))).unwrap_or_default();
    let meta = args.meta.clone().unwrap_or_default();
    let args_value = args.to_value();
    let mut matched = Vec::new();
    for ability in all {
        if (!category.is_empty() && ability.category != category)
            || (!namespace.is_empty() && !ability.name.starts_with(&namespace))
            || (!meta.is_empty() && !match_meta(&ability.meta, &meta))
        {
            continue;
        }
        let mut include = args.item_include_callback.as_ref().is_none_or(|f| f(&ability));
        if has_filter(ctx, "wp_get_abilities_item_include") {
            include = truthy(&apply_filters(ctx, "wp_get_abilities_item_include", json!(include), &[ability.to_value(), args_value.clone()]));
        }
        if include {
            matched.push(ability);
        }
    }
    if let Some(f) = &args.result_callback {
        matched = f(matched);
    }
    if has_filter(ctx, "wp_get_abilities_result") {
        let as_map: Map<String, Value> = matched.iter().map(|a| (a.name.clone(), a.to_value())).collect();
        let filtered = apply_filters(ctx, "wp_get_abilities_result", Value::Object(as_map), &[args_value]);
        let names: Vec<String> = rf_rest::util::to_map(&filtered)
            .into_iter()
            .map(|(k, v)| v.get("name").map(to_php_string).unwrap_or(k))
            .collect();
        let registered = state(ctx).borrow().abilities.clone().unwrap_or_default();
        matched = names.iter().filter_map(|n| registered.get(n).cloned()).collect();
    }
    matched
}

// --- core categories and abilities (abilities.php) ----------------------------------------

/// `wp_register_core_ability_categories()`.
pub fn wp_register_core_ability_categories(ctx: &Ctx) {
    wp_register_ability_category(ctx, "site", &obj(json!({"label": t(ctx, "Site"), "description": t(ctx, "Abilities that retrieve or modify site information and settings.")})));
    wp_register_ability_category(ctx, "user", &obj(json!({"label": t(ctx, "User"), "description": t(ctx, "Abilities that retrieve or modify user information and settings.")})));
}

fn field(ctx: &Ctx, ty: &str, title: &str, description: &str) -> Value {
    json!({"type": ty, "title": t(ctx, title), "description": t(ctx, description)})
}

/// The `fields` input schema of the core abilities.
fn fields_input(ctx: &Ctx, fields: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": {
            "fields": {
                "type": "array",
                "items": {"type": "string", "enum": fields},
                "description": t(ctx, "Optional: Limit response to specific fields. If omitted, all fields are returned."),
            }
        },
        "additionalProperties": false,
        "default": [],
    })
}

fn readonly_meta() -> Value {
    json!({"annotations": {"readonly": true, "destructive": false, "idempotent": true}, "public": true})
}

/// `! empty( $input['fields'] ) ? $input['fields'] : $all` (for an array `$input`).
fn requested_fields(input: Option<&Value>, all: &[&str]) -> Vec<String> {
    let fields = input.filter(|i| is_php_array(i)).and_then(|i| i.get("fields")).filter(|f| truthy(f));
    match fields {
        Some(f) => rf_rest::util::to_map(f).values().map(to_php_string).collect(),
        None => all.iter().map(|s| s.to_string()).collect(),
    }
}

/// `array_intersect_key( $all, array_flip( $requested ) )`.
fn intersect(all: Map<String, Value>, requested: &[String]) -> Value {
    map_or_list(all.into_iter().filter(|(k, _)| requested.contains(k)).collect())
}

fn ability(ctx: &Ctx, name: &str, props: Value, execute: impl Fn(&Ctx, Option<&Value>) -> Value + Send + Sync + 'static, cap: Option<&'static str>) {
    let permission = move |ctx: &Ctx, _: Option<&Value>| json!(cap.map_or_else(|| ctx.is_user_logged_in(), |c| can(ctx, c)));
    wp_register_ability(ctx, name, AbilityArgs { props: obj(props), execute_callback: Some(Arc::new(execute)), permission_callback: Some(Arc::new(permission)) });
}

/// `wp_register_core_abilities()`.
pub fn wp_register_core_abilities(ctx: &Ctx) {
    const SITE: [&str; 8] = ["name", "description", "url", "wpurl", "admin_email", "charset", "language", "version"];
    let site_props = json!({
        "name": field(ctx, "string", "Site Title", "The site title."),
        "description": field(ctx, "string", "Tagline", "The site tagline."),
        "url": field(ctx, "string", "Site Address (URL)", "The public URL where visitors access the site. May differ from the WordPress installation URL."),
        "wpurl": field(ctx, "string", "WordPress Address (URL)", "The URL where WordPress core files are served. May differ from the public site URL."),
        "admin_email": field(ctx, "string", "Administration Email Address", "The site administrator email address."),
        "charset": field(ctx, "string", "Site Charset", "The site character encoding."),
        "language": field(ctx, "string", "Site Language", "The site locale in dash form (e.g. en-US)."),
        "version": field(ctx, "string", "WordPress Version", "The WordPress core version running on this site."),
    });
    let props = json!({
        "label": t(ctx, "Get Site Information"),
        "description": t(ctx, "Returns site information configured in WordPress. By default returns all fields, or optionally a filtered subset."),
        "category": "site",
        "input_schema": fields_input(ctx, &SITE),
        "output_schema": {"type": "object", "properties": site_props, "additionalProperties": false},
        "meta": readonly_meta(),
    });
    let site_info = |ctx: &Ctx, input: Option<&Value>| {
        let mut result = Map::new();
        for f in requested_fields(input, &SITE) {
            let v = if f == "language" { rf_l10n::l10n::get_locale(ctx).replace('_', "-") } else { rf_core::bloginfo::get_bloginfo(ctx, &f, "raw") };
            result.insert(f, json!(v));
        }
        map_or_list(result)
    };
    ability(ctx, "core/get-site-info", props, site_info, Some("manage_options"));

    const USER: [&str; 11] = ["id", "display_name", "user_nicename", "user_login", "roles", "locale", "first_name", "last_name", "nickname", "description", "user_url"];
    let mut roles = field(ctx, "array", "Roles", "Roles assigned to the user, such as administrator, editor, author, contributor, or subscriber.");
    roles["items"] = json!({"type": "string"});
    let user_props = json!({
        "id": field(ctx, "integer", "User ID", "Unique identifier for the user."),
        "display_name": field(ctx, "string", "Display Name", "Public-facing name selected by the user."),
        "user_nicename": field(ctx, "string", "User Nicename", "URL-friendly slug for the user. Defaults to the username."),
        "user_login": field(ctx, "string", "Username", "Login identifier for the user. Cannot be changed once set."),
        "roles": roles,
        "locale": field(ctx, "string", "Language", "Locale code for the user, such as en_US."),
        "first_name": field(ctx, "string", "First Name", "Given name."),
        "last_name": field(ctx, "string", "Last Name", "Family name."),
        "nickname": field(ctx, "string", "Nickname", "Informal name. Defaults to the username."),
        "description": field(ctx, "string", "Biographical Info", "User-authored biography. May be empty."),
        "user_url": field(ctx, "string", "Website", "Personal website URL."),
    });
    let props = json!({
        "label": t(ctx, "Get User Information"),
        "description": t(ctx, "Returns profile details for the current authenticated user to support personalization, auditing, and access-aware behavior. By default returns all fields, or optionally a filtered subset."),
        "category": "user",
        "input_schema": fields_input(ctx, &USER),
        "output_schema": {"type": "object", "properties": user_props, "additionalProperties": false},
        "meta": readonly_meta(),
    });
    let user_info = |ctx: &Ctx, input: Option<&Value>| {
        let requested = requested_fields(input, &USER);
        let u = rf_models::users::wp_get_current_user(ctx);
        let meta = |k: &str| json!(to_php_string(&rf_models::users::get_user_meta(ctx, u.id, k, true)));
        let all = obj(json!({
            "id": u.id,
            "display_name": u.display_name,
            "user_nicename": u.user_nicename,
            "user_login": u.user_login,
            "roles": u.roles,
            "locale": rf_l10n::l10n::get_user_locale(ctx, u.id),
            "first_name": meta("first_name"),
            "last_name": meta("last_name"),
            "nickname": meta("nickname"),
            "description": meta("description"),
            "user_url": u.user_url,
        }));
        intersect(all, &requested)
    };
    ability(ctx, "core/get-user-info", props, user_info, None);

    const ENV: [&str; 4] = ["environment", "php_version", "db_server_info", "wp_version"];
    let mut environment = field(ctx, "string", "Environment Type", "The site's runtime environment classification.");
    environment["enum"] = json!(["production", "staging", "development", "local"]);
    let env_props = json!({
        "environment": environment,
        "php_version": field(ctx, "string", "PHP Version", "The PHP runtime version executing WordPress."),
        "db_server_info": field(ctx, "string", "Database Server Info", "The database server vendor and version string reported by the driver."),
        "wp_version": field(ctx, "string", "WordPress Version", "The WordPress core version running on this site."),
    });
    let props = json!({
        "label": t(ctx, "Get Environment Info"),
        "description": t(ctx, "Returns core details about the site's runtime context for diagnostics and compatibility (environment, PHP runtime, database server info, WordPress version). By default returns all fields, or optionally a filtered subset."),
        "category": "site",
        "input_schema": fields_input(ctx, &ENV),
        "output_schema": {"type": "object", "properties": env_props, "additionalProperties": false},
        "meta": readonly_meta(),
    });
    let env_info = |ctx: &Ctx, input: Option<&Value>| {
        let requested = requested_fields(input, &ENV);
        let all = obj(json!({
            "environment": rf_auth::request::wp_get_environment_type(ctx),
            "php_version": rf_theme::util::PHP_VERSION,
            "db_server_info": ctx.db().db_version().unwrap_or_default(),
            "wp_version": rf_core::bloginfo::get_bloginfo(ctx, "version", "raw"),
        }));
        intersect(all, &requested)
    };
    ability(ctx, "core/get-environment-info", props, env_info, Some("manage_options"));
}

/// default-filters.php: the core categories / abilities on the registries' init actions.
pub fn register_hooks(hooks: &mut rf_core::hooks::Hooks) {
    hooks.add_action("wp_abilities_api_categories_init", "wp_register_core_ability_categories", 10, |ctx, _| wp_register_core_ability_categories(ctx));
    hooks.add_action("wp_abilities_api_init", "wp_register_core_abilities", 10, |ctx, _| wp_register_core_abilities(ctx));
}

// --- json-schema.php ----------------------------------------------------------------------

/// `wp_get_json_schema_allowed_keywords( 'draft-04' )`.
fn allowed_keywords(ctx: &Ctx) -> Vec<String> {
    let mut k: Vec<String> = ["$schema", "id", "$ref"].iter().map(|s| s.to_string()).collect();
    k.extend(rf_rest::schema::rest_get_allowed_schema_keywords().into_iter().map(String::from));
    k.extend(["required", "allOf", "not", "definitions", "dependencies", "additionalItems"].iter().map(|s| s.to_string()));
    if !has_filter(ctx, "wp_json_schema_allowed_keywords") {
        return k;
    }
    let v = apply_filters(ctx, "wp_json_schema_allowed_keywords", json!(k), &[json!("draft-04")]);
    rf_rest::util::to_map(&v).values().map(to_php_string).collect()
}

/// `wp_is_numeric_array()` (a list, or a map without string keys).
fn is_numeric_array(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(m) => m.keys().all(|k| k.parse::<i64>().is_ok_and(|n| n.to_string() == *k)),
        _ => false,
    }
}

fn is_assoc(v: &Value) -> bool {
    is_php_array(v) && !is_numeric_array(v)
}

/// `wp_prepare_json_schema_for_client( $schema )`.
pub fn wp_prepare_json_schema_for_client(ctx: &Ctx, schema: &Value) -> Value {
    prepare_schema(schema, &allowed_keywords(ctx))
}

fn prepare_children(v: &mut Value, allowed: &[String]) {
    match v {
        Value::Object(m) => m.values_mut().filter(|c| is_assoc(c)).for_each(|c| *c = prepare_schema(c, allowed)),
        Value::Array(a) => a.iter_mut().filter(|c| is_assoc(c)).for_each(|c| *c = prepare_schema(c, allowed)),
        _ => {}
    }
}

/// `_wp_prepare_json_schema_for_client_with_allowed_keywords()`.
fn prepare_schema(schema: &Value, allowed: &[String]) -> Value {
    let Value::Object(m) = schema else {
        return if schema.is_array() { json!([]) } else { schema.clone() };
    };
    let mut m = m.clone();
    if m.get("type") == Some(&json!("object"))
        && let Some(d) = m.get_mut("default")
        && (d == &json!([]) || d == &json!({}))
    {
        *d = json!({});
    }
    m.retain(|k, _| allowed.iter().any(|a| a == k));
    if let Some(props) = m.get("properties").filter(|p| is_php_array(p)).cloned() {
        let has_required_array = m.get("required").is_some_and(is_php_array);
        let mut required = Vec::new();
        let mut props = props;
        let mut strip = |key: String, p: &mut Value| {
            if is_assoc(p)
                && let Some(Value::Bool(r)) = p.get("required").cloned()
            {
                if !has_required_array && r {
                    required.push(json!(key));
                }
                if let Value::Object(pm) = p {
                    pm.shift_remove("required");
                }
            }
        };
        match &mut props {
            Value::Object(pm) => pm.iter_mut().for_each(|(k, p)| strip(k.clone(), p)),
            Value::Array(pa) => pa.iter_mut().enumerate().for_each(|(i, p)| strip(i.to_string(), p)),
            _ => {}
        }
        m.insert("properties".into(), props);
        if !has_required_array && !required.is_empty() {
            m.insert("required".into(), Value::Array(required));
        }
    }
    if m.get("required").is_some_and(Value::is_boolean) {
        m.shift_remove("required");
    }
    for k in ["properties", "patternProperties", "definitions", "dependencies"] {
        if let Some(v) = m.get_mut(k) {
            prepare_children(v, allowed);
        }
    }
    for k in ["not", "additionalProperties", "additionalItems"] {
        if let Some(v) = m.get_mut(k).filter(|v| is_assoc(v)) {
            *v = prepare_schema(v, allowed);
        }
    }
    if let Some(items) = m.get_mut("items").filter(|v| is_php_array(v)) {
        if is_numeric_array(items) {
            prepare_children(items, allowed);
        } else {
            *items = prepare_schema(items, allowed);
        }
    }
    for k in ["anyOf", "oneOf", "allOf"] {
        if let Some(v) = m.get_mut(k) {
            prepare_children(v, allowed);
        }
    }
    Value::Object(m)
}

// --- REST controllers ---------------------------------------------------------------------

const NAMESPACE: &str = "wp-abilities/v1";

/// The shared `WP_REST_Controller` behaviour of the three controllers, over the item schema
/// of PHP's route index.
struct Controller {
    base: &'static str,
    item_schema: Value,
    cache: SchemaCache,
}

impl RestController for Controller {
    fn namespace(&self) -> String {
        NAMESPACE.into()
    }
    fn rest_base(&self) -> String {
        self.base.into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.cache
    }
    fn build_item_schema(&self, _: &Ctx) -> Value {
        self.item_schema.clone()
    }
}

impl Controller {
    fn new(ctx: &Ctx, base: &'static str) -> Controller {
        Controller { base, item_schema: crate::misc::route_schema(ctx, &format!("/{NAMESPACE}/{base}")), cache: SchemaCache::default() }
    }

    /// Context filtering, additional fields and `_links` of `prepare_item_for_response()`.
    fn prepare(&self, ctx: &Ctx, data: Value, request: &RestRequest, links: &[(&str, String)]) -> RfResult<RestResponse> {
        let context = request.get_param("context");
        let context = if context.is_null() { "view".to_string() } else { to_php_string(&context) };
        let data = self.add_additional_fields_to_object(ctx, data, request)?;
        let data = self.filter_response_by_context(ctx, data, &context);
        let mut response = RestResponse::new(data);
        let fields = self.get_fields_for_response(ctx, request);
        if rf_rest::api::rest_is_field_included("_links", &fields) || rf_rest::api::rest_is_field_included("_embedded", &fields) {
            let mut l = Map::new();
            for (rel, href) in links {
                l.insert(rel.to_string(), json!({"href": href}));
            }
            response.add_links(&l);
        }
        Ok(response)
    }

    /// The paginated collection response of `get_items()`.
    fn paginate<T>(&self, ctx: &Ctx, request: &RestRequest, items: Vec<T>, prepare: impl Fn(&T) -> RfResult<RestResponse>) -> RfResult<RestResponse> {
        let page = rf_core::php::value_intval(&request.get_param("page"));
        let per_page = rf_core::php::value_intval(&request.get_param("per_page")).max(1);
        let total = items.len() as i64;
        let max_pages = (total + per_page - 1) / per_page;
        let mut response = if request.get_method() == "HEAD" {
            RestResponse::new(json!([]))
        } else {
            let offset = ((page - 1) * per_page).max(0) as usize;
            let mut data = Vec::new();
            for item in items.iter().skip(offset).take(per_page as usize) {
                let r = prepare(item)?;
                data.push(self.prepare_response_for_collection(ctx, &r)?);
            }
            RestResponse::new(Value::Array(data))
        };
        response.header("X-WP-Total", json!(total.to_string()), true);
        response.header("X-WP-TotalPages", json!(max_pages.to_string()), true);
        let query = rf_rest::util::urlencode_deep(&Value::Object(request.get_query_params()));
        let base = rf_rest::util::add_query_args(&rf_rest::util::to_map(&query), &rest_url(ctx, &format!("{NAMESPACE}/{}", self.base)));
        if page > 1 {
            response.link_header("prev", &rf_rest::util::add_query_arg("page", &(page - 1).to_string(), &base), &[]);
        }
        if page < max_pages {
            response.link_header("next", &rf_rest::util::add_query_arg("page", &(page + 1).to_string(), &base), &[]);
        }
        Ok(response)
    }
}

fn prepare_category(ctx: &Ctx, c: &Controller, category: &AbilityCategory, request: &RestRequest) -> RfResult<RestResponse> {
    let data = json!({"slug": category.slug, "label": category.label, "description": category.description, "meta": category.meta});
    let links = [
        ("self", rest_url(ctx, &format!("{NAMESPACE}/categories/{}", category.slug))),
        ("collection", rest_url(ctx, &format!("{NAMESPACE}/categories"))),
        ("abilities", rest_url(ctx, &format!("{NAMESPACE}/abilities?category={}", category.slug))),
    ];
    c.prepare(ctx, data, request, &links)
}

/// `WP_REST_Abilities_V1_Categories_Controller::get_items()`.
pub fn categories_get_items(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let c = Controller::new(ctx, "categories");
    c.paginate(ctx, request, wp_get_ability_categories(ctx), |cat| prepare_category(ctx, &c, cat, request))
}

/// `WP_REST_Abilities_V1_Categories_Controller::get_item()`.
pub fn categories_get_item(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let c = Controller::new(ctx, "categories");
    match wp_get_ability_category(ctx, &param(request, "slug")) {
        Some(cat) => prepare_category(ctx, &c, &cat, request),
        None => err("rest_ability_category_not_found", t(ctx, "Ability category not found."), 404),
    }
}

fn prepare_ability(ctx: &Ctx, c: &Controller, ability: &Ability, request: &RestRequest) -> RfResult<RestResponse> {
    let data = json!({
        "name": ability.name,
        "label": ability.label,
        "description": ability.description,
        "category": ability.category,
        "input_schema": wp_prepare_json_schema_for_client(ctx, &ability.input_schema),
        "output_schema": wp_prepare_json_schema_for_client(ctx, &ability.output_schema),
        "meta": ability.meta,
    });
    let links = [
        ("self", rest_url(ctx, &format!("{NAMESPACE}/abilities/{}", ability.name))),
        ("collection", rest_url(ctx, &format!("{NAMESPACE}/abilities"))),
        ("wp:action-run", rest_url(ctx, &format!("{NAMESPACE}/abilities/{}/run", ability.name))),
    ];
    c.prepare(ctx, data, request, &links)
}

/// `WP_REST_Abilities_V1_List_Controller::get_items()`.
pub fn abilities_get_items(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let c = Controller::new(ctx, "abilities");
    let non_empty = |k: &str| Some(request.get_param(k)).filter(truthy);
    let mut meta = non_empty("meta").map(|m| rf_rest::util::to_map(&m)).unwrap_or_default();
    meta.insert("show_in_rest".into(), json!(true));
    let query = AbilitiesQuery {
        category: non_empty("category").map(|v| to_php_string(&v)),
        namespace: non_empty("namespace").map(|v| to_php_string(&v)),
        meta: Some(meta),
        ..Default::default()
    };
    c.paginate(ctx, request, wp_get_abilities(ctx, &query), |a| prepare_ability(ctx, &c, a, request))
}

/// The ability of `$request['name']` when it is shown in REST.
fn rest_ability(ctx: &Ctx, request: &RestRequest) -> Option<Ability> {
    wp_get_ability(ctx, &param(request, "name")).filter(|a| truthy(&a.get_meta_item("show_in_rest")))
}

/// `WP_REST_Abilities_V1_List_Controller::get_item()`.
pub fn abilities_get_item(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    match rest_ability(ctx, request) {
        Some(a) => prepare_ability(ctx, &Controller::new(ctx, "abilities"), &a, request),
        None => err("rest_ability_not_found", t(ctx, "Ability not found."), 404),
    }
}

/// `get_input_from_request()`: the `input` query param (GET / DELETE) or JSON body param.
fn input_from_request(request: &RestRequest) -> Value {
    let params = if matches!(request.get_method().as_str(), "GET" | "DELETE") {
        Value::Object(request.get_query_params())
    } else {
        request.get_json_params().unwrap_or(Value::Null)
    };
    params.get("input").cloned().unwrap_or(Value::Null)
}

/// `ensure_error_status( $error, $status )`.
fn ensure_status(mut e: WpError, status: u16) -> WpError {
    if e.get_error_data(None).and_then(|d| d.get("status")).is_none() {
        e.add_data(json!({"status": status}), None);
    }
    e
}

/// `WP_REST_Abilities_V1_Run_Controller::check_ability_permissions()`.
pub fn run_permissions(ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
    let Some(ability) = rest_ability(ctx, request) else {
        return err("rest_ability_not_found", t(ctx, "Ability not found."), 404);
    };
    // validate_request_method()
    let annotations = ability.get_meta_item("annotations");
    let expected = if annotations.get("readonly").is_some_and(truthy) {
        "GET"
    } else if annotations.get("destructive").is_some_and(truthy) && annotations.get("idempotent").is_some_and(truthy) {
        "DELETE"
    } else {
        "POST"
    };
    if request.get_method() != expected {
        let msg = match expected {
            "GET" => "Read-only abilities require GET method.",
            "DELETE" => "Abilities that perform destructive actions require DELETE method.",
            _ => "Abilities that perform updates require POST method.",
        };
        return err("rest_ability_invalid_method", t(ctx, msg), 405);
    }
    let input = ability.normalize_input(ctx, input_from_request(request));
    if let Some(e) = WpError::from_value(&input) {
        return wp_err(ensure_status(e, 400));
    }
    if let Err(e) = ability.validate_input(ctx, &input) {
        return wp_err(ensure_status(e, 400));
    }
    let result = ability.check_permissions(ctx, &input);
    if let Some(mut e) = WpError::from_value(&result) {
        e.add_data(json!({"status": auth_code(ctx)}), None);
        return wp_err(e);
    }
    if !truthy(&result) {
        return err("rest_ability_cannot_execute", t(ctx, "Sorry, you are not allowed to execute this ability."), auth_code(ctx));
    }
    Ok(true)
}

/// `WP_REST_Abilities_V1_Run_Controller::execute_ability()`.
pub fn run_execute(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let Some(ability) = wp_get_ability(ctx, &param(request, "name")) else {
        return err("rest_ability_not_found", t(ctx, "Ability not found."), 404);
    };
    let result = ability.execute(ctx, input_from_request(request));
    match WpError::from_value(&result) {
        Some(e) => wp_err(e),
        None => Ok(RestResponse::new(result)),
    }
}

/// The `input` arg `sanitize_callback` (`sanitize_input_for_ability()` /
/// `coerce_input_to_schema()`): the input sanitized against the ability's input schema
/// when it validates, else unchanged.
pub fn sanitize_input_for_ability(ctx: &Ctx, input: &Value, request: &RestRequest, _: &str) -> RfResult<Value> {
    let Some(ability) = wp_get_ability(ctx, &param(request, "name")) else {
        return Ok(input.clone());
    };
    if input.is_null() || !ability.has_input_schema() || ability.validate_input(ctx, input).is_err() {
        return Ok(input.clone());
    }
    match rf_rest::schema::rest_sanitize_value_from_schema(ctx, input, &ability.input_schema, "input") {
        Ok(v) if !contains_error(&v) => Ok(v),
        _ => Ok(input.clone()),
    }
}

/// `input_contains_error( $value )`.
fn contains_error(v: &Value) -> bool {
    WpError::is_wp_error(v)
        || match v {
            Value::Array(a) => a.iter().any(contains_error),
            Value::Object(m) => m.values().any(contains_error),
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_schema_for_client() {
        let allowed: Vec<String> = ["type", "properties", "default", "required", "items", "enum"].iter().map(|s| s.to_string()).collect();
        let s = json!({
            "type": "object",
            "default": [],
            "x-custom": 1,
            "properties": {"a": {"type": "string", "required": true, "foo": 1}, "b": {"type": "array", "items": {"type": "string", "bar": 2}, "required": false}},
        });
        assert_eq!(
            prepare_schema(&s, &allowed),
            json!({"type": "object", "default": {}, "properties": {"a": {"type": "string"}, "b": {"type": "array", "items": {"type": "string"}}}, "required": ["a"]})
        );
        assert_eq!(prepare_schema(&json!([]), &allowed), json!([]));
    }

    #[test]
    fn meta_matching_is_strict() {
        let meta = obj(json!({"annotations": {"readonly": true}, "public": true}));
        assert!(match_meta(&meta, &obj(json!({"annotations": {"readonly": true}}))));
        assert!(!match_meta(&meta, &obj(json!({"public": "1"}))));
        assert!(!match_meta(&meta, &obj(json!({"show_in_rest": true}))));
    }
}
