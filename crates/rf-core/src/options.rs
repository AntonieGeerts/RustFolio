//! Options API (`get_option`, `update_option`, `add_option`, `delete_option`), network
//! (site) options and transients, ported from `wp-includes/option.php` with the same
//! `alloptions` / `notoptions` caching and the same filters/actions:
//! `pre_option_{name}`, `pre_option`, `option_{name}`, `default_option_{name}`,
//! `pre_update_option_{name}`, `pre_update_option`, `update_option`, `update_option_{name}`,
//! `updated_option`, `add_option`, `add_option_{name}`, `added_option`, `delete_option`,
//! `delete_option_{name}`, `deleted_option`, `wp_default_autoload_value`, the transient and
//! site-option/site-transient equivalents.
//!
//! Values are cached the way WordPress caches them: the `maybe_serialize()` result, so
//! arrays are serialized strings while scalars written in this request keep their type
//! (`update_option( 'x', false )` then `get_option( 'x' )` gives `false`, not `''`).
//! `sanitize_option()` lives in rf-formatting, which registers an [`OptionSanitizer`] in
//! the app registry.
//!
//! The Settings API registry (`register_setting()`, `unregister_setting()`,
//! `get_registered_settings()`, `filter_default_option()`) is at the end of this module.
//!
//! Without a database (offline apps) every option is "not found" and the default is returned.

use crate::app::Ctx;
use crate::error::{RfError, RfResult};
use crate::hooks::{apply_filters, do_action, has_filter};
use crate::php::{maybe_serialize, maybe_unserialize, to_php_string};
use std::sync::Arc;
use crate::{Value, json};
use indexmap::IndexMap;
use serde_json::Map;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

const OPTIONS_GROUP: &str = "options";

/// Autoload values that mean "load at startup" (`wp_autoload_values_to_autoload()`).
pub const AUTOLOAD_YES: [&str; 4] = ["yes", "on", "auto-on", "auto"];

/// Options that were renamed; reading/writing the old name uses the new one.
const DEPRECATED_KEYS: [(&str, &str); 2] =
    [("blacklist_keys", "disallowed_keys"), ("comment_whitelist", "comment_previously_approved")];

/// `sanitize_option()` implementation, registered by rf-formatting:
/// `b.ext.insert(OptionSanitizer(Arc::new(|ctx, name, value| ...)))`.
pub struct OptionSanitizer(pub SanitizerFn);

/// The `sanitize_option()` implementation type of [`OptionSanitizer`].
pub type SanitizerFn = Arc<dyn Fn(&Ctx, &str, Value) -> Value + Send + Sync>;

/// PHP `maybe_serialize( $value )` as cached by the Options API: arrays/objects (and
/// already-serialized strings) become serialized strings, other scalars keep their type.
pub fn maybe_serialize_value(v: &Value) -> Value {
    match v {
        Value::Array(_) | Value::Object(_) => Value::String(crate::php::serialize(v)),
        Value::String(s) if crate::php::is_serialized(s) => Value::String(crate::php::serialize(v)),
        other => other.clone(),
    }
}

/// PHP `maybe_unserialize( $value )`: only strings are unserialized.
pub fn maybe_unserialize_value(v: &Value) -> Value {
    match v {
        Value::String(s) => maybe_unserialize(s),
        other => other.clone(),
    }
}

/// Per-request option caches (`alloptions` and `notoptions` in the `options` cache group).
#[derive(Default)]
struct OptionCaches {
    all: Option<Rc<IndexMap<String, Value>>>,
    not: HashSet<String>,
}

fn caches(ctx: &Ctx) -> Rc<RefCell<OptionCaches>> {
    ctx.st::<OptionCaches>()
}

/// Forget the cached autoloaded options, `notoptions` and every individually cached option
/// (call after writing to the options table with raw SQL).
pub fn flush_options_cache(ctx: &Ctx) {
    *caches(ctx).borrow_mut() = OptionCaches::default();
    ctx.cache.borrow_mut().flush_group(OPTIONS_GROUP);
}

/// `wp_cache_flush()`: empty the whole object cache, including the option caches.
pub fn wp_cache_flush(ctx: &Ctx) {
    *caches(ctx).borrow_mut() = OptionCaches::default();
    ctx.cache.borrow_mut().flush();
}

fn alloptions_rc(ctx: &Ctx) -> RfResult<Rc<IndexMap<String, Value>>> {
    if let Some(all) = &caches(ctx).borrow().all {
        return Ok(all.clone());
    }
    let mut m = IndexMap::new();
    if ctx.app.has_db() {
        let sql = format!(
            "SELECT option_name, option_value FROM {} WHERE autoload IN ('yes','on','auto-on','auto')",
            ctx.db().options()
        );
        for r in ctx.db().get_results(&sql, ())? {
            m.insert(r.s("option_name").to_string(), Value::String(r.s("option_value").to_string()));
        }
    }
    let rc = Rc::new(m);
    caches(ctx).borrow_mut().all = Some(rc.clone());
    Ok(rc)
}

