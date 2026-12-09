//! Port of `populate_roles()` and `populate_roles_160()` … `populate_roles_300()`
//! (wp-admin/includes/schema.php), operating on the `{prefix}user_roles` option with the
//! same structure `WP_Roles` stores:
//! `{ role: { "name": display_name, "capabilities": { cap: true } } }`.

use rf_core::options::{get_option, update_option};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// In-memory role table (`WP_Roles::$roles`) used while populating.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Roles {
    /// The roles, in insertion order (serialized as-is into the option).
    pub roles: Map<String, Value>,
}

impl Roles {
    /// Load `{prefix}user_roles` (empty when unset).
    pub fn load(ctx: &Ctx) -> Roles {
        match get_option(ctx, &role_key(ctx)) {
            Value::Object(m) => Roles { roles: m },
            _ => Roles::default(),
        }
    }

    /// `WP_Roles::add_role( $role, $display_name )` — no-op when the role exists.
    pub fn add_role(&mut self, role: &str, display_name: &str) {
        if role.is_empty() || self.roles.contains_key(role) {
            return;
        }
        self.roles.insert(
            role.to_string(),
            json!({"name": display_name, "capabilities": {}}),
        );
    }

    /// `WP_Roles::remove_role( $role )`.
    pub fn remove_role(&mut self, role: &str) {
        self.roles.shift_remove(role);
    }

    /// Whether a role exists (`get_role( $role )` is non-null).
    pub fn has_role(&self, role: &str) -> bool {
        self.roles.contains_key(role)
    }

    /// `WP_Roles::add_cap( $role, $cap, $grant = true )` (no-op for unknown roles).
    pub fn add_cap(&mut self, role: &str, cap: &str) {
        self.add_cap_grant(role, cap, true);
    }

    /// `WP_Roles::add_cap( $role, $cap, $grant )`.
    pub fn add_cap_grant(&mut self, role: &str, cap: &str, grant: bool) {
        let Some(Value::Object(r)) = self.roles.get_mut(role) else {
            return;
        };
        let caps = r.entry("capabilities").or_insert_with(|| json!({}));
        if !caps.is_object() {
            *caps = json!({});
        }
        caps.as_object_mut()
            .expect("object")
            .insert(cap.to_string(), Value::Bool(grant));
    }

    /// `WP_Roles::remove_cap( $role, $cap )`.
    pub fn remove_cap(&mut self, role: &str, cap: &str) {
        if let Some(Value::Object(r)) = self.roles.get_mut(role)
            && let Some(Value::Object(c)) = r.get_mut("capabilities")
        {
            c.shift_remove(cap);
        }
    }

    /// `WP_Role::has_cap( $cap )`.
    pub fn has_cap(&self, role: &str, cap: &str) -> bool {
        self.roles
            .get(role)
            .and_then(|r| r.get("capabilities"))
            .and_then(|c| c.get(cap))
            .is_some_and(rf_core::php::truthy)
    }

    /// Capabilities (name → grant) of a role.
    pub fn caps(&self, role: &str) -> Map<String, Value> {
        self.roles
            .get(role)
            .and_then(|r| r.get("capabilities"))
            .and_then(|c| c.as_object())
            .cloned()
            .unwrap_or_default()
    }

    /// Persist as `{prefix}user_roles` (autoloaded), like `update_option( $wp_roles->role_key, $wp_roles->roles, true )`.
    pub fn save(&self, ctx: &Ctx) -> RfResult<bool> {
        update_option(
            ctx,
            &role_key(ctx),
            Value::Object(self.roles.clone()),
            Some(true),
        )
    }
}

/// `$wp_roles->role_key` — `{$wpdb->get_blog_prefix()}user_roles`.
pub fn role_key(ctx: &Ctx) -> String {
    format!("{}user_roles", ctx.db().prefix)
}

/// `populate_roles()` — creates the five default roles with every capability WordPress
/// grants them, then saves the role option once.
pub fn populate_roles(ctx: &Ctx) -> RfResult<()> {
    let mut r = Roles::load(ctx);
    populate_roles_160(&mut r);
    populate_roles_210(&mut r);
    populate_roles_230(&mut r);
    populate_roles_250(&mut r);
    populate_roles_260(&mut r);
    populate_roles_270(&mut r);
    populate_roles_280(&mut r);
    populate_roles_300(&mut r);
    r.save(ctx)?;
    Ok(())
}

fn add_caps(r: &mut Roles, role: &str, caps: &[&str]) {
    for c in caps {
        r.add_cap(role, c);
    }
}

