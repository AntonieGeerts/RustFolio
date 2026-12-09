//! `WP_Theme_JSON` class constants.

use once_cell::sync::Lazy;
use rf_core::{Value, json};

/// `WP_Theme_JSON::ROOT_CSS_PROPERTIES_SELECTOR`.
pub const ROOT_CSS_PROPERTIES_SELECTOR: &str = ":root";
/// `WP_Theme_JSON::ROOT_BLOCK_SELECTOR`.
pub const ROOT_BLOCK_SELECTOR: &str = "body";
/// `WP_Theme_JSON::VALID_ORIGINS`.
pub const VALID_ORIGINS: &[&str] = &["default", "blocks", "theme", "custom"];
/// `WP_Theme_JSON::LATEST_SCHEMA`.
pub const LATEST_SCHEMA: i64 = 3;

/// `prevent_override` of a preset definition.
#[derive(Debug, Clone, Copy)]
pub enum PreventOverride {
    Bool(bool),
    Path(&'static [&'static str]),
}

/// `value_func` of a preset definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetValueFunc {
    /// `wp_get_typography_font_size_value`.
    FontSize,
}

/// One entry of `WP_Theme_JSON::PRESETS_METADATA`.
#[derive(Debug, Clone)]
pub struct PresetMetadata {
    pub path: &'static [&'static str],
    pub prevent_override: PreventOverride,
    pub use_default_names: bool,
    pub value_key: Option<&'static str>,
    pub value_func: Option<PresetValueFunc>,
    pub css_vars: Option<&'static str>,
    pub classes: &'static [(&'static str, &'static str)],
    pub properties: &'static [&'static str],
}

/// `WP_Theme_JSON::PRESETS_METADATA`.
pub static PRESETS_METADATA: &[PresetMetadata] = &[
    PresetMetadata {
        path: &["dimensions", "aspectRatios"],
        prevent_override: PreventOverride::Path(&["dimensions", "defaultAspectRatios"]),
        use_default_names: false,
        value_key: Some("ratio"),
        value_func: None,
        css_vars: Some("--wp--preset--aspect-ratio--$slug"),
        classes: &[],
        properties: &["aspect-ratio"],
    },
    PresetMetadata {
        path: &["color", "palette"],
        prevent_override: PreventOverride::Path(&["color", "defaultPalette"]),
        use_default_names: false,
        value_key: Some("color"),
        value_func: None,
        css_vars: Some("--wp--preset--color--$slug"),
        classes: &[
            (".has-$slug-color", "color"),
            (".has-$slug-background-color", "background-color"),
            (".has-$slug-border-color", "border-color"),
        ],
        properties: &["color", "background-color", "border-color"],
    },
    PresetMetadata {
        path: &["color", "gradients"],
        prevent_override: PreventOverride::Path(&["color", "defaultGradients"]),
        use_default_names: false,
        value_key: Some("gradient"),
        value_func: None,
        css_vars: Some("--wp--preset--gradient--$slug"),
        classes: &[(".has-$slug-gradient-background", "background")],
        properties: &["background"],
    },
    PresetMetadata {
        path: &["color", "duotone"],
        prevent_override: PreventOverride::Path(&["color", "defaultDuotone"]),
        use_default_names: false,
        value_key: None,
        value_func: None,
        css_vars: None,
        classes: &[],
        properties: &["filter"],
    },
    PresetMetadata {
        path: &["typography", "fontSizes"],
        prevent_override: PreventOverride::Path(&["typography", "defaultFontSizes"]),
        use_default_names: true,
        value_key: None,
        value_func: Some(PresetValueFunc::FontSize),
        css_vars: Some("--wp--preset--font-size--$slug"),
        classes: &[(".has-$slug-font-size", "font-size")],
        properties: &["font-size"],
    },
    PresetMetadata {
        path: &["typography", "fontFamilies"],
        prevent_override: PreventOverride::Bool(false),
        use_default_names: false,
        value_key: Some("fontFamily"),
        value_func: None,
        css_vars: Some("--wp--preset--font-family--$slug"),
        classes: &[(".has-$slug-font-family", "font-family")],
        properties: &["font-family"],
    },
    PresetMetadata {
        path: &["spacing", "spacingSizes"],
        prevent_override: PreventOverride::Path(&["spacing", "defaultSpacingSizes"]),
        use_default_names: true,
        value_key: Some("size"),
        value_func: None,
        css_vars: Some("--wp--preset--spacing--$slug"),
        classes: &[],
        properties: &["padding", "margin"],
    },
    PresetMetadata {
        path: &["shadow", "presets"],
        prevent_override: PreventOverride::Path(&["shadow", "defaultPresets"]),
        use_default_names: false,
        value_key: Some("shadow"),
        value_func: None,
        css_vars: Some("--wp--preset--shadow--$slug"),
        classes: &[],
        properties: &["box-shadow"],
    },
    PresetMetadata {
        path: &["border", "radiusSizes"],
        prevent_override: PreventOverride::Bool(false),
        use_default_names: false,
        value_key: Some("size"),
        value_func: None,
        css_vars: Some("--wp--preset--border-radius--$slug"),
        classes: &[],
        properties: &["border-radius"],
    },
    PresetMetadata {
        path: &["dimensions", "dimensionSizes"],
        prevent_override: PreventOverride::Bool(false),
        use_default_names: false,
        value_key: Some("size"),
        value_func: None,
        css_vars: Some("--wp--preset--dimension--$slug"),
        classes: &[],
        properties: &["width", "height", "min-height"],
    },
];