/// `wp_load_alloptions()`: all autoloaded options as cached (serialized strings, or typed
/// scalars written during this request).
pub fn wp_load_alloptions(ctx: &Ctx) -> RfResult<Map<String, Value>> {
    let all = alloptions_rc(ctx)?;
    let m: Map<String, Value> = all.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    if has_filter(ctx, "alloptions")
        && let Value::Object(m) = apply_filters(ctx, "alloptions", Value::Object(m.clone()), &[])
    {
        return Ok(m);
    }
    Ok(m)
}

fn set_alloption(ctx: &Ctx, name: &str, raw: Option<&Value>) {
    let c = caches(ctx);
    let mut c = c.borrow_mut();
    if let Some(all) = c.all.as_mut() {
        let all = Rc::make_mut(all);
        match raw {
            Some(v) => {
                all.insert(name.to_string(), v.clone());
            }
            None => {
                all.shift_remove(name);
            }
        }
    }
}

/// `isset( $alloptions[ $name ] )`.
fn is_alloption(ctx: &Ctx, name: &str) -> RfResult<bool> {
    Ok(alloptions_rc(ctx)?.get(name).is_some_and(|v| !v.is_null()))
}

fn set_notoption(ctx: &Ctx, name: &str, missing: bool) {
    let c = caches(ctx);
    let mut c = c.borrow_mut();
    if missing {
        c.not.insert(name.to_string());
    } else {
        c.not.remove(name);
    }
}

/// Raw (still serialized) option value from cache/DB, without filters, as a PHP string
/// (`(string)` of a typed cached scalar). `Ok(None)` when the option does not exist (or
/// there is no database). See [`get_raw_option_value`] for the typed cache value.
pub fn get_raw_option(ctx: &Ctx, name: &str) -> RfResult<Option<String>> {
    Ok(get_raw_option_value(ctx, name)?.map(|v| to_php_string(&v)))
}

/// The value `get_option()` unserializes: the cached `maybe_serialize()` result (typed for
/// scalars written in this request) or the database string. Mirrors option.php's lookup
/// order: `alloptions` (`isset()`), `notoptions`, the `options` cache group (a cached
/// `false` is a miss, like `wp_cache_get()`), then the database.
pub fn get_raw_option_value(ctx: &Ctx, name: &str) -> RfResult<Option<Value>> {
    if !ctx.app.has_db() {
        return Ok(None);
    }
    if ctx.installing() {
        let sql = format!("SELECT option_value FROM {} WHERE option_name = ? LIMIT 1", ctx.db().options());
        return Ok(ctx.db().get_row(&sql, (name,)).ok().flatten().map(|r| Value::String(r.s("option_value").to_string())));
    }
    if let Some(v) = alloptions_rc(ctx)?.get(name).filter(|v| !v.is_null()) {
        return Ok(Some(v.clone()));
    }
    if caches(ctx).borrow().not.contains(name) {
        return Ok(None);
    }
    if let Some(v) = ctx.cache.borrow_mut().get(name, OPTIONS_GROUP).filter(|v| *v != Value::Bool(false)) {
        return Ok(Some(v));
    }
    let sql = format!("SELECT option_value FROM {} WHERE option_name = ? LIMIT 1", ctx.db().options());
    match ctx.db().get_row(&sql, (name,))? {
        Some(r) => {
            let v = Value::String(r.s("option_value").to_string());
            ctx.cache.borrow_mut().add(name, v.clone(), OPTIONS_GROUP);
            Ok(Some(v))
        }
        None => {
            set_notoption(ctx, name, true);
            Ok(None)
        }
    }
}

/// `$value === $old_value || maybe_serialize( $value ) === maybe_serialize( $old_value )`
/// with PHP's strict typing (`maybe_serialize()` returns scalars unchanged).
fn same_option_value(a: &Value, b: &Value) -> bool {
    a == b || maybe_serialize_value(a) == maybe_serialize_value(b)
}

fn canonical_name<'a>(ctx: &Ctx, name: &'a str) -> &'a str {
    let name = name.trim();
    if ctx.installing() {
        return name;
    }
    DEPRECATED_KEYS.iter().find(|(old, _)| *old == name).map_or(name, |(_, new)| new)
}

fn protect_special_option(name: &str) -> RfResult<()> {
    if name == "alloptions" || name == "notoptions" {
        return Err(RfError::other(format!("{name} is a protected WP option and may not be modified")));
    }
    Ok(())
}

