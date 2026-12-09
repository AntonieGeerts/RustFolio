//! Port of `WP_Theme_JSON_Schema` (wp-includes/class-wp-theme-json-schema.php).

use crate::arr::{
    aget, aget_mut, aset, aunset, is_arr, isset, path_isset, to_f64, wp_array_get, wp_array_set,
};
use crate::theme_json::consts::LATEST_SCHEMA;
use rf_core::{Value, json};

/// `WP_Theme_JSON_Schema::V1_TO_V2_RENAMED_PATHS`.
pub const V1_TO_V2_RENAMED_PATHS: &[(&str, &str)] = &[
    ("border.customRadius", "border.radius"),
    ("spacing.customMargin", "spacing.margin"),
    ("spacing.customPadding", "spacing.padding"),
    ("typography.customLineHeight", "typography.lineHeight"),
];

/// `WP_Theme_JSON_Schema::migrate( $theme_json, $origin )`.
pub fn migrate(theme_json: &Value, origin: &str) -> Value {
    let mut theme_json = theme_json.clone();
    if !isset(aget(&theme_json, "version")) {
        theme_json = json!({ "version": LATEST_SCHEMA });
    }
    // switch() uses loose comparison.
    let version = aget(&theme_json, "version").map(to_f64).unwrap_or(0.0);
    if version == 1.0 {
        theme_json = migrate_v1_to_v2(&theme_json);
    }
    if version == 1.0 || version == 2.0 {
        theme_json = migrate_v2_to_v3(&theme_json, origin);
    }
    theme_json
}

/// `WP_Theme_JSON_Schema::migrate_v1_to_v2()`.
fn migrate_v1_to_v2(old: &Value) -> Value {
    let mut new = old.clone();
    if let Some(settings) = aget(old, "settings").filter(|v| !v.is_null()) {
        aset(
            &mut new,
            "settings",
            rename_paths(settings, V1_TO_V2_RENAMED_PATHS),
        );
    }
    aset(&mut new, "version", json!(2));
    new
}

/// `WP_Theme_JSON_Schema::migrate_v2_to_v3()`.
fn migrate_v2_to_v3(old: &Value, origin: &str) -> Value {
    let mut new = old.clone();
    aset(&mut new, "version", json!(3));
    if origin == "custom" {
        return new;
    }
    if path_isset(old, &["settings", "typography", "fontSizes"]) {
        wp_array_set(
            &mut new,
            &["settings", "typography", "defaultFontSizes"],
            Value::Bool(false),
        );
    }
    if path_isset(old, &["settings", "spacing", "spacingSizes"])
        || path_isset(old, &["settings", "spacing", "spacingScale"])
    {
        wp_array_set(
            &mut new,
            &["settings", "spacing", "defaultSpacingSizes"],
            Value::Bool(false),
        );
    }
    if path_isset(old, &["settings", "spacing", "spacingSizes"])
        && let Some(spacing) = aget_mut(&mut new, "settings").and_then(|s| aget_mut(s, "spacing"))
    {
        aunset(spacing, "spacingScale");
    }
    new
}

/// `WP_Theme_JSON_Schema::rename_paths()`.
fn rename_paths(settings: &Value, paths: &[(&str, &str)]) -> Value {
    let mut new_settings = settings.clone();
    rename_settings(&mut new_settings, paths);
    if let Some(blocks) = aget_mut(&mut new_settings, "blocks").filter(|b| is_arr(b)) {
        for key in crate::arr::keys(blocks) {
            if let Some(block_settings) = aget_mut(blocks, &key) {
                rename_settings(block_settings, paths);
            }
        }
    }
    new_settings
}

/// `WP_Theme_JSON_Schema::rename_settings()`.
fn rename_settings(settings: &mut Value, paths: &[(&str, &str)]) {
    for (original, renamed) in paths {
        let original_path: Vec<&str> = original.split('.').collect();
        let renamed_path: Vec<&str> = renamed.split('.').collect();
        let current = wp_array_get(settings, &original_path, Value::Null);
        if !current.is_null() {
            wp_array_set(settings, &renamed_path, current);
            crate::arr::path_unset(settings, &original_path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_v1() {
        let v1 = json!({"version": 1, "settings": {"border": {"customRadius": true}, "typography": {"fontSizes": []},
            "blocks": {"core/group": {"spacing": {"customPadding": true}}}}});
        let out = migrate(&v1, "theme");
        assert_eq!(
            out,
            json!({"version": 3, "settings": {"border": {"radius": true}, "typography": {"fontSizes": [], "defaultFontSizes": false},
                "blocks": {"core/group": {"spacing": {"padding": true}}}}})
        );
        assert_eq!(migrate(&json!({}), "theme"), json!({"version": 3}));
        let v2 = json!({"version": 2, "settings": {"spacing": {"spacingSizes": [], "spacingScale": {}}}});
        assert_eq!(
            migrate(&v2, "custom"),
            json!({"version": 3, "settings": {"spacing": {"spacingSizes": [], "spacingScale": {}}}})
        );
        assert_eq!(
            migrate(&v2, "theme"),
            json!({"version": 3, "settings": {"spacing": {"spacingSizes": [], "defaultSpacingSizes": false}}})
        );
    }
}