/// `WP_Theme_JSON::PROPERTIES_METADATA` (CSS property → path).
pub static PROPERTIES_METADATA: &[(&str, &[&str])] = &[
    ("aspect-ratio", &["dimensions", "aspectRatio"]),
    ("background", &["color", "gradient"]),
    ("background-color", &["color", "background"]),
    ("background-image", &["background", "backgroundImage"]),
    ("background-position", &["background", "backgroundPosition"]),
    ("background-repeat", &["background", "backgroundRepeat"]),
    ("background-size", &["background", "backgroundSize"]),
    (
        "background-attachment",
        &["background", "backgroundAttachment"],
    ),
    ("border-radius", &["border", "radius"]),
    ("border-top-left-radius", &["border", "radius", "topLeft"]),
    ("border-top-right-radius", &["border", "radius", "topRight"]),
    (
        "border-bottom-left-radius",
        &["border", "radius", "bottomLeft"],
    ),
    (
        "border-bottom-right-radius",
        &["border", "radius", "bottomRight"],
    ),
    ("border-color", &["border", "color"]),
    ("border-width", &["border", "width"]),
    ("border-style", &["border", "style"]),
    ("border-top-color", &["border", "top", "color"]),
    ("border-top-width", &["border", "top", "width"]),
    ("border-top-style", &["border", "top", "style"]),
    ("border-right-color", &["border", "right", "color"]),
    ("border-right-width", &["border", "right", "width"]),
    ("border-right-style", &["border", "right", "style"]),
    ("border-bottom-color", &["border", "bottom", "color"]),
    ("border-bottom-width", &["border", "bottom", "width"]),
    ("border-bottom-style", &["border", "bottom", "style"]),
    ("border-left-color", &["border", "left", "color"]),
    ("border-left-width", &["border", "left", "width"]),
    ("border-left-style", &["border", "left", "style"]),
    ("color", &["color", "text"]),
    ("text-align", &["typography", "textAlign"]),
    ("column-count", &["typography", "textColumns"]),
    ("font-family", &["typography", "fontFamily"]),
    ("font-size", &["typography", "fontSize"]),
    ("font-style", &["typography", "fontStyle"]),
    ("font-weight", &["typography", "fontWeight"]),
    ("letter-spacing", &["typography", "letterSpacing"]),
    ("line-height", &["typography", "lineHeight"]),
    ("margin", &["spacing", "margin"]),
    ("margin-top", &["spacing", "margin", "top"]),
    ("margin-right", &["spacing", "margin", "right"]),
    ("margin-bottom", &["spacing", "margin", "bottom"]),
    ("margin-left", &["spacing", "margin", "left"]),
    ("min-height", &["dimensions", "minHeight"]),
    ("min-width", &["dimensions", "minWidth"]),
    ("outline-color", &["outline", "color"]),
    ("outline-offset", &["outline", "offset"]),
    ("outline-style", &["outline", "style"]),
    ("outline-width", &["outline", "width"]),
    ("padding", &["spacing", "padding"]),
    ("padding-top", &["spacing", "padding", "top"]),
    ("padding-right", &["spacing", "padding", "right"]),
    ("padding-bottom", &["spacing", "padding", "bottom"]),
    ("padding-left", &["spacing", "padding", "left"]),
    ("--wp--style--root--padding", &["spacing", "padding"]),
    (
        "--wp--style--root--padding-top",
        &["spacing", "padding", "top"],
    ),
    (
        "--wp--style--root--padding-right",
        &["spacing", "padding", "right"],
    ),
    (
        "--wp--style--root--padding-bottom",
        &["spacing", "padding", "bottom"],
    ),
    (
        "--wp--style--root--padding-left",
        &["spacing", "padding", "left"],
    ),
    ("text-decoration", &["typography", "textDecoration"]),
    ("text-shadow", &["typography", "textShadow"]),
    ("text-transform", &["typography", "textTransform"]),
    ("text-indent", &["typography", "textIndent"]),
    ("filter", &["filter", "duotone"]),
    ("box-shadow", &["shadow"]),
    ("height", &["dimensions", "height"]),
    ("width", &["dimensions", "width"]),
    ("writing-mode", &["typography", "writingMode"]),
];