/// `get_option( $name, $default )` with `$passed_default` explicit.
fn get_option_impl(ctx: &Ctx, name: &str, default: Value, passed_default: bool) -> Value {
    let name = canonical_name(ctx, name);
    if name.is_empty() {
        return Value::Bool(false);
    }
    let args = [json!(name), default.clone()];
    let pre = apply_filters(ctx, &format!("pre_option_{name}"), Value::Bool(false), &args);
    let pre = apply_filters(ctx, "pre_option", pre, &args);
    if pre != Value::Bool(false) {
        return pre;
    }
    let raw = match get_raw_option_value(ctx, name) {
        Ok(v) => v,
        Err(e) => {
            // A missing options table (MySQL error 1146) is the expected "not installed yet"
            // state that install.php handles; WordPress' wpdb stays silent there too.
            let msg = e.to_string();
            if msg.contains("ERROR 1146") {
                tracing::debug!("get_option({name}) failed: {msg}");
            } else {
                tracing::error!("get_option({name}) failed: {msg}");
            }
            None
        }
    };
    // `_config_wp_home()` / `_config_wp_siteurl()` (default filters on option_home/option_siteurl).
    let constant = match name {
        "home" => ctx.cfg().constant("WP_HOME"),
        "siteurl" => ctx.cfg().constant("WP_SITEURL"),
        _ => None,
    };
    if let Some(c) = constant {
        let v = Value::String(crate::util::untrailingslashit(c));
        return apply_filters(ctx, &format!("option_{name}"), v, &[json!(name)]);
    }
    let Some(raw) = raw else {
        return apply_filters(ctx, &format!("default_option_{name}"), default, &[json!(name), Value::Bool(passed_default)]);
    };
    // If home is not set, use siteurl.
    if name == "home" && raw.as_str() == Some("") {
        return get_option(ctx, "siteurl");
    }
    let raw = if matches!(name, "siteurl" | "home" | "category_base" | "tag_base") {
        Value::String(crate::util::untrailingslashit(&to_php_string(&raw)))
    } else {
        raw
    };
    let v = maybe_unserialize_value(&raw);
    apply_filters(ctx, &format!("option_{name}"), v, &[json!(name)])
}

/// `get_option( $name, $default )`. Returns `default` (after `default_option_{name}`) when
/// the option doesn't exist. Values are unserialized.
pub fn get_option_or(ctx: &Ctx, name: &str, default: Value) -> Value {
    get_option_impl(ctx, name, default, true)
}

/// `get_option( $name )` (default `false`).
pub fn get_option(ctx: &Ctx, name: &str) -> Value {
    get_option_impl(ctx, name, Value::Bool(false), false)
}

/// Option as a string (`(string) get_option()`), `""` when missing.
pub fn get_option_str(ctx: &Ctx, name: &str) -> String {
    to_php_string(&get_option(ctx, name))
}

/// Option as an integer (`(int) get_option()`).
pub fn get_option_i64(ctx: &Ctx, name: &str) -> i64 {
    crate::php::value_intval(&get_option(ctx, name))
}

/// Option truthiness.
pub fn get_option_bool(ctx: &Ctx, name: &str) -> bool {
    crate::php::truthy(&get_option(ctx, name))
}

/// `sanitize_option()` via the registered [`OptionSanitizer`]. Without one only the final
/// `sanitize_option_{$option}` filter runs (what PHP does for options without built-in
/// sanitization), so `register_setting()` sanitize callbacks still apply.
pub fn sanitize_option(ctx: &Ctx, name: &str, value: Value) -> Value {
    match ctx.reg::<OptionSanitizer>() {
        Some(s) => (s.0)(ctx, name, value),
        None => {
            let original = value.clone();
            apply_filters(ctx, &format!("sanitize_option_{name}"), value, &[json!(name), original])
        }
    }
}

/// `wp_determine_option_autoload_value()`. `autoload`: `Some(bool)` explicit, `None` = default.
pub fn wp_determine_option_autoload_value(ctx: &Ctx, name: &str, value: &Value, serialized: &str, autoload: Option<bool>) -> &'static str {
    if let Some(a) = autoload {
        return if a { "on" } else { "off" };
    }
    // Default callback `wp_filter_default_autoload_value_via_option_size()` at priority 10.
    let max = crate::hooks::apply_filters_i64(ctx, "wp_max_autoloaded_option_size", 150_000, &[]);
    let initial = if serialized.len() as i64 > max { Value::Bool(false) } else { Value::Null };
    let r = apply_filters(ctx, "wp_default_autoload_value", initial, &[json!(name), value.clone(), json!(serialized)]);
    match r {
        Value::Bool(true) => "auto-on",
        Value::Bool(false) => "auto-off",
        _ => "auto",
    }
}

