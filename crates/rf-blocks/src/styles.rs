//! `WP_Block_Styles_Registry` (wp-includes/class-wp-block-styles-registry.php) and
//! `register_block_style()` / `unregister_block_style()`.
//!
//! WordPress core registers no styles here itself (core block styles come from the
//! `styles` field of `block.json`, see [`crate::BlockType::styles`]); themes and plugins
//! register theirs at boot.

use crate::registry::doing_it_wrong;
use indexmap::IndexMap;
use rf_core::{AppBuilder, Ctx, Value};
use serde_json::Map;
use std::cell::RefCell;
use std::rc::Rc;

/// `WP_Block_Styles_Registry` — block name → style name → style properties.
#[derive(Debug, Clone, Default)]
pub struct BlockStylesRegistry {
    registered_block_styles: IndexMap<String, IndexMap<String, Map<String, Value>>>,
}

impl BlockStylesRegistry {
    /// `WP_Block_Styles_Registry::register( $block_name, $style_properties )` — registers a
    /// style for one or more block types. Properties: `name` (required, no spaces),
    /// `label` (defaults to the name), `style_handle`, `inline_style`, `style_data`.
    pub fn register(&mut self, block_names: &[&str], style_properties: Map<String, Value>) -> bool {
        let mut style_properties = style_properties;
        let Some(Value::String(style_name)) = style_properties.get("name").cloned() else {
            doing_it_wrong("WP_Block_Styles_Registry::register", "Block style name must be a string.", "5.3.0");
            return false;
        };
        if style_name.contains(' ') {
            doing_it_wrong("WP_Block_Styles_Registry::register", "Block style name must not contain any spaces.", "5.9.0");
            return false;
        }
        // Ensure there is a label defined.
        if style_properties.get("label").is_none_or(crate::php_json::php_empty) {
            style_properties.insert("label".into(), Value::String(style_name.clone()));
        }
        for name in block_names {
            self.registered_block_styles.entry((*name).to_string()).or_default().insert(style_name.clone(), style_properties.clone());
        }
        true
    }

    /// `WP_Block_Styles_Registry::unregister( $block_name, $block_style_name )`.
    pub fn unregister(&mut self, block_name: &str, block_style_name: &str) -> bool {
        if !self.is_registered(block_name, block_style_name) {
            doing_it_wrong(
                "WP_Block_Styles_Registry::unregister",
                &format!("Block \"{block_name}\" does not contain a style named \"{block_style_name}\"."),
                "5.3.0",
            );
            return false;
        }
        if let Some(m) = self.registered_block_styles.get_mut(block_name) {
            m.shift_remove(block_style_name);
        }
        true
    }

    /// `WP_Block_Styles_Registry::get_registered( $block_name, $block_style_name )`.
    pub fn get_registered(&self, block_name: &str, block_style_name: &str) -> Option<&Map<String, Value>> {
        self.registered_block_styles.get(block_name)?.get(block_style_name)
    }

    /// `WP_Block_Styles_Registry::get_all_registered()`.
    pub fn get_all_registered(&self) -> &IndexMap<String, IndexMap<String, Map<String, Value>>> {
        &self.registered_block_styles
    }

    /// `WP_Block_Styles_Registry::get_registered_styles_for_block( $block_name )`.
    pub fn get_registered_styles_for_block(&self, block_name: &str) -> IndexMap<String, Map<String, Value>> {
        self.registered_block_styles.get(block_name).cloned().unwrap_or_default()
    }

    /// `WP_Block_Styles_Registry::is_registered( $block_name, $block_style_name )`.
    pub fn is_registered(&self, block_name: &str, block_style_name: &str) -> bool {
        self.registered_block_styles.get(block_name).is_some_and(|m| m.contains_key(block_style_name))
    }

    /// All registered styles as a value (`get_all_registered()` JSON shape).
    pub fn to_value(&self) -> Value {
        Value::Object(
            self.registered_block_styles
                .iter()
                .map(|(b, styles)| (b.clone(), Value::Object(styles.iter().map(|(n, p)| (n.clone(), Value::Object(p.clone()))).collect())))
                .collect(),
        )
    }
}

/// The request's `WP_Block_Styles_Registry` — the one registry every crate reads while
/// handling a request (theme.json processing in rf-themejson, block style assets in
/// rf-assets, block supports in rf-supports).
///
/// It is seeded on first access from the boot [`BlockStylesRegistry`] and then changed by
/// request-time registrations ([`register_block_style_at_request`],
/// [`unregister_block_style_at_request`], or `borrow_mut()` on [`block_styles_registry`]).
/// Style properties are kept as PHP-array values (`{name, label, style_handle,
/// inline_style, style_data, ...}`).
#[derive(Debug, Default, Clone)]
pub struct RequestBlockStyles {
    initialized: bool,
    /// Bumped on every change (consumers use it to invalidate derived caches).
    generation: u64,
    registered: IndexMap<String, IndexMap<String, Value>>,
}

impl RequestBlockStyles {
    /// `WP_Block_Styles_Registry::register( $block_name, $style_properties )` for every
    /// block name. Returns false (and registers nothing) for a missing/non-string name or a
    /// name containing spaces.
    pub fn register(&mut self, block_names: &[&str], style_properties: &Value) -> bool {
        let Some(Value::String(name)) = style_properties.get("name") else {
            doing_it_wrong("WP_Block_Styles_Registry::register", "Block style name must be a string.", "5.3.0");
            return false;
        };
        if name.contains(' ') {
            doing_it_wrong("WP_Block_Styles_Registry::register", "Block style name must not contain any spaces.", "5.9.0");
            return false;
        }
        let name = name.clone();
        let mut props = style_properties.clone();
        if props.get("label").is_none_or(crate::php_json::php_empty) {
            crate::php_json::ensure_object(&mut props).insert("label".into(), Value::String(name.clone()));
        }
        for b in block_names {
            self.registered.entry((*b).to_string()).or_default().insert(name.clone(), props.clone());
        }
        self.generation += 1;
        true
    }