/// `populate_roles_160()` — the WordPress 2.0 roles.
pub fn populate_roles_160(r: &mut Roles) {
    r.add_role("administrator", "Administrator");
    r.add_role("editor", "Editor");
    r.add_role("author", "Author");
    r.add_role("contributor", "Contributor");
    r.add_role("subscriber", "Subscriber");

    add_caps(
        r,
        "administrator",
        &[
            "switch_themes",
            "edit_themes",
            "activate_plugins",
            "edit_plugins",
            "edit_users",
            "edit_files",
            "manage_options",
            "moderate_comments",
            "manage_categories",
            "manage_links",
            "upload_files",
            "import",
            "unfiltered_html",
            "edit_posts",
            "edit_others_posts",
            "edit_published_posts",
            "publish_posts",
            "edit_pages",
            "read",
            "level_10",
            "level_9",
            "level_8",
            "level_7",
            "level_6",
            "level_5",
            "level_4",
            "level_3",
            "level_2",
            "level_1",
            "level_0",
        ],
    );
    add_caps(
        r,
        "editor",
        &[
            "moderate_comments",
            "manage_categories",
            "manage_links",
            "upload_files",
            "unfiltered_html",
            "edit_posts",
            "edit_others_posts",
            "edit_published_posts",
            "publish_posts",
            "edit_pages",
            "read",
            "level_7",
            "level_6",
            "level_5",
            "level_4",
            "level_3",
            "level_2",
            "level_1",
            "level_0",
        ],
    );
    add_caps(
        r,
        "author",
        &[
            "upload_files",
            "edit_posts",
            "edit_published_posts",
            "publish_posts",
            "read",
            "level_2",
            "level_1",
            "level_0",
        ],
    );
    add_caps(
        r,
        "contributor",
        &["edit_posts", "read", "level_1", "level_0"],
    );
    add_caps(r, "subscriber", &["read", "level_0"]);
}

/// `populate_roles_210()` — page capabilities and post deletion (WordPress 2.1).
pub fn populate_roles_210(r: &mut Roles) {
    for role in ["administrator", "editor"] {
        if !r.has_role(role) {
            continue;
        }
        add_caps(
            r,
            role,
            &[
                "edit_others_pages",
                "edit_published_pages",
                "publish_pages",
                "delete_pages",
                "delete_others_pages",
                "delete_published_pages",
                "delete_posts",
                "delete_others_posts",
                "delete_published_posts",
                "delete_private_posts",
                "edit_private_posts",
                "read_private_posts",
                "delete_private_pages",
                "edit_private_pages",
                "read_private_pages",
            ],
        );
    }
    add_caps(r, "administrator", &["delete_users", "create_users"]);
    add_caps(r, "author", &["delete_posts", "delete_published_posts"]);
    add_caps(r, "contributor", &["delete_posts"]);
}

/// `populate_roles_230()`.
pub fn populate_roles_230(r: &mut Roles) {
    r.add_cap("administrator", "unfiltered_upload");
}

/// `populate_roles_250()`.
pub fn populate_roles_250(r: &mut Roles) {
    r.add_cap("administrator", "edit_dashboard");
}

/// `populate_roles_260()`.
pub fn populate_roles_260(r: &mut Roles) {
    add_caps(r, "administrator", &["update_plugins", "delete_plugins"]);
}

/// `populate_roles_270()`.
pub fn populate_roles_270(r: &mut Roles) {
    add_caps(r, "administrator", &["install_plugins", "update_themes"]);
}

/// `populate_roles_280()`.
pub fn populate_roles_280(r: &mut Roles) {
    r.add_cap("administrator", "install_themes");
}

/// `populate_roles_300()`.
pub fn populate_roles_300(r: &mut Roles) {
    add_caps(
        r,
        "administrator",
        &[
            "update_core",
            "list_users",
            "remove_users",
            "promote_users",
            "edit_theme_options",
            "delete_themes",
            "export",
        ],
    );
}

/// The default role table exactly as a fresh WordPress 7.1.5 install stores it.
pub fn default_roles() -> Roles {
    let mut r = Roles::default();
    populate_roles_160(&mut r);
    populate_roles_210(&mut r);
    populate_roles_230(&mut r);
    populate_roles_250(&mut r);
    populate_roles_260(&mut r);
    populate_roles_270(&mut r);
    populate_roles_280(&mut r);
    populate_roles_300(&mut r);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured from a fresh PHP WordPress 7.1.5 install (`wp_user_roles`).
    const PHP_ROLES: &str = include_str!("../tests/fixtures/wp_user_roles.txt");

    #[test]
    fn default_roles_serialize_like_php() {
        let r = default_roles();
        assert_eq!(
            rf_core::php::serialize(&Value::Object(r.roles)),
            PHP_ROLES.trim_end_matches('\n')
        );
    }

    #[test]
    fn counts() {
        let r = default_roles();
        assert_eq!(r.caps("administrator").len(), 61);
        assert_eq!(r.caps("editor").len(), 34);
        assert_eq!(r.caps("author").len(), 10);
        assert_eq!(r.caps("contributor").len(), 5);
        assert_eq!(r.caps("subscriber").len(), 2);
        assert!(r.has_cap("administrator", "export"));
        assert!(!r.has_cap("editor", "export"));
    }
}