/// `update_option()`. Returns true if the value changed (or the option was added).
/// `autoload`: `None` keeps the existing setting (re-evaluated when it was automatic).
pub fn update_option(ctx: &Ctx, name: &str, value: Value, autoload: Option<bool>) -> RfResult<bool> {
    let name = canonical_name(ctx, name);
    if name.is_empty() {
        return Ok(false);
    }
    protect_special_option(name)?;
    let value = sanitize_option(ctx, name, value);
    let old = get_option(ctx, name);
    let value = apply_filters(ctx, &format!("pre_update_option_{name}"), value, &[old.clone(), json!(name)]);
    let value = apply_filters(ctx, "pre_update_option", value, &[json!(name), old.clone()]);
    if same_option_value(&value, &old) {
        return Ok(false);
    }
    let default = apply_filters(ctx, &format!("default_option_{name}"), Value::Bool(false), &[json!(name), Value::Bool(false)]);
    if default == old {
        return add_option(ctx, name, value, autoload);
    }
    let serialized = maybe_serialize(&value);
    let cached = maybe_serialize_value(&value);
    do_action(ctx, "update_option", &[json!(name), old.clone(), value.clone()]);
    let table = ctx.db().options();
    let mut new_autoload: Option<&'static str> = None;
    match autoload {
        Some(_) => new_autoload = Some(wp_determine_option_autoload_value(ctx, name, &value, &serialized, autoload)),
        None => {
            let raw: Option<String> =
                ctx.db().get_var(&format!("SELECT autoload FROM {table} WHERE option_name = ? LIMIT 1"), (name,))?;
            if let Some(raw) = raw.filter(|r| matches!(r.as_str(), "auto-on" | "auto-off" | "auto")) {
                let a = wp_determine_option_autoload_value(ctx, name, &value, &serialized, None);
                if a != raw {
                    new_autoload = Some(a);
                }
            }
        }
    }
    let affected = match new_autoload {
        Some(a) => ctx.db().query(
            &format!("UPDATE `{table}` SET `option_value` = ?, `autoload` = ? WHERE `option_name` = ?"),
            (serialized.clone(), a, name),
        )?,
        None => ctx.db().query(
            &format!("UPDATE `{table}` SET `option_value` = ? WHERE `option_name` = ?"),
            (serialized.clone(), name),
        )?,
    };
    if affected == 0 {
        return Ok(false);
    }
    set_notoption(ctx, name, false);
    if !ctx.installing() {
        match new_autoload {
            None => {
                if is_alloption(ctx, name)? {
                    set_alloption(ctx, name, Some(&cached));
                } else {
                    ctx.cache.borrow_mut().set(name, cached.clone(), OPTIONS_GROUP);
                }
            }
            Some(a) if AUTOLOAD_YES.contains(&a) => {
                ctx.cache.borrow_mut().delete(name, OPTIONS_GROUP);
                alloptions_rc(ctx)?;
                set_alloption(ctx, name, Some(&cached));
            }
            Some(_) => {
                alloptions_rc(ctx)?;
                set_alloption(ctx, name, None);
                ctx.cache.borrow_mut().set(name, cached.clone(), OPTIONS_GROUP);
            }
        }
    }
    do_action(ctx, &format!("update_option_{name}"), &[old.clone(), value.clone(), json!(name)]);
    do_action(ctx, "updated_option", &[json!(name), old, value]);
    Ok(true)
}

/// `add_option()`. Returns false if it already exists.
pub fn add_option(ctx: &Ctx, name: &str, value: Value, autoload: Option<bool>) -> RfResult<bool> {
    let name = canonical_name(ctx, name);
    if name.is_empty() {
        return Ok(false);
    }
    protect_special_option(name)?;
    let value = sanitize_option(ctx, name, value);
    if !caches(ctx).borrow().not.contains(name) {
        let default = apply_filters(ctx, &format!("default_option_{name}"), Value::Bool(false), &[json!(name), Value::Bool(false)]);
        if default != get_option(ctx, name) {
            return Ok(false);
        }
    }
    let serialized = maybe_serialize(&value);
    let autoload_s = wp_determine_option_autoload_value(ctx, name, &value, &serialized, autoload);
    do_action(ctx, "add_option", &[json!(name), value.clone()]);
    let table = ctx.db().options();
    let affected = ctx.db().query(
        &format!(
            "INSERT INTO `{table}` (`option_name`, `option_value`, `autoload`) VALUES (?, ?, ?) \
             ON DUPLICATE KEY UPDATE `option_name` = VALUES(`option_name`), `option_value` = VALUES(`option_value`), `autoload` = VALUES(`autoload`)"
        ),
        (name, serialized.clone(), autoload_s),
    )?;
    if affected == 0 {
        return Ok(false);
    }
    if !ctx.installing() {
        let cached = maybe_serialize_value(&value);
        if AUTOLOAD_YES.contains(&autoload_s) {
            alloptions_rc(ctx)?;
            set_alloption(ctx, name, Some(&cached));
        } else {
            ctx.cache.borrow_mut().set(name, cached, OPTIONS_GROUP);
        }
    }
    set_notoption(ctx, name, false);
    do_action(ctx, &format!("add_option_{name}"), &[json!(name), value.clone()]);
    do_action(ctx, "added_option", &[json!(name), value]);
    Ok(true)
}

/// `delete_option()`.
pub fn delete_option(ctx: &Ctx, name: &str) -> RfResult<bool> {
    let name = name.trim();
    if name.is_empty() || !ctx.app.has_db() {
        return Ok(false);
    }
    protect_special_option(name)?;
    let table = ctx.db().options();
    let Some(row) = ctx.db().get_row(&format!("SELECT autoload FROM {table} WHERE option_name = ?"), (name,))? else {
        return Ok(false);
    };
    do_action(ctx, "delete_option", &[json!(name)]);
    let n = ctx.db().query(&format!("DELETE FROM `{table}` WHERE `option_name` = ?"), (name,))?;
    if !ctx.installing() {
        if AUTOLOAD_YES.contains(&row.s("autoload")) {
            alloptions_rc(ctx)?;
            set_alloption(ctx, name, None);
        } else {
            ctx.cache.borrow_mut().delete(name, OPTIONS_GROUP);
        }
        set_notoption(ctx, name, true);
    }
    if n > 0 {
        do_action(ctx, &format!("delete_option_{name}"), &[json!(name)]);
        do_action(ctx, "deleted_option", &[json!(name)]);
        return Ok(true);
    }
    Ok(false)
}

