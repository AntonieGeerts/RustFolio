//! Roles: `WP_Roles`, `WP_Role`, `wp_roles()`, `get_role()`, `add_role()`, `remove_role()`
//! (wp-includes/class-wp-roles.php, class-wp-role.php, capabilities.php). OWNER: people agent.
//!
//! The role definitions live in the `{$prefix}user_roles` option. As in WordPress the
//! [`Roles`] object is loaded once per request (`wp_roles()`), kept in per-request state,
//! and written back to the option whenever it is modified.

use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::options::{get_option_or, get_option_str, update_option};
use rf_core::{AppBuilder, Ctx, RfResult, Value, json};
use serde_json::Map;
use std::cell::RefCell;
use std::rc::Rc;

/// `WP_Role`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Role {
    /// Role slug (`$role->name`).
    pub name: String,
    /// `$role->capabilities`: capability → granted.
    pub capabilities: IndexMap<String, bool>,
}

impl Role {
    /// `WP_Role::has_cap()` (applies the `role_has_cap` filter).
    pub fn has_cap(&self, ctx: &Ctx, cap: &str) -> bool {
        let caps = apply_filters(ctx, "role_has_cap", caps_to_value(&self.capabilities), &[json!(cap), json!(self.name)]);
        caps.get(cap).map(rf_core::php::truthy).unwrap_or(false)
    }

    /// `WP_Role::add_cap()` — also persists through `wp_roles()->add_cap()`.
    pub fn add_cap(&mut self, ctx: &Ctx, cap: &str, grant: bool) -> RfResult<()> {
        self.capabilities.insert(cap.to_string(), grant);
        wp_roles(ctx).borrow_mut().add_cap(ctx, &self.name, cap, grant)
    }

    /// `WP_Role::remove_cap()`.
    pub fn remove_cap(&mut self, ctx: &Ctx, cap: &str) -> RfResult<()> {
        self.capabilities.shift_remove(cap);
        wp_roles(ctx).borrow_mut().remove_cap(ctx, &self.name, cap)
    }
}

/// Capability map → PHP-like array value.
pub fn caps_to_value(caps: &IndexMap<String, bool>) -> Value {
    let mut m = Map::new();
    for (k, v) in caps {
        m.insert(k.clone(), Value::Bool(*v));
    }
    Value::Object(m)
}

/// PHP array of capabilities → map (truthiness of each value).
pub fn caps_from_value(v: &Value) -> IndexMap<String, bool> {
    let mut out = IndexMap::new();
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                out.insert(k.clone(), rf_core::php::truthy(v));
            }
        }
        Value::Array(a) => {
            // A list of caps (wp_is_numeric_array): array_fill_keys( $caps, true ).
            for c in a {
                out.insert(rf_core::php::to_php_string(c), true);
            }
        }
        _ => {}
    }
    out
}

/// `WP_Roles`.
#[derive(Debug, Clone, Default)]
pub struct Roles {
    /// `$wp_roles->roles`: the raw option value (role → `{name, capabilities}`), in order.
    pub roles: Map<String, Value>,
    /// `$wp_roles->role_objects`.
    pub role_objects: IndexMap<String, Role>,
    /// `$wp_roles->role_names`.
    pub role_names: IndexMap<String, String>,
    /// `$wp_roles->role_key` (`wp_user_roles`).
    pub role_key: String,
    /// `$wp_roles->use_db`.
    pub use_db: bool,
    loaded: bool,
}

impl Roles {
    /// `new WP_Roles()` / `WP_Roles::for_site()`: load from the `{prefix}user_roles` option.
    pub fn load(ctx: &Ctx) -> Roles {
        let mut r = Roles { use_db: true, ..Default::default() };
        r.for_site(ctx);
        r
    }

