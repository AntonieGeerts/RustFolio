//! The Style Engine — port of `wp-includes/style-engine.php` and
//! `wp-includes/style-engine/class-wp-style-engine*.php`.
//!
//! * [`wp_style_engine_get_styles`] — block style object → CSS declarations / classnames.
//! * [`wp_style_engine_get_stylesheet_from_css_rules`] — rules → stylesheet.
//! * [`wp_style_engine_get_stylesheet_from_context`] — stored rules → stylesheet.
//! * [`CssDeclarations`] (`WP_Style_Engine_CSS_Declarations`), [`CssRule`]
//!   (`WP_Style_Engine_CSS_Rule`), [`CssRulesStore`] (`WP_Style_Engine_CSS_Rules_Store`),
//!   [`Processor`] (`WP_Style_Engine_Processor`).
//!
//! Stores are per request (PHP keeps them in a static); see [`StyleEngineStores`].

use crate::arr::{aget, entries, is_arr, php_empty, wp_array_get_ref};
use crate::kses::safecss_filter_attr;
use crate::util::{sanitize_key, wp_strip_all_tags, wp_to_kebab_case};
use indexmap::IndexMap;
use rf_core::{Ctx, Map, Value};

/// How a style definition computes its declarations (`value_func` in PHP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueFunc {
    /// Default handling in `get_css_declarations()`.
    None,
    /// `WP_Style_Engine::get_url_or_value_css_declaration`.
    UrlOrValue,
    /// `WP_Style_Engine::get_individual_property_css_declarations`.
    IndividualProperty,
}

/// One entry of `WP_Style_Engine::BLOCK_STYLE_DEFINITIONS_METADATA`.
#[derive(Debug, Clone)]
pub struct StyleDefinition {
    /// Key within its group (e.g. `fontSize`).
    pub key: &'static str,
    /// `property_keys.default`.
    pub default: Option<&'static str>,
    /// `property_keys.individual` (sprintf pattern with `%s`).
    pub individual: Option<&'static str>,
    pub path: &'static [&'static str],
    /// `css_vars`: property key → pattern with `$slug`.
    pub css_vars: &'static [(&'static str, &'static str)],
    /// `classnames`: classname → `true` (None) or a property key (Some).
    pub classnames: &'static [(&'static str, Option<&'static str>)],
    pub value_func: ValueFunc,
}

const fn def(
    key: &'static str,
    default: Option<&'static str>,
    individual: Option<&'static str>,
    path: &'static [&'static str],
    css_vars: &'static [(&'static str, &'static str)],
    classnames: &'static [(&'static str, Option<&'static str>)],
    value_func: ValueFunc,
) -> StyleDefinition {
    StyleDefinition {
        key,
        default,
        individual,
        path,
        css_vars,
        classnames,
        value_func,
    }
}

const COLOR_VAR: &[(&str, &str)] = &[("color", "--wp--preset--color--$slug")];
const GRADIENT_VAR: &[(&str, &str)] = &[("gradient", "--wp--preset--gradient--$slug")];
const DIMENSION_VAR: &[(&str, &str)] = &[("dimension", "--wp--preset--dimension--$slug")];
const SPACING_VAR: &[(&str, &str)] = &[("spacing", "--wp--preset--spacing--$slug")];
use ValueFunc as VF;