// ---------------------------------------------------------------------------------------
// Transients
// ---------------------------------------------------------------------------------------

/// `wp_cache_get( $transient, $group )` as used by the transient API while
/// `wp_installing()`: a miss is `false`.
fn transient_cache_get(ctx: &Ctx, name: &str, group: &str) -> Value {
    ctx.cache.borrow_mut().get(name, group).unwrap_or(Value::Bool(false))
}

/// `get_transient()`.
pub fn get_transient(ctx: &Ctx, name: &str) -> Value {
    let pre = apply_filters(ctx, &format!("pre_transient_{name}"), Value::Bool(false), &[json!(name)]);
    if pre != Value::Bool(false) {
        return pre;
    }
    if ctx.installing() {
        // `wp_installing()`: transients live in the (non-persistent) object cache only.
        let v = transient_cache_get(ctx, name, "transient");
        return apply_filters(ctx, &format!("transient_{name}"), v, &[json!(name)]);
    }
    let opt = format!("_transient_{name}");
    let mut value: Option<Value> = None;
    {
        // If the option is not autoloaded it has a timeout.
        if !is_alloption(ctx, &opt).unwrap_or(false) {
            let timeout_opt = format!("_transient_timeout_{name}");
            let timeout = get_option(ctx, &timeout_opt);
            if timeout != Value::Bool(false) && crate::php::value_intval(&timeout) < ctx.time() {
                let _ = delete_option(ctx, &opt);
                let _ = delete_option(ctx, &timeout_opt);
                value = Some(Value::Bool(false));
            }
        }
    }
    let v = value.unwrap_or_else(|| get_option(ctx, &opt));
    apply_filters(ctx, &format!("transient_{name}"), v, &[json!(name)])
}

/// `set_transient()`; `expiration` seconds (0 = no expiry).
pub fn set_transient(ctx: &Ctx, name: &str, value: Value, expiration: i64) -> RfResult<bool> {
    let value = apply_filters(ctx, &format!("pre_set_transient_{name}"), value, &[json!(expiration), json!(name)]);
    let expiration = crate::hooks::apply_filters_i64(
        ctx,
        &format!("expiration_of_transient_{name}"),
        expiration,
        &[value.clone(), json!(name)],
    );
    let opt = format!("_transient_{name}");
    let timeout_opt = format!("_transient_timeout_{name}");
    let ok = if ctx.installing() {
        ctx.cache.borrow_mut().set(name, value.clone(), "transient");
        true
    } else if get_option(ctx, &opt) == Value::Bool(false) {
        let mut autoload = true;
        if expiration != 0 {
            autoload = false;
            add_option(ctx, &timeout_opt, json!(ctx.time() + expiration), Some(false))?;
        }
        add_option(ctx, &opt, value.clone(), Some(autoload))?
    } else {
        let mut update = true;
        let mut result = false;
        if expiration != 0 {
            if get_option(ctx, &timeout_opt) == Value::Bool(false) {
                delete_option(ctx, &opt)?;
                add_option(ctx, &timeout_opt, json!(ctx.time() + expiration), Some(false))?;
                result = add_option(ctx, &opt, value.clone(), Some(false))?;
                update = false;
            } else {
                update_option(ctx, &timeout_opt, json!(ctx.time() + expiration), None)?;
            }
        }
        if update {
            result = update_option(ctx, &opt, value.clone(), None)?;
        }
        result
    };
    if ok {
        do_action(ctx, &format!("set_transient_{name}"), &[value.clone(), json!(expiration), json!(name)]);
        do_action(ctx, "set_transient", &[json!(name), value.clone(), json!(expiration)]);
        crate::hooks::do_action_deprecated(ctx, "setted_transient", &[json!(name), value, json!(expiration)], "6.8.0", "set_transient", "");
    }
    Ok(ok)
}

/// `delete_transient()`.
pub fn delete_transient(ctx: &Ctx, name: &str) -> RfResult<bool> {
    do_action(ctx, &format!("delete_transient_{name}"), &[json!(name)]);
    let r = if ctx.installing() {
        ctx.cache.borrow_mut().delete(name, "transient")
    } else {
        let r = delete_option(ctx, &format!("_transient_{name}"))?;
        if r {
            delete_option(ctx, &format!("_transient_timeout_{name}"))?;
        }
        r
    };
    if r {
        do_action(ctx, "deleted_transient", &[json!(name)]);
    }
    Ok(r)
}

// ---------------------------------------------------------------------------------------
// Network (site) options — single-site semantics
// ---------------------------------------------------------------------------------------