    /// `WP_Block_Styles_Registry::unregister( $block_name, $block_style_name )`.
    pub fn unregister(&mut self, block_name: &str, style_name: &str) -> bool {
        let removed = self.registered.get_mut(block_name).is_some_and(|m| m.shift_remove(style_name).is_some());
        if removed {
            self.generation += 1;
        } else {
            doing_it_wrong(
                "WP_Block_Styles_Registry::unregister",
                &format!("Block \"{block_name}\" does not contain a style named \"{style_name}\"."),
                "5.3.0",
            );
        }
        removed
    }

    /// `get_registered( $block_name, $block_style_name )`.
    pub fn get_registered(&self, block_name: &str, style_name: &str) -> Option<&Value> {
        self.registered.get(block_name)?.get(style_name)
    }

    /// `get_registered_styles_for_block( $block_name )`.
    pub fn get_registered_styles_for_block(&self, block_name: &str) -> IndexMap<String, Value> {
        self.registered.get(block_name).cloned().unwrap_or_default()
    }

    /// `get_all_registered()`.
    pub fn get_all_registered(&self) -> &IndexMap<String, IndexMap<String, Value>> {
        &self.registered
    }

    /// `is_registered( $block_name, $block_style_name )`.
    pub fn is_registered(&self, block_name: &str, style_name: &str) -> bool {
        self.registered.get(block_name).is_some_and(|m| m.contains_key(style_name))
    }

    /// Change counter (increases on every successful register/unregister).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// All registered styles as a value (`get_all_registered()` JSON shape).
    pub fn to_value(&self) -> Value {
        Value::Object(
            self.registered
                .iter()
                .map(|(b, styles)| (b.clone(), Value::Object(styles.iter().map(|(n, p)| (n.clone(), p.clone())).collect())))
                .collect(),
        )
    }
}

/// `WP_Block_Styles_Registry::get_instance()` for the current request (seeded from the boot
/// registry on first access).
pub fn block_styles_registry(ctx: &Ctx) -> Rc<RefCell<RequestBlockStyles>> {
    let rc = ctx.st::<RequestBlockStyles>();
    if !rc.borrow().initialized {
        let mut r = rc.borrow_mut();
        r.initialized = true;
        if let Some(boot) = ctx.reg::<BlockStylesRegistry>() {
            for (block, styles) in boot.get_all_registered() {
                let entry = r.registered.entry(block.clone()).or_default();
                for (name, props) in styles {
                    entry.insert(name.clone(), Value::Object(props.clone()));
                }
            }
        }
    }
    rc
}

/// `register_block_style( $block_name, $style_properties )` while handling a request.
pub fn register_block_style_at_request(ctx: &Ctx, block_names: &[&str], style_properties: &Value) -> bool {
    block_styles_registry(ctx).borrow_mut().register(block_names, style_properties)
}

/// `unregister_block_style( $block_name, $block_style_name )` while handling a request.
pub fn unregister_block_style_at_request(ctx: &Ctx, block_name: &str, style_name: &str) -> bool {
    block_styles_registry(ctx).borrow_mut().unregister(block_name, style_name)
}

/// `register_block_style( $block_name, $style_properties )` at boot.
pub fn register_block_style(b: &mut AppBuilder, block_names: &[&str], style_properties: Map<String, Value>) -> bool {
    b.registry::<BlockStylesRegistry>().register(block_names, style_properties)
}

/// `unregister_block_style( $block_name, $block_style_name )` at boot.
pub fn unregister_block_style(b: &mut AppBuilder, block_name: &str, block_style_name: &str) -> bool {
    b.registry::<BlockStylesRegistry>().unregister(block_name, block_style_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn register_styles() {
        let mut r = BlockStylesRegistry::default();
        assert!(!r.register(&["core/list"], json!({"name": "a b"}).as_object().unwrap().clone()));
        assert!(r.register(&["core/list", "core/quote"], json!({"name": "fancy"}).as_object().unwrap().clone()));
        assert_eq!(r.get_registered("core/quote", "fancy").unwrap()["label"], json!("fancy"));
        assert!(r.unregister("core/list", "fancy"));
        assert!(!r.is_registered("core/list", "fancy"));
        assert!(r.is_registered("core/quote", "fancy"));
    }

    #[test]
    fn request_registry_is_seeded_from_boot_and_tracks_changes() {
        let mut b = rf_core::testing::offline_builder();
        register_block_style(&mut b, &["core/list"], json!({"name": "checks", "label": "Checks"}).as_object().unwrap().clone());
        let ctx = rf_core::Ctx::cli(b.build());
        let reg = block_styles_registry(&ctx);
        let g0 = reg.borrow().generation();
        assert!(reg.borrow().is_registered("core/list", "checks"));
        assert!(register_block_style_at_request(&ctx, &["core/quote"], &json!({"name": "plain"})));
        assert_eq!(reg.borrow().get_registered("core/quote", "plain").unwrap()["label"], json!("plain"));
        assert!(!register_block_style_at_request(&ctx, &["core/quote"], &json!({"name": "a b"})));
        assert!(unregister_block_style_at_request(&ctx, "core/list", "checks"));
        assert!(!unregister_block_style_at_request(&ctx, "core/list", "checks"));
        assert_eq!(reg.borrow().generation(), g0 + 2);
        // The boot registry is untouched.
        assert!(ctx.reg::<BlockStylesRegistry>().unwrap().is_registered("core/list", "checks"));
    }
}