/// Path for a CSS property in `PROPERTIES_METADATA`.
pub fn property_path(css_property: &str) -> Option<&'static [&'static str]> {
    PROPERTIES_METADATA
        .iter()
        .find(|(p, _)| *p == css_property)
        .map(|(_, path)| *path)
}

/// `WP_Theme_JSON::INDIRECT_PROPERTIES_METADATA`.
pub static INDIRECT_PROPERTIES_METADATA: &[(&str, &[&[&str]])] = &[
    ("gap", &[&["spacing", "blockGap"]]),
    ("column-gap", &[&["spacing", "blockGap", "left"]]),
    ("row-gap", &[&["spacing", "blockGap", "top"]]),
    (
        "max-width",
        &[&["layout", "contentSize"], &["layout", "wideSize"]],
    ),
    (
        "background-image",
        &[
            &["background", "backgroundImage", "url"],
            &["background", "gradient"],
        ],
    ),
];

/// `WP_Theme_JSON::PROTECTED_PROPERTIES`.
pub static PROTECTED_PROPERTIES: &[(&str, &[&str])] =
    &[("spacing.blockGap", &["spacing", "blockGap"])];

/// `WP_Theme_JSON::VALID_TOP_LEVEL_KEYS`.
pub const VALID_TOP_LEVEL_KEYS: &[&str] = &[
    "blockTypes",
    "customTemplates",
    "description",
    "patterns",
    "settings",
    "slug",
    "styles",
    "templateParts",
    "title",
    "version",
];