/// `get_site_option()` / `get_network_option()` on a single site.
pub fn get_site_option(ctx: &Ctx, name: &str, default: Value) -> Value {
    let args = [json!(name), json!(1), default.clone()];
    let pre = apply_filters(ctx, &format!("pre_site_option_{name}"), Value::Bool(false), &args);
    let pre = apply_filters(ctx, "pre_site_option", pre, &args);
    if pre != Value::Bool(false) {
        return pre;
    }
    let default = apply_filters(ctx, &format!("default_site_option_{name}"), default, &[json!(name), json!(1)]);
    let v = get_option_or(ctx, name, default);
    apply_filters(ctx, &format!("site_option_{name}"), v, &[json!(name), json!(1)])
}

/// `add_site_option()` on a single site (`add_option( $name, $value, '', false )`).
pub fn add_site_option(ctx: &Ctx, name: &str, value: Value) -> RfResult<bool> {
    protect_special_option(name)?;
    let value = apply_filters(ctx, &format!("pre_add_site_option_{name}"), value, &[json!(name), json!(1)]);
    let r = add_option(ctx, name, value.clone(), Some(false))?;
    if r {
        do_action(ctx, &format!("add_site_option_{name}"), &[json!(name), value.clone(), json!(1)]);
        do_action(ctx, "add_site_option", &[json!(name), value, json!(1)]);
    }
    Ok(r)
}

/// `update_site_option()` on a single site.
pub fn update_site_option(ctx: &Ctx, name: &str, value: Value) -> RfResult<bool> {
    protect_special_option(name)?;
    let old = get_site_option(ctx, name, Value::Bool(false));
    let value = apply_filters(ctx, &format!("pre_update_site_option_{name}"), value, &[old.clone(), json!(name), json!(1)]);
    if same_option_value(&value, &old) {
        return Ok(false);
    }
    if old == Value::Bool(false) {
        return add_site_option(ctx, name, value);
    }
    let r = update_option(ctx, name, value.clone(), Some(false))?;
    if r {
        do_action(ctx, &format!("update_site_option_{name}"), &[json!(name), value.clone(), old.clone(), json!(1)]);
        do_action(ctx, "update_site_option", &[json!(name), value, old, json!(1)]);
    }
    Ok(r)
}

/// `delete_site_option()` on a single site.
pub fn delete_site_option(ctx: &Ctx, name: &str) -> RfResult<bool> {
    do_action(ctx, &format!("pre_delete_site_option_{name}"), &[json!(name), json!(1)]);
    let r = delete_option(ctx, name)?;
    if r {
        do_action(ctx, &format!("delete_site_option_{name}"), &[json!(name), json!(1)]);
        do_action(ctx, "delete_site_option", &[json!(name), json!(1)]);
    }
    Ok(r)
}

/// `get_site_transient()` (single-site: `_site_transient_` prefix).
pub fn get_site_transient(ctx: &Ctx, name: &str) -> Value {
    let pre = apply_filters(ctx, &format!("pre_site_transient_{name}"), Value::Bool(false), &[json!(name)]);
    if pre != Value::Bool(false) {
        return pre;
    }
    if ctx.installing() {
        let v = transient_cache_get(ctx, name, "site-transient");
        return apply_filters(ctx, &format!("site_transient_{name}"), v, &[json!(name)]);
    }
    let opt = format!("_site_transient_{name}");
    let mut value: Option<Value> = None;
    if !matches!(name, "update_core" | "update_plugins" | "update_themes") {
        let timeout_opt = format!("_site_transient_timeout_{name}");
        let timeout = get_site_option(ctx, &timeout_opt, Value::Bool(false));
        if timeout != Value::Bool(false) && crate::php::value_intval(&timeout) < ctx.time() {
            let _ = delete_site_option(ctx, &opt);
            let _ = delete_site_option(ctx, &timeout_opt);
            value = Some(Value::Bool(false));
        }
    }
    let v = value.unwrap_or_else(|| get_site_option(ctx, &opt, Value::Bool(false)));
    apply_filters(ctx, &format!("site_transient_{name}"), v, &[json!(name)])
}

/// `set_site_transient()`.
pub fn set_site_transient(ctx: &Ctx, name: &str, value: Value, expiration: i64) -> RfResult<bool> {
    let value = apply_filters(ctx, &format!("pre_set_site_transient_{name}"), value, &[json!(name)]);
    let expiration = crate::hooks::apply_filters_i64(
        ctx,
        &format!("expiration_of_site_transient_{name}"),
        expiration,
        &[value.clone(), json!(name)],
    );
    let opt = format!("_site_transient_{name}");
    let timeout_opt = format!("_site_transient_timeout_{name}");
    let ok = if ctx.installing() {
        ctx.cache.borrow_mut().set(name, value.clone(), "site-transient");
        true
    } else if get_site_option(ctx, &opt, Value::Bool(false)) == Value::Bool(false) {
        if expiration != 0 {
            add_site_option(ctx, &timeout_opt, json!(ctx.time() + expiration))?;
        }
        add_site_option(ctx, &opt, value.clone())?
    } else {
        if expiration != 0 {
            update_site_option(ctx, &timeout_opt, json!(ctx.time() + expiration))?;
        }
        update_site_option(ctx, &opt, value.clone())?
    };
    if ok {
        do_action(ctx, &format!("set_site_transient_{name}"), &[value.clone(), json!(expiration), json!(name)]);
        do_action(ctx, "set_site_transient", &[json!(name), value.clone(), json!(expiration)]);
        crate::hooks::do_action_deprecated(ctx, "setted_site_transient", &[json!(name), value, json!(expiration)], "6.8.0", "set_site_transient", "");
    }
    Ok(ok)
}

