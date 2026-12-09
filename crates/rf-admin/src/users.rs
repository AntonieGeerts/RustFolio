//! User administration helpers (`wp-admin/includes/user.php`).

use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value};

/// `get_editable_roles()` → role slug ⇒ role name (after the `editable_roles` filter).
pub fn get_editable_roles(ctx: &Ctx) -> IndexMap<String, String> {
    let roles = rf_models::roles::wp_roles(ctx);
    let all: Map<String, Value> = roles.borrow().roles.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let filtered = apply_filters(ctx, "editable_roles", Value::Object(all), &[]);
    let mut out = IndexMap::new();
    if let Value::Object(m) = filtered {
        for (k, v) in m {
            out.insert(k, v.get("name").map(to_php_string).unwrap_or_default());
        }
    }
    out
}