/// `WP_Theme_JSON::VALID_SETTINGS`.
pub static VALID_SETTINGS: Lazy<Value> = Lazy::new(|| {
    json!({
        "appearanceTools": null,
        "useRootPaddingAwareAlignments": null,
        "background": {"backgroundImage": null, "backgroundSize": null, "gradient": null},
        "border": {"color": null, "radius": null, "radiusSizes": null, "style": null, "width": null},
        "color": {
            "background": null, "custom": null, "customDuotone": null, "customGradient": null, "defaultDuotone": null,
            "defaultGradients": null, "defaultPalette": null, "duotone": null, "gradients": null, "link": null,
            "heading": null, "button": null, "caption": null, "palette": null, "text": null
        },
        "custom": null,
        "dimensions": {
            "aspectRatio": null, "aspectRatios": null, "defaultAspectRatios": null, "dimensionSizes": null,
            "height": null, "minHeight": null, "minWidth": null, "width": null
        },
        "layout": {"contentSize": null, "wideSize": null, "allowEditing": null, "allowCustomContentAndWideSize": null},
        "lightbox": {"enabled": true, "allowEditing": true},
        "position": {"fixed": null, "sticky": null},
        "blockVisibility": {"allowEditing": true},
        "spacing": {
            "customSpacingSize": null, "defaultSpacingSizes": null, "spacingSizes": null, "spacingScale": null,
            "blockGap": null, "margin": null, "padding": null, "units": null
        },
        "shadow": {"presets": null, "defaultPresets": null},
        "typography": {
            "fluid": null, "customFontSize": null, "defaultFontSizes": null, "dropCap": null, "fontFamilies": null,
            "fontSizes": null, "fontStyle": null, "fontWeight": null, "letterSpacing": null, "lineHeight": null,
            "textAlign": null, "textColumns": null, "textDecoration": null, "textIndent": null, "textTransform": null,
            "writingMode": null
        },
        "viewport": {"mobile": null, "tablet": null}
    })
});

/// `WP_Theme_JSON::FONT_FAMILY_SCHEMA`.
pub static FONT_FAMILY_SCHEMA: Lazy<Value> = Lazy::new(|| {
    json!([{
        "fontFamily": null, "name": null, "slug": null,
        "fontFace": [{
            "ascentOverride": null, "descentOverride": null, "fontDisplay": null, "fontFamily": null,
            "fontFeatureSettings": null, "fontStyle": null, "fontStretch": null, "fontVariationSettings": null,
            "fontWeight": null, "lineGapOverride": null, "sizeAdjust": null, "src": null, "unicodeRange": null
        }]
    }])
});

/// `WP_Theme_JSON::VALID_STYLES`.
pub static VALID_STYLES: Lazy<Value> = Lazy::new(|| {
    json!({
        "background": {
            "backgroundImage": null, "backgroundPosition": null, "backgroundRepeat": null, "backgroundSize": null,
            "backgroundAttachment": null, "gradient": null
        },
        "border": {"color": null, "radius": null, "style": null, "width": null, "top": null, "right": null, "bottom": null, "left": null},
        "color": {"background": null, "gradient": null, "text": null},
        "dimensions": {"aspectRatio": null, "height": null, "minHeight": null, "minWidth": null, "width": null},
        "filter": {"duotone": null},
        "outline": {"color": null, "offset": null, "style": null, "width": null},
        "shadow": null,
        "spacing": {"margin": null, "padding": null, "blockGap": null},
        "typography": {
            "fontFamily": null, "fontSize": null, "fontStyle": null, "fontWeight": null, "letterSpacing": null,
            "lineHeight": null, "textAlign": null, "textColumns": null, "textDecoration": null, "textIndent": null,
            "textShadow": null, "textTransform": null, "writingMode": null
        },
        "css": null
    })
});

/// The pseudo selectors in `VALID_ELEMENT_PSEUDO_SELECTORS` for `link` and `button`.
pub const ELEMENT_PSEUDOS: &[&str] = &[
    ":link",
    ":any-link",
    ":visited",
    ":hover",
    ":focus",
    ":focus-visible",
    ":active",
];

/// `WP_Theme_JSON::VALID_ELEMENT_PSEUDO_SELECTORS`.
pub fn valid_element_pseudo_selectors(element: &str) -> Option<&'static [&'static str]> {
    match element {
        "link" | "button" => Some(ELEMENT_PSEUDOS),
        _ => None,
    }
}