/// `delete_site_transient()`.
pub fn delete_site_transient(ctx: &Ctx, name: &str) -> RfResult<bool> {
    do_action(ctx, &format!("delete_site_transient_{name}"), &[json!(name)]);
    // `wp_installing()`: the transient only ever lived in the object cache.
    let r = if ctx.installing() {
        ctx.cache.borrow_mut().delete(name, "site-transient")
    } else {
        let r = delete_site_option(ctx, &format!("_site_transient_{name}"))?;
        if r {
            delete_site_option(ctx, &format!("_site_transient_timeout_{name}"))?;
        }
        r
    };
    if r {
        do_action(ctx, "deleted_site_transient", &[json!(name)]);
    }
    Ok(r)
}

// ---------------------------------------------------------------------------------------
// Settings API registry (option.php): register_setting(), unregister_setting(),
// get_registered_settings(), filter_default_option().
// ---------------------------------------------------------------------------------------

/// A Rust `sanitize_callback`: attached to `sanitize_option_{$option_name}`, it receives
/// the filter value and the filter's extra arguments (`$option`, `$original_value`).
pub type SettingSanitizer = Arc<dyn Fn(&Ctx, Value, &[Value]) -> Value + Send + Sync>;

/// Resolves a `sanitize_callback` given by name in the setting args (e.g.
/// `'sanitize_text_field'`, `'absint'`) to a Rust callback. Registered by crates that own
/// those functions (rf-formatting / the REST crate); unresolved names attach nothing.
#[derive(Default)]
pub struct SettingSanitizerResolver(pub Vec<SanitizerResolverFn>);

/// A [`SettingSanitizerResolver`] entry: callback name → Rust callback.
pub type SanitizerResolverFn = Arc<dyn Fn(&str) -> Option<SettingSanitizer> + Send + Sync>;

/// A setting registered at boot ([`register_setting_boot`]).
#[derive(Clone)]
pub struct BootSetting {
    pub group: String,
    pub name: String,
    pub args: Value,
    pub sanitize: Option<SettingSanitizer>,
}

/// Settings registered at boot; they are registered (in order, with every hook firing) in
/// each request's registry before its first use.
#[derive(Default)]
pub struct SettingsBootRegistry {
    pub settings: Vec<BootSetting>,
}

/// Per-request `$wp_registered_settings` and `$new_allowed_options`.
#[derive(Default)]
pub struct RegisteredSettings {
    seeded: bool,
    /// `$wp_registered_settings`: option name → parsed args (`type`, `group`, `label`,
    /// `description`, `sanitize_callback`, `show_in_rest`, `default`?). A Rust sanitize
    /// callback is recorded as the string id of its `sanitize_option_{$name}` filter.
    pub settings: IndexMap<String, Value>,
    /// `$new_allowed_options`: group → option names.
    pub allowed_options: IndexMap<String, Vec<String>>,
}

/// `register_setting()` at boot: applied to every request (see [`SettingsBootRegistry`]).
pub fn register_setting_boot(b: &mut crate::AppBuilder, group: &str, name: &str, args: Value, sanitize: Option<SettingSanitizer>) {
    b.registry::<SettingsBootRegistry>().settings.push(BootSetting {
        group: group.to_string(),
        name: name.to_string(),
        args,
        sanitize,
    });
}

fn settings_state(ctx: &Ctx) -> Rc<RefCell<RegisteredSettings>> {
    let st = ctx.st::<RegisteredSettings>();
    if !st.borrow().seeded {
        st.borrow_mut().seeded = true;
        let boot: Vec<BootSetting> = ctx.reg::<SettingsBootRegistry>().map(|r| r.settings.clone()).unwrap_or_default();
        for s in boot {
            register_setting_with(ctx, &s.group, &s.name, s.args, s.sanitize);
        }
    }
    st
}

/// The `sanitize_option_{$name}` filter id used for a setting's Rust sanitize callback.
pub fn setting_sanitize_callback_id(option_name: &str) -> String {
    format!("register_setting:{option_name}")
}

fn settings_group(option_group: &str) -> &str {
    match option_group {
        "misc" => "general",
        "privacy" => "reading",
        g => g,
    }
}

/// `register_setting( $option_group, $option_name, $args )`. A `sanitize_callback` given
/// by name is resolved through [`SettingSanitizerResolver`].
pub fn register_setting(ctx: &Ctx, option_group: &str, option_name: &str, args: Value) {
    register_setting_with(ctx, option_group, option_name, args, None);
}