/// `WP_Style_Engine::BLOCK_STYLE_DEFINITIONS_METADATA` as (group, definitions).
pub static BLOCK_STYLE_DEFINITIONS_METADATA: &[(&str, &[StyleDefinition])] = &[
    (
        "background",
        &[
            def(
                "backgroundImage",
                Some("background-image"),
                None,
                &["background", "backgroundImage"],
                &[],
                &[],
                VF::UrlOrValue,
            ),
            def(
                "backgroundPosition",
                Some("background-position"),
                None,
                &["background", "backgroundPosition"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "backgroundRepeat",
                Some("background-repeat"),
                None,
                &["background", "backgroundRepeat"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "backgroundSize",
                Some("background-size"),
                None,
                &["background", "backgroundSize"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "backgroundAttachment",
                Some("background-attachment"),
                None,
                &["background", "backgroundAttachment"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "gradient",
                Some("background-image"),
                None,
                &["background", "gradient"],
                GRADIENT_VAR,
                &[("has-background", None)],
                VF::None,
            ),
        ],
    ),
    (
        "color",
        &[
            def(
                "text",
                Some("color"),
                None,
                &["color", "text"],
                COLOR_VAR,
                &[("has-text-color", None), ("has-$slug-color", Some("color"))],
                VF::None,
            ),
            def(
                "background",
                Some("background-color"),
                None,
                &["color", "background"],
                COLOR_VAR,
                &[
                    ("has-background", None),
                    ("has-$slug-background-color", Some("color")),
                ],
                VF::None,
            ),
            def(
                "gradient",
                Some("background"),
                None,
                &["color", "gradient"],
                GRADIENT_VAR,
                &[
                    ("has-background", None),
                    ("has-$slug-gradient-background", Some("gradient")),
                ],
                VF::None,
            ),
        ],
    ),
    (
        "border",
        &[
            def(
                "color",
                Some("border-color"),
                Some("border-%s-color"),
                &["border", "color"],
                &[],
                &[
                    ("has-border-color", None),
                    ("has-$slug-border-color", Some("color")),
                ],
                VF::None,
            ),
            def(
                "radius",
                Some("border-radius"),
                Some("border-%s-radius"),
                &["border", "radius"],
                &[("border-radius", "--wp--preset--border-radius--$slug")],
                &[],
                VF::None,
            ),
            def(
                "style",
                Some("border-style"),
                Some("border-%s-style"),
                &["border", "style"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "width",
                Some("border-width"),
                Some("border-%s-width"),
                &["border", "width"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "top",
                None,
                None,
                &["border", "top"],
                COLOR_VAR,
                &[],
                VF::IndividualProperty,
            ),
            def(
                "right",
                None,
                None,
                &["border", "right"],
                COLOR_VAR,
                &[],
                VF::IndividualProperty,
            ),
            def(
                "bottom",
                None,
                None,
                &["border", "bottom"],
                COLOR_VAR,
                &[],
                VF::IndividualProperty,
            ),
            def(
                "left",
                None,
                None,
                &["border", "left"],
                COLOR_VAR,
                &[],
                VF::IndividualProperty,
            ),
        ],
    ),
    (
        "shadow",
        &[def(
            "shadow",
            Some("box-shadow"),
            None,
            &["shadow"],
            &[("shadow", "--wp--preset--shadow--$slug")],
            &[],
            VF::None,
        )],
    ),
    (
        "dimensions",
        &[
            def(
                "aspectRatio",
                Some("aspect-ratio"),
                None,
                &["dimensions", "aspectRatio"],
                &[],
                &[("has-aspect-ratio", None)],
                VF::None,
            ),
            def(
                "height",
                Some("height"),
                None,
                &["dimensions", "height"],
                DIMENSION_VAR,
                &[],
                VF::None,
            ),
            def(
                "minHeight",
                Some("min-height"),
                None,
                &["dimensions", "minHeight"],
                DIMENSION_VAR,
                &[],
                VF::None,
            ),
            def(
                "minWidth",
                Some("min-width"),
                None,
                &["dimensions", "minWidth"],
                DIMENSION_VAR,
                &[],
                VF::None,
            ),
            def(
                "objectFit",
                Some("object-fit"),
                None,
                &["dimensions", "objectFit"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "width",
                Some("width"),
                None,
                &["dimensions", "width"],
                DIMENSION_VAR,
                &[],
                VF::None,
            ),
        ],
    ),
    (
        "spacing",
        &[
            def(
                "padding",
                Some("padding"),
                Some("padding-%s"),
                &["spacing", "padding"],
                SPACING_VAR,
                &[],
                VF::None,
            ),
            def(
                "margin",
                Some("margin"),
                Some("margin-%s"),
                &["spacing", "margin"],
                SPACING_VAR,
                &[],
                VF::None,
            ),
        ],
    ),
    (
        "typography",
        &[
            def(
                "fontSize",
                Some("font-size"),
                None,
                &["typography", "fontSize"],
                &[("font-size", "--wp--preset--font-size--$slug")],
                &[("has-$slug-font-size", Some("font-size"))],
                VF::None,
            ),
            def(
                "fontFamily",
                Some("font-family"),
                None,
                &["typography", "fontFamily"],
                &[("font-family", "--wp--preset--font-family--$slug")],
                &[("has-$slug-font-family", Some("font-family"))],
                VF::None,
            ),
            def(
                "fontStyle",
                Some("font-style"),
                None,
                &["typography", "fontStyle"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "fontWeight",
                Some("font-weight"),
                None,
                &["typography", "fontWeight"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "lineHeight",
                Some("line-height"),
                None,
                &["typography", "lineHeight"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "textColumns",
                Some("column-count"),
                None,
                &["typography", "textColumns"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "textDecoration",
                Some("text-decoration"),
                None,
                &["typography", "textDecoration"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "textIndent",
                Some("text-indent"),
                None,
                &["typography", "textIndent"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "textTransform",
                Some("text-transform"),
                None,
                &["typography", "textTransform"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "letterSpacing",
                Some("letter-spacing"),
                None,
                &["typography", "letterSpacing"],
                &[],
                &[],
                VF::None,
            ),
            def(
                "writingMode",
                Some("writing-mode"),
                None,
                &["typography", "writingMode"],
                &[],
                &[],
                VF::None,
            ),
        ],
    ),
];

/// Look up a style definition by group and key.
pub fn get_style_definition(group: &str, key: &str) -> Option<&'static StyleDefinition> {
    BLOCK_STYLE_DEFINITIONS_METADATA
        .iter()
        .find(|(g, _)| *g == group)
        .and_then(|(_, defs)| defs.iter().find(|d| d.key == key))
}

/// Options for [`wp_style_engine_get_styles`].
#[derive(Debug, Clone, Default)]
pub struct StyleEngineOptions {
    /// `selector`: when set, `css` contains a full rule.
    pub selector: Option<String>,
    /// `context`: store name to save the generated rule in (e.g. `block-supports`).
    pub context: Option<String>,
    /// `convert_vars_to_classnames`: skip `var:` CSS var output.
    pub convert_vars_to_classnames: bool,
}

/// The parsed block styles (`WP_Style_Engine::parse_block_styles()` result).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedStyles {
    pub classnames: Vec<String>,
    /// Property → value (values may be non-strings, which are skipped when compiling CSS).
    pub declarations: IndexMap<String, Value>,
}

/// The output of [`wp_style_engine_get_styles`] (empty members are omitted in PHP).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StyleEngineOutput {
    pub css: Option<String>,
    pub declarations: Option<IndexMap<String, Value>>,
    pub classnames: Option<String>,
}

impl StyleEngineOutput {
    /// The PHP array returned by `wp_style_engine_get_styles()`.
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        if let Some(c) = &self.css
            && !c.is_empty()
            && c != "0"
        {
            m.insert("css".into(), Value::String(c.clone()));
        }
        if let Some(d) = &self.declarations
            && !d.is_empty()
        {
            let mut o = Map::new();
            for (k, v) in d {
                o.insert(k.clone(), v.clone());
            }
            m.insert("declarations".into(), Value::Object(o));
        }
        if let Some(c) = &self.classnames
            && !c.is_empty()
            && c != "0"
        {
            m.insert("classnames".into(), Value::String(c.clone()));
        }
        Value::Object(m)
    }
}

/// `wp_style_engine_get_styles( $block_styles, $options )`.
pub fn wp_style_engine_get_styles(
    ctx: &Ctx,
    block_styles: &Value,
    options: &StyleEngineOptions,
) -> StyleEngineOutput {
    let parsed = parse_block_styles(block_styles, options);
    let mut out = StyleEngineOutput::default();
    if !parsed.declarations.is_empty() {
        let css = compile_css(
            ctx,
            &parsed.declarations,
            options.selector.as_deref().unwrap_or(""),
        );
        out.css = Some(css);
        if let Some(context) = options.context.as_deref().filter(|c| !c.is_empty()) {
            store_css_rule(
                ctx,
                context,
                options.selector.as_deref().unwrap_or(""),
                &parsed.declarations,
                "",
            );
        }
        out.declarations = Some(parsed.declarations);
    }
    if !parsed.classnames.is_empty() {
        let mut uniq: Vec<String> = Vec::new();
        for c in parsed.classnames {
            if !uniq.contains(&c) {
                uniq.push(c);
            }
        }
        out.classnames = Some(uniq.join(" "));
    }
    // array_filter(): drop empty members.
    if out.css.as_deref().is_some_and(|c| c.is_empty() || c == "0") {
        out.css = None;
    }
    out
}

/// `WP_Style_Engine::get_slug_from_preset_value()`.
pub fn get_slug_from_preset_value(style_value: &Value, property_key: &str) -> String {
    if let Value::String(s) = style_value
        && s.contains(&format!("var:preset|{property_key}|"))
    {
        let idx = s.rfind('|').map(|i| i + 1).unwrap_or(0);
        return wp_to_kebab_case(&s[idx..]);
    }
    String::new()
}

/// `WP_Style_Engine::get_css_var_value()`.
pub fn get_css_var_value(style_value: &Value, css_vars: &[(&str, &str)]) -> String {
    for (property_key, pattern) in css_vars {
        let slug = get_slug_from_preset_value(style_value, property_key);
        if is_valid_style_value_str(&slug) {
            let var = pattern.replace("$slug", &slug);
            return format!("var({var})");
        }
    }
    String::new()
}

fn is_valid_style_value_str(s: &str) -> bool {
    s == "0" || !(s.is_empty())
}

/// `WP_Style_Engine::is_valid_style_value()`.
pub fn is_valid_style_value(v: &Value) -> bool {
    matches!(v, Value::String(s) if s == "0") || !php_empty(v)
}

/// `WP_Style_Engine::parse_block_styles()`.
pub fn parse_block_styles(block_styles: &Value, options: &StyleEngineOptions) -> ParsedStyles {
    let mut parsed = ParsedStyles::default();
    if php_empty(block_styles) || !is_arr(block_styles) {
        return parsed;
    }
    for (group, defs) in BLOCK_STYLE_DEFINITIONS_METADATA {
        if aget(block_styles, group).is_none_or(php_empty) {
            continue;
        }
        for d in defs.iter() {
            let Some(style_value) = wp_array_get_ref(block_styles, d.path) else {
                continue;
            };
            if !is_valid_style_value(style_value) {
                continue;
            }
            let classnames = get_classnames(style_value, d);
            parsed.classnames.extend(classnames);
            let mut decls = get_css_declarations(style_value, d, options);
            if !decls.is_empty() {
                // Merge multiple background images (gradient + image) into a single declaration.
                if let (Some(new_bg), Some(old_bg)) = (
                    decls.get("background-image"),
                    parsed.declarations.get("background-image"),
                ) {
                    let combined = format!(
                        "{}, {}",
                        crate::arr::to_str(new_bg),
                        crate::arr::to_str(old_bg)
                    );
                    decls.insert("background-image".into(), Value::String(combined));
                }
                for (k, v) in decls {
                    parsed.declarations.insert(k, v);
                }
            }
        }
    }
    parsed
}

/// `WP_Style_Engine::get_classnames()`.
pub fn get_classnames(style_value: &Value, d: &StyleDefinition) -> Vec<String> {
    if php_empty(style_value) {
        return vec![];
    }
    let mut out = Vec::new();
    for (classname, property_key) in d.classnames {
        match property_key {
            None => out.push(classname.to_string()),
            Some(pk) => {
                let slug = get_slug_from_preset_value(style_value, pk);
                if !slug.is_empty() && slug != "0" {
                    out.push(classname.replace("$slug", &slug));
                }
            }
        }
    }
    out
}

fn sprintf_s(pattern: &str, arg: &str) -> String {
    pattern.replacen("%s", arg, 1)
}

/// `WP_Style_Engine::get_css_declarations()`.
pub fn get_css_declarations(
    style_value: &Value,
    d: &StyleDefinition,
    options: &StyleEngineOptions,
) -> IndexMap<String, Value> {
    match d.value_func {
        ValueFunc::UrlOrValue => return get_url_or_value_css_declaration(style_value, d),
        ValueFunc::IndividualProperty => {
            return get_individual_property_css_declarations(style_value, d, options);
        }
        ValueFunc::None => {}
    }
    let mut out = IndexMap::new();
    let should_skip_css_vars = options.convert_vars_to_classnames;
    let Some(default_key) = d.default else {
        return out;
    };
    if let Value::String(s) = style_value
        && s.contains("var:")
    {
        if !should_skip_css_vars && !d.css_vars.is_empty() {
            let css_var = get_css_var_value(style_value, d.css_vars);
            if is_valid_style_value_str(&css_var) {
                out.insert(default_key.to_string(), Value::String(css_var));
            }
        }
        return out;
    }
    if is_arr(style_value) {
        let Some(individual) = d.individual else {
            return out;
        };
        for (key, value) in entries(style_value) {
            let mut value = value.clone();
            if let Value::String(s) = &value
                && s.contains("var:")
                && !should_skip_css_vars
                && !d.css_vars.is_empty()
            {
                value = Value::String(get_css_var_value(&value, d.css_vars));
            }
            let prop = sprintf_s(individual, &wp_to_kebab_case(&key));
            if !prop.is_empty() && is_valid_style_value(&value) {
                out.insert(prop, value);
            }
        }
        return out;
    }
    out.insert(default_key.to_string(), style_value.clone());
    out
}

/// `WP_Style_Engine::get_individual_property_css_declarations()`.
pub fn get_individual_property_css_declarations(
    style_value: &Value,
    d: &StyleDefinition,
    options: &StyleEngineOptions,
) -> IndexMap<String, Value> {
    let mut out = IndexMap::new();
    if !is_arr(style_value) || php_empty(style_value) || d.path.is_empty() {
        return out;
    }
    let group = d.path[0];
    let individual_key = d.path.get(1).copied().unwrap_or("");
    let should_skip_css_vars = options.convert_vars_to_classnames;
    for (css_property, value) in entries(style_value) {
        if php_empty(value) {
            continue;
        }
        let Some(sd) = get_style_definition(group, &css_property) else {
            continue;
        };
        let Some(individual) = sd.individual else {
            continue;
        };
        let mut value = value.clone();
        if let Value::String(s) = &value
            && s.contains("var:")
            && !should_skip_css_vars
            && !d.css_vars.is_empty()
        {
            value = Value::String(get_css_var_value(&value, d.css_vars));
        }
        out.insert(sprintf_s(individual, individual_key), value);
    }
    out
}

/// `WP_Style_Engine::get_url_or_value_css_declaration()`.
pub fn get_url_or_value_css_declaration(
    style_value: &Value,
    d: &StyleDefinition,
) -> IndexMap<String, Value> {
    let mut out = IndexMap::new();
    if php_empty(style_value) {
        return out;
    }
    if let Some(default_key) = d.default {
        let mut value = None;
        if let Some(url) = aget(style_value, "url").filter(|u| !php_empty(u)) {
            value = Some(format!("url('{}')", crate::arr::to_str(url)));
        } else if let Value::String(s) = style_value {
            value = Some(s.clone());
        }
        if let Some(v) = value {
            out.insert(default_key.to_string(), Value::String(v));
        }
    }
    out
}

/// `WP_Style_Engine::compile_css( $css_declarations, $css_selector )`.
pub fn compile_css(ctx: &Ctx, declarations: &IndexMap<String, Value>, selector: &str) -> String {
    if declarations.is_empty() {
        return String::new();
    }
    if !selector.is_empty() && selector != "0" {
        let rule = CssRule::new(
            ctx,
            selector,
            &CssDeclarations::from_map(ctx, declarations),
            "",
        );
        return rule.get_css(ctx, false, 0);
    }
    CssDeclarations::from_map(ctx, declarations).get_declarations_string(ctx, false, 0)
}

/// `WP_Style_Engine::store_css_rule()`.
pub fn store_css_rule(
    ctx: &Ctx,
    store_name: &str,
    selector: &str,
    declarations: &IndexMap<String, Value>,
    rules_group: &str,
) {
    if store_name.is_empty() || selector.is_empty() || declarations.is_empty() {
        return;
    }
    let decls = CssDeclarations::from_map(ctx, declarations);
    store_css_rule_decls(ctx, store_name, selector, &decls, rules_group);
}

fn store_css_rule_decls(
    ctx: &Ctx,
    store_name: &str,
    selector: &str,
    decls: &CssDeclarations,
    rules_group: &str,
) {
    store_css_declarations(ctx, store_name, selector, decls, rules_group);
}

/// `WP_Style_Engine::store_css_rule()` with a declarations object (keeps per-property
/// options such as `important`). This crate owns the request's style engine stores; other
/// crates (rf-assets, rf-supports) store and print through it.
pub fn store_css_declarations(
    ctx: &Ctx,
    store_name: &str,
    selector: &str,
    decls: &CssDeclarations,
    rules_group: &str,
) {
    if store_name.is_empty() || selector.is_empty() {
        return;
    }
    let st = ctx.st::<StyleEngineStores>();
    let mut stores = st.borrow_mut();
    let store = stores.get_store(store_name);
    if let Some(rule) = store.add_rule(ctx, selector, rules_group) {
        rule.add_declarations(ctx, decls);
    }
}

/// Per-option metadata for a declaration (`important`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeclarationOptions {
    pub important: bool,
}

/// `WP_Style_Engine_CSS_Declarations`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CssDeclarations {
    declarations: IndexMap<String, String>,
    declaration_options: IndexMap<String, DeclarationOptions>,
}

impl CssDeclarations {
    /// `new WP_Style_Engine_CSS_Declarations( $declarations )`.
    pub fn from_map(ctx: &Ctx, declarations: &IndexMap<String, Value>) -> Self {
        let mut d = CssDeclarations::default();
        for (k, v) in declarations {
            d.add_declaration(ctx, k, v, DeclarationOptions::default());
        }
        d
    }

    /// `add_declaration( $property, $value, $options )`.
    pub fn add_declaration(
        &mut self,
        ctx: &Ctx,
        property: &str,
        value: &Value,
        options: DeclarationOptions,
    ) -> &mut Self {
        let property = sanitize_key(Some(ctx), property);
        if property.is_empty() || property == "0" {
            return self;
        }
        let Value::String(value) = value else {
            return self;
        };
        let value = crate::util::php_trim(value);
        if value.is_empty() {
            return self;
        }
        self.declarations
            .insert(property.clone(), value.to_string());
        if options.important {
            self.declaration_options.insert(property, options);
        } else {
            self.declaration_options.shift_remove(&property);
        }
        self
    }

    /// `remove_declaration( $property )`.
    pub fn remove_declaration(&mut self, property: &str) -> &mut Self {
        self.declarations.shift_remove(property);
        self.declaration_options.shift_remove(property);
        self
    }

    /// `add_declarations( $declarations )`.
    pub fn add_declarations(
        &mut self,
        ctx: &Ctx,
        declarations: &IndexMap<String, Value>,
    ) -> &mut Self {
        for (k, v) in declarations {
            self.add_declaration(ctx, k, v, DeclarationOptions::default());
        }
        self
    }

    /// `remove_declarations( $properties )`.
    pub fn remove_declarations(&mut self, properties: &[&str]) -> &mut Self {
        for p in properties {
            self.remove_declaration(p);
        }
        self
    }

    /// `get_declarations()`.
    pub fn get_declarations(&self) -> &IndexMap<String, String> {
        &self.declarations
    }

    /// `get_declaration_options()`.
    pub fn get_declaration_options(&self) -> &IndexMap<String, DeclarationOptions> {
        &self.declaration_options
    }

    /// `WP_Style_Engine_CSS_Declarations::filter_declaration()`.
    pub fn filter_declaration(
        ctx: &Ctx,
        property: &str,
        value: &str,
        spacer: &str,
        options: &DeclarationOptions,
    ) -> String {
        let filtered_value = wp_strip_all_tags(value, true);
        if filtered_value.is_empty() {
            return String::new();
        }
        let filtered =
            safecss_filter_attr(Some(ctx), &format!("{property}:{spacer}{filtered_value}"));
        if options.important && !filtered.is_empty() && !filtered.contains(';') {
            return format!("{filtered} !important");
        }
        filtered
    }

    /// `get_declarations_string( $should_prettify, $indent_count )`.
    pub fn get_declarations_string(
        &self,
        ctx: &Ctx,
        should_prettify: bool,
        indent_count: usize,
    ) -> String {
        let indent = if should_prettify {
            "\t".repeat(indent_count)
        } else {
            String::new()
        };
        let mut suffix = if should_prettify { " " } else { "" };
        if should_prettify && indent_count > 0 {
            suffix = "\n";
        }
        let spacer = if should_prettify { " " } else { "" };
        let mut out = String::new();
        let none = DeclarationOptions::default();
        for (property, value) in &self.declarations {
            let opts = self.declaration_options.get(property).unwrap_or(&none);
            let f = Self::filter_declaration(ctx, property, value, spacer, opts);
            if !f.is_empty() && f != "0" {
                out.push_str(&format!("{indent}{f};{suffix}"));
            }
        }
        out.trim_end_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
            .to_string()
    }
}

/// `WP_Style_Engine_CSS_Rule`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CssRule {
    selector: String,
    declarations: CssDeclarations,
    rules_group: String,
}

impl CssRule {
    /// `new WP_Style_Engine_CSS_Rule( $selector, $declarations, $rules_group )`.
    pub fn new(
        ctx: &Ctx,
        selector: &str,
        declarations: &CssDeclarations,
        rules_group: &str,
    ) -> Self {
        let mut r = CssRule {
            selector: selector.to_string(),
            declarations: CssDeclarations::default(),
            rules_group: rules_group.to_string(),
        };
        r.add_declarations(ctx, declarations);
        r
    }

    /// Construct from a plain property → value map.
    pub fn from_map(
        ctx: &Ctx,
        selector: &str,
        declarations: &IndexMap<String, Value>,
        rules_group: &str,
    ) -> Self {
        Self::new(
            ctx,
            selector,
            &CssDeclarations::from_map(ctx, declarations),
            rules_group,
        )
    }

    /// `set_selector()`.
    pub fn set_selector(&mut self, selector: &str) -> &mut Self {
        self.selector = selector.to_string();
        self
    }

    /// `add_declarations()` from a declarations object (keeps per-property options).
    pub fn add_declarations(&mut self, ctx: &Ctx, declarations: &CssDeclarations) -> &mut Self {
        for (p, v) in declarations.get_declarations() {
            let opts = declarations
                .get_declaration_options()
                .get(p)
                .cloned()
                .unwrap_or_default();
            self.declarations
                .add_declaration(ctx, p, &Value::String(v.clone()), opts);
        }
        self
    }

    /// `set_rules_group()`.
    pub fn set_rules_group(&mut self, g: &str) -> &mut Self {
        self.rules_group = g.to_string();
        self
    }

    /// `get_rules_group()`.
    pub fn get_rules_group(&self) -> &str {
        &self.rules_group
    }

    /// `get_declarations()`.
    pub fn get_declarations(&self) -> &CssDeclarations {
        &self.declarations
    }

    /// Mutable declarations.
    pub fn declarations_mut(&mut self) -> &mut CssDeclarations {
        &mut self.declarations
    }

    /// `get_selector()`.
    pub fn get_selector(&self) -> &str {
        &self.selector
    }

    /// `get_css( $should_prettify, $indent_count )`.
    pub fn get_css(&self, ctx: &Ctx, should_prettify: bool, indent_count: usize) -> String {
        let rule_indent = if should_prettify {
            "\t".repeat(indent_count)
        } else {
            String::new()
        };
        let nested_rule_indent = if should_prettify {
            "\t".repeat(indent_count + 1)
        } else {
            String::new()
        };
        let declarations_indent = if should_prettify { indent_count + 1 } else { 0 };
        let nested_declarations_indent = if should_prettify { indent_count + 2 } else { 0 };
        let suffix = if should_prettify { "\n" } else { "" };
        let spacer = if should_prettify { " " } else { "" };
        let selector = if should_prettify {
            self.selector
                .split(',')
                .map(crate::util::php_trim)
                .collect::<Vec<_>>()
                .join(",")
                .replace(',', ",\n")
        } else {
            self.selector.clone()
        };
        let has_rules_group = !self.rules_group.is_empty() && self.rules_group != "0";
        let css_declarations = self.declarations.get_declarations_string(
            ctx,
            should_prettify,
            if has_rules_group {
                nested_declarations_indent
            } else {
                declarations_indent
            },
        );
        if css_declarations.is_empty() || css_declarations == "0" {
            return String::new();
        }
        if has_rules_group {
            let g = &self.rules_group;
            return format!(
                "{rule_indent}{g}{spacer}{{{suffix}{nested_rule_indent}{selector}{spacer}{{{suffix}{css_declarations}{suffix}{nested_rule_indent}}}{suffix}{rule_indent}}}"
            );
        }
        format!(
            "{rule_indent}{selector}{spacer}{{{suffix}{css_declarations}{suffix}{rule_indent}}}"
        )
    }
}

/// `WP_Style_Engine_CSS_Rules_Store`.
#[derive(Debug, Clone, Default)]
pub struct CssRulesStore {
    name: String,
    rules: IndexMap<String, CssRule>,
}

impl CssRulesStore {
    /// `set_name()`.
    pub fn set_name(&mut self, name: &str) {
        self.name = name.to_string();
    }
    /// `get_name()`.
    pub fn get_name(&self) -> &str {
        &self.name
    }
    /// `get_all_rules()`.
    pub fn get_all_rules(&self) -> Vec<CssRule> {
        self.rules.values().cloned().collect()
    }
    /// `add_rule( $selector, $rules_group )`.
    pub fn add_rule(
        &mut self,
        ctx: &Ctx,
        selector: &str,
        rules_group: &str,
    ) -> Option<&mut CssRule> {
        let selector = crate::util::php_trim(selector).to_string();
        let rules_group = crate::util::php_trim(rules_group).to_string();
        if selector.is_empty() || selector == "0" {
            return None;
        }
        let empty = CssDeclarations::default();
        if !rules_group.is_empty() && rules_group != "0" {
            let key = format!("{rules_group} {selector}");
            if !self.rules.contains_key(&key) {
                self.rules.insert(
                    key.clone(),
                    CssRule::new(ctx, &selector, &empty, &rules_group),
                );
            }
            return self.rules.get_mut(&key);
        }
        if !self.rules.contains_key(&selector) {
            self.rules
                .insert(selector.clone(), CssRule::new(ctx, &selector, &empty, ""));
        }
        self.rules.get_mut(&selector)
    }
    /// `remove_rule( $selector )`.
    pub fn remove_rule(&mut self, selector: &str) {
        self.rules.shift_remove(selector);
    }
}

/// Per-request style engine stores (`WP_Style_Engine_CSS_Rules_Store::$stores`).
#[derive(Debug, Default)]
pub struct StyleEngineStores {
    stores: IndexMap<String, CssRulesStore>,
}

impl StyleEngineStores {
    /// `WP_Style_Engine_CSS_Rules_Store::get_store( $store_name )`.
    pub fn get_store(&mut self, name: &str) -> &mut CssRulesStore {
        self.stores.entry(name.to_string()).or_insert_with(|| {
            let mut s = CssRulesStore::default();
            s.set_name(name);
            s
        })
    }
    /// `get_stores()`.
    pub fn get_stores(&self) -> &IndexMap<String, CssRulesStore> {
        &self.stores
    }
    /// `remove_all_stores()`.
    pub fn remove_all_stores(&mut self) {
        self.stores.clear();
    }
}

/// `WP_Style_Engine::get_store( $store_name )` — a snapshot of the named store's rules.
pub fn get_store_rules(ctx: &Ctx, store_name: &str) -> Vec<CssRule> {
    if store_name.is_empty() {
        return vec![];
    }
    let st = ctx.st::<StyleEngineStores>();
    let mut s = st.borrow_mut();
    s.get_store(store_name).get_all_rules()
}

/// `array_keys( WP_Style_Engine_CSS_Rules_Store::get_stores() )` — store names in creation
/// order.
pub fn get_store_names(ctx: &Ctx) -> Vec<String> {
    match ctx.state.try_get::<StyleEngineStores>() {
        Some(st) => st.borrow().get_stores().keys().cloned().collect(),
        None => Vec::new(),
    }
}

/// `WP_Style_Engine_CSS_Rules_Store::remove_all_stores()`.
pub fn remove_all_stores(ctx: &Ctx) {
    if let Some(st) = ctx.state.try_get::<StyleEngineStores>() {
        st.borrow_mut().remove_all_stores();
    }
}

/// Options for compiling stylesheets.
#[derive(Debug, Clone, Default)]
pub struct StylesheetOptions {
    /// `context`: store rules in this store.
    pub context: Option<String>,
    /// `optimize`: combine selectors with identical declarations.
    pub optimize: bool,
    /// `prettify` (None = `SCRIPT_DEBUG`).
    pub prettify: Option<bool>,
}

/// `WP_Style_Engine_Processor`.
#[derive(Debug, Clone, Default)]
pub struct Processor {
    css_rules: IndexMap<String, CssRule>,
}

impl Processor {
    /// `add_rules( $css_rules )`.
    pub fn add_rules(&mut self, ctx: &Ctx, rules: Vec<CssRule>) -> &mut Self {
        for rule in rules {
            let selector = rule.get_selector().to_string();
            let group = rule.get_rules_group().to_string();
            let key = if !group.is_empty() && group != "0" {
                format!("{group} {selector}")
            } else {
                selector
            };
            if let Some(existing) = self.css_rules.get_mut(&key) {
                let d = rule.get_declarations().clone();
                existing.add_declarations(ctx, &d);
                continue;
            }
            self.css_rules.insert(key, rule);
        }
        self
    }

    /// `get_css( $options )`.
    pub fn get_css(&mut self, ctx: &Ctx, optimize: bool, prettify: bool) -> String {
        if optimize {
            self.combine_rules_selectors(ctx);
        }
        let mut css = String::new();
        for rule in self.css_rules.values() {
            css.push_str(&rule.get_css(ctx, prettify, 0));
            if prettify {
                css.push('\n');
            }
        }
        css
    }

    fn combine_rules_selectors(&mut self, ctx: &Ctx) {
        let mut selectors_json: IndexMap<String, String> = IndexMap::new();
        for rule in self.css_rules.values() {
            let mut decls: Vec<(&String, &String)> =
                rule.get_declarations().get_declarations().iter().collect();
            decls.sort_by(|a, b| crate::arr::php_key_cmp(a.0, b.0));
            let mut opts: Vec<(&String, &DeclarationOptions)> = rule
                .get_declarations()
                .get_declaration_options()
                .iter()
                .collect();
            opts.sort_by(|a, b| crate::arr::php_key_cmp(a.0, b.0));
            let mut dm = Map::new();
            for (k, v) in decls {
                dm.insert(k.clone(), Value::String(v.clone()));
            }
            let mut om = Map::new();
            for (k, o) in opts {
                let mut x = Map::new();
                x.insert("important".into(), Value::Bool(o.important));
                om.insert(k.clone(), Value::Object(x));
            }
            let mut m = Map::new();
            m.insert(
                "declarations".into(),
                crate::arr::to_php_json(&Value::Object(dm)),
            );
            m.insert(
                "declaration_options".into(),
                crate::arr::to_php_json(&Value::Object(om)),
            );
            selectors_json.insert(
                rule.get_selector().to_string(),
                rf_core::util::wp_json_encode(&Value::Object(m)),
            );
        }
        let keys: Vec<String> = selectors_json.keys().cloned().collect();
        for selector in keys {
            let Some(json) = selectors_json.get(&selector).cloned() else {
                continue;
            };
            let duplicates: Vec<String> = selectors_json
                .iter()
                .filter(|(_, j)| **j == json)
                .map(|(k, _)| k.clone())
                .collect();
            if duplicates.len() <= 1 {
                continue;
            }
            let Some(declarations) = self
                .css_rules
                .get(&selector)
                .map(|r| r.get_declarations().clone())
            else {
                continue;
            };
            for k in &duplicates {
                selectors_json.shift_remove(k);
                self.css_rules.shift_remove(k);
            }
            let combined = duplicates.join(",");
            let rule = CssRule::new(ctx, &combined, &declarations, "");
            self.css_rules.insert(combined, rule);
        }
    }
}

/// `WP_Style_Engine::compile_stylesheet_from_css_rules( $css_rules, $options )`.
pub fn compile_stylesheet_from_css_rules(
    ctx: &Ctx,
    rules: Vec<CssRule>,
    options: &StylesheetOptions,
) -> String {
    let mut p = Processor::default();
    p.add_rules(ctx, rules);
    let prettify = options
        .prettify
        .unwrap_or_else(|| ctx.cfg().constant_bool("SCRIPT_DEBUG", false));
    p.get_css(ctx, options.optimize, prettify)
}

/// One input rule for [`wp_style_engine_get_stylesheet_from_css_rules`].
#[derive(Debug, Clone, Default)]
pub struct CssRuleInput {
    pub selector: String,
    pub declarations: IndexMap<String, Value>,
    pub rules_group: Option<String>,
}

impl CssRuleInput {
    /// Build from a PHP-like array `{ selector, declarations, rules_group }`.
    pub fn from_value(v: &Value) -> Option<Self> {
        let selector = aget(v, "selector")
            .map(crate::arr::to_str)
            .unwrap_or_default();
        let decls = aget(v, "declarations")?;
        if !is_arr(decls) {
            return None;
        }
        let mut d = IndexMap::new();
        for (k, x) in entries(decls) {
            d.insert(k, x.clone());
        }
        let rules_group = aget(v, "rules_group")
            .filter(|g| !g.is_null())
            .map(crate::arr::to_str);
        Some(CssRuleInput {
            selector,
            declarations: d,
            rules_group,
        })
    }
}

/// `wp_style_engine_get_stylesheet_from_css_rules( $css_rules, $options )`.
pub fn wp_style_engine_get_stylesheet_from_css_rules(
    ctx: &Ctx,
    css_rules: &[CssRuleInput],
    options: &StylesheetOptions,
) -> String {
    if css_rules.is_empty() {
        return String::new();
    }
    let mut objects = Vec::new();
    for r in css_rules {
        if r.selector.is_empty() || r.selector == "0" || r.declarations.is_empty() {
            continue;
        }
        let group = r.rules_group.clone().unwrap_or_default();
        if let Some(context) = options.context.as_deref().filter(|c| !c.is_empty()) {
            store_css_rule(ctx, context, &r.selector, &r.declarations, &group);
        }
        objects.push(CssRule::from_map(ctx, &r.selector, &r.declarations, &group));
    }
    if objects.is_empty() {
        return String::new();
    }
    compile_stylesheet_from_css_rules(ctx, objects, options)
}

/// `wp_style_engine_get_stylesheet_from_context( $context, $options )`.
pub fn wp_style_engine_get_stylesheet_from_context(
    ctx: &Ctx,
    context: &str,
    options: &StylesheetOptions,
) -> String {
    let rules = get_store_rules(ctx, context);
    compile_stylesheet_from_css_rules(ctx, rules, options)
}

/// Convenience: `wp_style_engine_get_styles()` with a value-based options array
/// (`selector`, `context`, `convert_vars_to_classnames`), returning the PHP array.
pub fn wp_style_engine_get_styles_value(ctx: &Ctx, block_styles: &Value, options: &Value) -> Value {
    let o = StyleEngineOptions {
        selector: aget(options, "selector")
            .filter(|v| !v.is_null())
            .map(crate::arr::to_str),
        context: aget(options, "context")
            .filter(|v| !v.is_null())
            .map(crate::arr::to_str),
        convert_vars_to_classnames: aget(options, "convert_vars_to_classnames")
            .is_some_and(|v| v == &Value::Bool(true)),
    };
    wp_style_engine_get_styles(ctx, block_styles, &o).to_value()
}