const BLOCK_PSEUDOS: &[&str] = &[":hover", ":focus", ":focus-visible", ":active"];

/// `WP_Theme_JSON::VALID_BLOCK_PSEUDO_SELECTORS`.
pub fn valid_block_pseudo_selectors(block: &str) -> Option<&'static [&'static str]> {
    match block {
        "core/button" | "core/navigation-link" => Some(BLOCK_PSEUDOS),
        _ => None,
    }
}

/// `WP_Theme_JSON::VALID_BLOCK_CUSTOM_STATES`.
pub fn valid_block_custom_states(block: &str) -> Option<&'static [&'static str]> {
    match block {
        "core/navigation-link" => Some(&["-current"]),
        _ => None,
    }
}

/// `WP_Theme_JSON::DEFAULT_VIEWPORT_BREAKPOINTS`.
pub const DEFAULT_VIEWPORT_BREAKPOINTS: &[(&str, &str)] =
    &[("mobile", "480px"), ("tablet", "782px")];

/// `WP_Theme_JSON::ELEMENTS`.
pub const ELEMENTS: &[(&str, &str)] = &[
    ("link", "a:where(:not(.wp-element-button))"),
    ("heading", "h1, h2, h3, h4, h5, h6"),
    ("h1", "h1"),
    ("h2", "h2"),
    ("h3", "h3"),
    ("h4", "h4"),
    ("h5", "h5"),
    ("h6", "h6"),
    ("button", ".wp-element-button, .wp-block-button__link"),
    (
        "caption",
        ".wp-element-caption, .wp-block-audio figcaption, .wp-block-embed figcaption, .wp-block-gallery figcaption, .wp-block-image figcaption, .wp-block-table figcaption, .wp-block-video figcaption",
    ),
    ("cite", "cite"),
    (
        "textInput",
        "textarea, input:where([type=email],[type=number],[type=password],[type=search],[type=text],[type=tel],[type=url])",
    ),
    ("select", "select"),
];

/// `WP_Theme_JSON::ELEMENTS[ $name ]`.
pub fn element_selector(name: &str) -> Option<&'static str> {
    ELEMENTS.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

/// `WP_Theme_JSON::__EXPERIMENTAL_ELEMENT_CLASS_NAMES`.
pub const EXPERIMENTAL_ELEMENT_CLASS_NAMES: &[(&str, &str)] = &[
    ("button", "wp-element-button"),
    ("caption", "wp-element-caption"),
];

/// `WP_Theme_JSON::BLOCK_SUPPORT_FEATURE_LEVEL_SELECTORS`.
pub const BLOCK_SUPPORT_FEATURE_LEVEL_SELECTORS: &[(&str, &str)] = &[
    ("__experimentalBorder", "border"),
    ("color", "color"),
    ("dimensions", "dimensions"),
    ("spacing", "spacing"),
    ("typography", "typography"),
];

/// `WP_Theme_JSON::APPEARANCE_TOOLS_OPT_INS`.
pub const APPEARANCE_TOOLS_OPT_INS: &[[&str; 2]] = &[
    ["background", "backgroundImage"],
    ["background", "backgroundSize"],
    ["background", "gradient"],
    ["border", "color"],
    ["border", "radius"],
    ["border", "style"],
    ["border", "width"],
    ["color", "link"],
    ["color", "heading"],
    ["color", "button"],
    ["color", "caption"],
    ["dimensions", "aspectRatio"],
    ["dimensions", "height"],
    ["dimensions", "minHeight"],
    ["dimensions", "minWidth"],
    ["dimensions", "width"],
    ["position", "sticky"],
    ["spacing", "blockGap"],
    ["spacing", "margin"],
    ["spacing", "padding"],
    ["typography", "lineHeight"],
    ["typography", "textColumns"],
];