/// `register_setting()` with a Rust `sanitize_callback` (hooked on
/// `sanitize_option_{$option_name}` at priority 10 with the id
/// [`setting_sanitize_callback_id`]). Hooks: `register_setting_args`, `register_setting`;
/// a `default` arg hooks [`filter_default_option`] on `default_option_{$option_name}`.
pub fn register_setting_with(ctx: &Ctx, option_group: &str, option_name: &str, args: Value, sanitize: Option<SettingSanitizer>) {
    let st = settings_state(ctx);
    let defaults = json!({
        "type": "string",
        "group": option_group,
        "label": "",
        "description": "",
        "sanitize_callback": null,
        "show_in_rest": false,
    });
    let mut args = if args.is_object() { args } else { json!({}) };
    let cb_id = setting_sanitize_callback_id(option_name);
    if sanitize.is_some() {
        args["sanitize_callback"] = json!(cb_id);
    }
    let args = apply_filters(ctx, "register_setting_args", args, &[defaults.clone(), json!(option_group), json!(option_name)]);
    let mut args = crate::util::wp_parse_args(&args, &defaults);
    if args.get("show_in_rest").is_some_and(|v| *v != Value::Bool(false))
        && args.get("type").and_then(Value::as_str) == Some("array")
        && args.pointer("/show_in_rest/schema/items").is_none()
    {
        tracing::debug!(
            "_doing_it_wrong: register_setting(): When registering an \"array\" setting to show in the REST API, you must specify the schema for each array item in \"show_in_rest.schema.items\"."
        );
    }
    let group = settings_group(option_group);
    st.borrow_mut().allowed_options.entry(group.to_string()).or_default().push(option_name.to_string());

    // `! empty( $args['sanitize_callback'] )`: the Rust callback, or a callback name.
    let callback = match sanitize {
        Some(cb) => Some(cb),
        None => match args.get("sanitize_callback").and_then(Value::as_str).filter(|n| !n.is_empty()) {
            Some(n) if n != cb_id => ctx.reg::<SettingSanitizerResolver>().and_then(|r| r.0.iter().find_map(|f| f(n))),
            _ => None,
        },
    };
    if let Some(cb) = callback {
        crate::hooks::add_filter(ctx, &format!("sanitize_option_{option_name}"), &cb_id, 10, move |ctx, v, a| cb(ctx, v, a));
        args["sanitize_callback"] = json!(cb_id);
    }
    if args.get("default").is_some() {
        crate::hooks::add_filter(ctx, &format!("default_option_{option_name}"), "filter_default_option", 10, |ctx, v, a| {
            let option = a.first().map(to_php_string).unwrap_or_default();
            let passed = a.get(1).is_some_and(crate::php::truthy);
            filter_default_option(ctx, v, &option, passed)
        });
    }
    do_action(ctx, "register_setting", &[json!(group), json!(option_name), args.clone()]);
    st.borrow_mut().settings.insert(option_name.to_string(), args);
}

/// `unregister_setting( $option_group, $option_name )`: removes the name from the group,
/// the setting's `sanitize_option_{$name}` callback and `filter_default_option`. Hook:
/// `unregister_setting`.
pub fn unregister_setting(ctx: &Ctx, option_group: &str, option_name: &str) {
    let st = settings_state(ctx);
    let group = settings_group(option_group);
    let existing = {
        let mut st = st.borrow_mut();
        if let Some(list) = st.allowed_options.get_mut(group)
            && let Some(pos) = list.iter().position(|o| o == option_name)
        {
            list.remove(pos);
        }
        st.settings.get(option_name).cloned()
    };
    let Some(args) = existing else { return };
    if let Some(id) = args.get("sanitize_callback").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        crate::hooks::remove_filter(ctx, &format!("sanitize_option_{option_name}"), id, None);
    }
    if args.get("default").is_some() {
        crate::hooks::remove_filter(ctx, &format!("default_option_{option_name}"), "filter_default_option", Some(10));
    }
    do_action(ctx, "unregister_setting", &[json!(group), json!(option_name)]);
    st.borrow_mut().settings.shift_remove(option_name);
}

/// `get_registered_settings()`.
pub fn get_registered_settings(ctx: &Ctx) -> IndexMap<String, Value> {
    settings_state(ctx).borrow().settings.clone()
}

/// `$new_allowed_options` (group → option names registered with `register_setting()`).
pub fn get_registered_allowed_options(ctx: &Ctx) -> IndexMap<String, Vec<String>> {
    settings_state(ctx).borrow().allowed_options.clone()
}

/// `filter_default_option( $default_value, $option, $passed_default )`: the registered
/// `default` unless a default was passed to `get_option()`.
pub fn filter_default_option(ctx: &Ctx, default_value: Value, option: &str, passed_default: bool) -> Value {
    if passed_default {
        return default_value;
    }
    let st = settings_state(ctx);
    let st = st.borrow();
    match st.settings.get(option) {
        Some(a) if crate::php::truthy(a) => a.get("default").cloned().unwrap_or(Value::Null),
        _ => default_value,
    }
}
