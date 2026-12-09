//! Layout definitions from wp-includes/block-supports/layout.php.

use once_cell::sync::Lazy;
use rf_core::{Value, json};

static LAYOUT_DEFINITIONS: Lazy<Value> = Lazy::new(|| {
    let align_base = json!([
        {"selector": " > .alignleft", "rules": {"float": "left", "margin-inline-start": "0", "margin-inline-end": "2em"}},
        {"selector": " > .alignright", "rules": {"float": "right", "margin-inline-start": "2em", "margin-inline-end": "0"}},
        {"selector": " > .aligncenter", "rules": {"margin-left": "auto !important", "margin-right": "auto !important"}}
    ]);
    let flow_spacing = json!([
        {"selector": " > :first-child", "rules": {"margin-block-start": "0"}},
        {"selector": " > :last-child", "rules": {"margin-block-end": "0"}},
        {"selector": " > *", "rules": {"margin-block-start": null, "margin-block-end": "0"}}
    ]);
    let mut constrained_base = align_base.as_array().cloned().unwrap_or_default();
    constrained_base.push(json!({"selector": " > :where(:not(.alignleft):not(.alignright):not(.alignfull))",
        "rules": {"max-width": "var(--wp--style--global--content-size)", "margin-left": "auto !important", "margin-right": "auto !important"}}));
    constrained_base.push(json!({"selector": " > .alignwide", "rules": {"max-width": "var(--wp--style--global--wide-size)"}}));
    json!({
        "default": {"name": "default", "slug": "flow", "className": "is-layout-flow", "baseStyles": align_base, "spacingStyles": flow_spacing},
        "constrained": {"name": "constrained", "slug": "constrained", "className": "is-layout-constrained", "baseStyles": constrained_base, "spacingStyles": flow_spacing},
        "flex": {"name": "flex", "slug": "flex", "className": "is-layout-flex", "displayMode": "flex",
            "baseStyles": [
                {"selector": "", "rules": {"flex-wrap": "wrap", "align-items": "center"}},
                {"selector": " > :is(*, div)", "rules": {"margin": "0"}}
            ],
            "spacingStyles": [{"selector": "", "rules": {"gap": null}}]},
        "grid": {"name": "grid", "slug": "grid", "className": "is-layout-grid", "displayMode": "grid",
            "baseStyles": [{"selector": " > :is(*, div)", "rules": {"margin": "0"}}],
            "spacingStyles": [{"selector": "", "rules": {"gap": null}}]}
    })
});

/// `wp_get_layout_definitions()`.
pub fn wp_get_layout_definitions() -> Value {
    LAYOUT_DEFINITIONS.clone()
}

/// Borrowing variant of [`wp_get_layout_definitions`].
pub fn layout_definitions() -> &'static Value {
    &LAYOUT_DEFINITIONS
}