    /// `WP_Roles::for_site()`.
    pub fn for_site(&mut self, ctx: &Ctx) {
        self.role_key = format!("{}user_roles", ctx.db().prefix);
        let v = get_option_or(ctx, &self.role_key, Value::Array(vec![]));
        self.roles = match v {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        self.init_roles(ctx);
        self.loaded = true;
    }

    /// `WP_Roles::init_roles()`.
    pub fn init_roles(&mut self, ctx: &Ctx) {
        if self.roles.is_empty() {
            return;
        }
        self.role_objects.clear();
        self.role_names.clear();
        for (role, data) in &self.roles {
            let caps = caps_from_value(data.get("capabilities").unwrap_or(&Value::Null));
            self.role_objects.insert(role.clone(), Role { name: role.clone(), capabilities: caps });
            self.role_names.insert(role.clone(), data.get("name").map(rf_core::php::to_php_string).unwrap_or_default());
        }
        do_action(ctx, "wp_roles_init", &[Value::Object(self.roles.clone())]);
    }

    fn save(&self, ctx: &Ctx, autoload: Option<bool>) -> RfResult<()> {
        if self.use_db {
            update_option(ctx, &self.role_key, Value::Object(self.roles.clone()), autoload)?;
        }
        Ok(())
    }

    /// `WP_Roles::add_role()`. Returns None if the role exists or `role` is empty.
    pub fn add_role(&mut self, ctx: &Ctx, role: &str, display_name: &str, capabilities: &Value) -> RfResult<Option<Role>> {
        if role.is_empty() || self.roles.contains_key(role) {
            return Ok(None);
        }
        let caps = caps_from_value(capabilities);
        let caps_v = match capabilities {
            Value::Object(_) => capabilities.clone(),
            _ => caps_to_value(&caps),
        };
        self.roles.insert(role.to_string(), json!({"name": display_name, "capabilities": caps_v}));
        self.save(ctx, Some(true))?;
        let r = Role { name: role.to_string(), capabilities: caps };
        self.role_objects.insert(role.to_string(), r.clone());
        self.role_names.insert(role.to_string(), display_name.to_string());
        Ok(Some(r))
    }

    /// `WP_Roles::remove_role()`.
    pub fn remove_role(&mut self, ctx: &Ctx, role: &str) -> RfResult<()> {
        if !self.role_objects.contains_key(role) {
            return Ok(());
        }
        self.role_objects.shift_remove(role);
        self.role_names.shift_remove(role);
        self.roles.shift_remove(role);
        self.save(ctx, None)?;
        if get_option_str(ctx, "default_role") == role {
            update_option(ctx, "default_role", json!("subscriber"), None)?;
        }
        Ok(())
    }

    /// `WP_Roles::add_cap()`.
    pub fn add_cap(&mut self, ctx: &Ctx, role: &str, cap: &str, grant: bool) -> RfResult<()> {
        let Some(data) = self.roles.get_mut(role) else { return Ok(()) };
        if let Value::Object(d) = data {
            let caps = d.entry("capabilities").or_insert_with(|| Value::Object(Map::new()));
            if !caps.is_object() {
                *caps = Value::Object(Map::new());
            }
            if let Value::Object(c) = caps {
                c.insert(cap.to_string(), Value::Bool(grant));
            }
        }
        if let Some(ro) = self.role_objects.get_mut(role) {
            ro.capabilities.insert(cap.to_string(), grant);
        }
        self.save(ctx, None)
    }

    /// `WP_Roles::remove_cap()`.
    pub fn remove_cap(&mut self, ctx: &Ctx, role: &str, cap: &str) -> RfResult<()> {
        let Some(data) = self.roles.get_mut(role) else { return Ok(()) };
        if let Some(Value::Object(c)) = data.get_mut("capabilities") {
            c.shift_remove(cap);
        }
        if let Some(ro) = self.role_objects.get_mut(role) {
            ro.capabilities.shift_remove(cap);
        }
        self.save(ctx, None)
    }

    /// `WP_Roles::get_role()`.
    pub fn get_role(&self, role: &str) -> Option<&Role> {
        self.role_objects.get(role)
    }

    /// `WP_Roles::get_names()`.
    pub fn get_names(&self) -> &IndexMap<String, String> {
        &self.role_names
    }

    /// `WP_Roles::is_role()`.
    pub fn is_role(&self, role: &str) -> bool {
        self.role_names.contains_key(role)
    }
}

/// Per-request `$wp_roles` holder.
#[derive(Default)]
struct RolesState(Option<Rc<RefCell<Roles>>>);

/// `wp_roles()` — the per-request `WP_Roles` instance (loaded on first use).
pub fn wp_roles(ctx: &Ctx) -> Rc<RefCell<Roles>> {
    let st = ctx.st::<RolesState>();
    if let Some(r) = st.borrow().0.as_ref() {
        return r.clone();
    }
    let r = Rc::new(RefCell::new(Roles::load(ctx)));
    st.borrow_mut().0 = Some(r.clone());
    r
}

/// Drop the per-request roles so the next `wp_roles()` reloads from the option.
pub fn reset_wp_roles(ctx: &Ctx) {
    ctx.st::<RolesState>().borrow_mut().0 = None;
}

/// `get_role( $role )`.
pub fn get_role(ctx: &Ctx, role: &str) -> Option<Role> {
    wp_roles(ctx).borrow().get_role(role).cloned()
}

/// `add_role( $role, $display_name, $capabilities )`. `capabilities` is either a map
/// (`cap => bool`) or a list of capability names.
pub fn add_role(ctx: &Ctx, role: &str, display_name: &str, capabilities: &Value) -> RfResult<Option<Role>> {
    if role.is_empty() {
        return Ok(None);
    }
    wp_roles(ctx).borrow_mut().add_role(ctx, role, display_name, capabilities)
}

/// `remove_role( $role )`.
pub fn remove_role(ctx: &Ctx, role: &str) -> RfResult<()> {
    wp_roles(ctx).borrow_mut().remove_role(ctx, role)
}

/// `wp_roles()->get_names()` (role slug → display name).
pub fn get_role_names(ctx: &Ctx) -> IndexMap<String, String> {
    wp_roles(ctx).borrow().role_names.clone()
}

/// `translate_user_role( $name )` without a request context: the role name with any
/// `|context` suffix removed (`before_last_bar()`), untranslated. Prefer
/// [`translate_user_role_i18n`].
pub fn translate_user_role(name: &str) -> String {
    before_last_bar(name).to_string()
}

/// `translate_user_role( $name, $domain )`:
/// `translate_with_gettext_context( before_last_bar( $name ), 'User role', $domain )`.
pub fn translate_user_role_i18n(ctx: &Ctx, name: &str, domain: &str) -> String {
    rf_core::l10n::_x(ctx, before_last_bar(name), "User role", if domain.is_empty() { "default" } else { domain })
}

/// `before_last_bar( $text )`.
pub fn before_last_bar(text: &str) -> &str {
    match text.rfind('|') {
        Some(i) => &text[..i],
        None => text,
    }
}

/// Boot registration (no boot-time state: roles are per site / per request).
pub fn register(_b: &mut AppBuilder) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_parsing() {
        let c = caps_from_value(&json!(["read", "edit_posts"]));
        assert_eq!(c.get("read"), Some(&true));
        let c = caps_from_value(&json!({"read": true, "x": false}));
        assert_eq!(c.get("x"), Some(&false));
    }
}
