//! The style engine API of the script loader, backed by rf-themejson's style engine.
//!
//! RustFolio has a single set of `WP_Style_Engine_CSS_Rules_Store`s per request, owned by
//! rf-themejson ([`rf_themejson::style_engine::StyleEngineStores`]): block supports
//! (rf-supports), theme.json code and the script loader all store into it, and
//! [`crate::loader::wp_enqueue_stored_styles`] prints from it. The types here are the
//! script loader's lightweight value types (kept for compatibility); every function
//! converts to rf-themejson's `WP_Style_Engine_*` port, so the output is that of the one
//! style engine implementation.

use indexmap::IndexMap;
use rf_core::{Ctx, Value, json};
use rf_themejson::style_engine as se;

/// `WP_Style_Engine_CSS_Declarations`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CssDeclarations {
    pub declarations: IndexMap<String, String>,
    /// property → options (only `important` is used).
    pub options: IndexMap<String, bool>,
}

/// `sanitize_key()` (without the `sanitize_key` filter).
pub fn sanitize_key(key: &str) -> String {
    rf_themejson::util::sanitize_key(None, key)
}

impl CssDeclarations {
    pub fn new(decls: &[(&str, &str)]) -> Self {
        let mut d = CssDeclarations::default();
        for (p, v) in decls {
            d.add_declaration(p, &json!(v), false);
        }
        d
    }

    /// Build from a PHP-style `property => value` map.
    pub fn from_value(v: &Value) -> Self {
        let mut d = CssDeclarations::default();
        if let Value::Object(m) = v {
            for (p, val) in m {
                d.add_declaration(p, val, false);
            }
        }
        d
    }

    /// `add_declaration( $property, $value, $options )`.
    pub fn add_declaration(&mut self, property: &str, value: &Value, important: bool) {
        let property = sanitize_key(property);
        if property.is_empty() || property == "0" {
            return;
        }
        let Value::String(value) = value else { return };
        let value = rf_themejson::util::php_trim(value);
        if value.is_empty() {
            return;
        }
        self.declarations.insert(property.clone(), value.to_string());
        if important {
            self.options.insert(property, true);
        } else {
            self.options.shift_remove(&property);
        }
    }

    pub fn remove_declaration(&mut self, property: &str) {
        self.declarations.shift_remove(property);
        self.options.shift_remove(property);
    }

    /// Merge another declarations object (`WP_Style_Engine_CSS_Rule::add_declarations`).
    pub fn merge(&mut self, other: &CssDeclarations) {
        for (p, v) in &other.declarations {
            let imp = other.options.get(p).copied().unwrap_or(false);
            self.add_declaration(p, &json!(v), imp);
        }
    }

    /// The same declarations as rf-themejson's `WP_Style_Engine_CSS_Declarations`.
    pub fn to_themejson(&self, ctx: &Ctx) -> se::CssDeclarations {
        let mut d = se::CssDeclarations::default();
        for (p, v) in &self.declarations {
            let important = self.options.get(p).copied().unwrap_or(false);
            d.add_declaration(ctx, p, &Value::String(v.clone()), se::DeclarationOptions { important });
        }
        d
    }

    /// From rf-themejson's `WP_Style_Engine_CSS_Declarations`.
    pub fn from_themejson(d: &se::CssDeclarations) -> Self {
        let options = d.get_declaration_options().iter().filter(|(_, o)| o.important).map(|(k, _)| (k.clone(), true)).collect();
        CssDeclarations { declarations: d.get_declarations().clone(), options }
    }

    /// `get_declarations_string( $should_prettify, $indent_count )`.
    pub fn get_declarations_string(&self, ctx: &Ctx, prettify: bool, indent_count: usize) -> String {
        self.to_themejson(ctx).get_declarations_string(ctx, prettify, indent_count)
    }
}

/// `WP_Style_Engine_CSS_Rule`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CssRule {
    pub selector: String,
    pub declarations: CssDeclarations,
    pub rules_group: String,
}

impl CssRule {
    pub fn new(selector: &str, declarations: CssDeclarations, rules_group: &str) -> Self {
        CssRule { selector: selector.into(), declarations, rules_group: rules_group.into() }
    }

    /// The same rule as rf-themejson's `WP_Style_Engine_CSS_Rule`.
    pub fn to_themejson(&self, ctx: &Ctx) -> se::CssRule {
        se::CssRule::new(ctx, &self.selector, &self.declarations.to_themejson(ctx), &self.rules_group)
    }

    /// From rf-themejson's `WP_Style_Engine_CSS_Rule`.
    pub fn from_themejson(r: &se::CssRule) -> Self {
        CssRule::new(r.get_selector(), CssDeclarations::from_themejson(r.get_declarations()), r.get_rules_group())
    }

    /// `get_css( $should_prettify, $indent_count )`.
    pub fn get_css(&self, ctx: &Ctx, prettify: bool, indent_count: usize) -> String {
        self.to_themejson(ctx).get_css(ctx, prettify, indent_count)
    }
}

/// A standalone `WP_Style_Engine_CSS_Rules_Store` value (the request's stores live in
/// rf-themejson; see the module docs).
#[derive(Debug, Clone, Default)]
pub struct RulesStore {
    pub name: String,
    pub rules: IndexMap<String, CssRule>,
}

impl RulesStore {
    /// `add_rule( $selector, $rules_group )` — returns the rule key.
    pub fn add_rule(&mut self, selector: &str, rules_group: &str) -> Option<String> {
        let selector = selector.trim();
        let rules_group = rules_group.trim();
        if selector.is_empty() {
            return None;
        }
        let key = if rules_group.is_empty() { selector.to_string() } else { format!("{rules_group} {selector}") };
        self.rules.entry(key.clone()).or_insert_with(|| CssRule::new(selector, CssDeclarations::default(), rules_group));
        Some(key)
    }

    pub fn remove_rule(&mut self, selector: &str) {
        self.rules.shift_remove(selector);
    }
}

/// `WP_Style_Engine::get_store( $name )->get_all_rules()` (rf-themejson's store; the
/// deprecated `AssetProviders::style_engine_stores` mirror of it is not read).
pub fn get_store_rules(ctx: &Ctx, store_name: &str) -> Vec<CssRule> {
    if store_name.is_empty() {
        return Vec::new();
    }
    se::get_store_rules(ctx, store_name).iter().map(CssRule::from_themejson).collect()
}

/// Names of all stores (`array_keys( WP_Style_Engine_CSS_Rules_Store::get_stores() )`).
pub fn get_store_names(ctx: &Ctx) -> Vec<String> {
    se::get_store_names(ctx)
}

/// `WP_Style_Engine_CSS_Rules_Store::remove_all_stores()`.
pub fn remove_all_stores(ctx: &Ctx) {
    se::remove_all_stores(ctx);
}

/// `WP_Style_Engine::store_css_rule( $store_name, $selector, $declarations, $rules_group )`
/// (into rf-themejson's stores).
pub fn store_css_rule(ctx: &Ctx, store_name: &str, selector: &str, declarations: &CssDeclarations, rules_group: &str) {
    if store_name.is_empty() || selector.is_empty() || declarations.declarations.is_empty() {
        return;
    }
    se::store_css_declarations(ctx, store_name, selector, &declarations.to_themejson(ctx), rules_group);
}

/// Options for compiling stylesheets.
#[derive(Debug, Clone, Default)]
pub struct StyleEngineOptions {
    /// Store the rules in this context while compiling (`context`).
    pub context: Option<String>,
    /// Combine selectors with identical declarations.
    pub optimize: bool,
    /// `None` → `SCRIPT_DEBUG`.
    pub prettify: Option<bool>,
}

impl StyleEngineOptions {
    fn to_themejson(&self) -> se::StylesheetOptions {
        se::StylesheetOptions { context: self.context.clone(), optimize: self.optimize, prettify: self.prettify }
    }
}

/// `WP_Style_Engine::compile_stylesheet_from_css_rules()` (`WP_Style_Engine_Processor`).
pub fn compile_stylesheet_from_css_rules(ctx: &Ctx, rules: Vec<CssRule>, options: &StyleEngineOptions) -> String {
    let rules = rules.iter().map(|r| r.to_themejson(ctx)).collect();
    se::compile_stylesheet_from_css_rules(ctx, rules, &options.to_themejson())
}

/// A CSS rule as passed to `wp_style_engine_get_stylesheet_from_css_rules()`.
#[derive(Debug, Clone, Default)]
pub struct CssRuleInput {
    pub selector: String,
    pub declarations: CssDeclarations,
    pub rules_group: Option<String>,
}

/// `wp_style_engine_get_stylesheet_from_css_rules( $css_rules, $options )`.
pub fn wp_style_engine_get_stylesheet_from_css_rules(ctx: &Ctx, css_rules: &[CssRuleInput], options: &StyleEngineOptions) -> String {
    let mut objects = Vec::new();
    for r in css_rules {
        if r.selector.is_empty() || r.selector == "0" || r.declarations.declarations.is_empty() {
            continue;
        }
        let group = r.rules_group.clone().unwrap_or_default();
        let decls = r.declarations.to_themejson(ctx);
        if let Some(c) = options.context.as_deref().filter(|c| !c.is_empty()) {
            se::store_css_declarations(ctx, c, &r.selector, &decls, &group);
        }
        objects.push(se::CssRule::new(ctx, &r.selector, &decls, &group));
    }
    if objects.is_empty() {
        return String::new();
    }
    se::compile_stylesheet_from_css_rules(ctx, objects, &options.to_themejson())
}

/// `wp_style_engine_get_stylesheet_from_context( $context, $options )`.
pub fn wp_style_engine_get_stylesheet_from_context(ctx: &Ctx, context: &str, options: &StyleEngineOptions) -> String {
    se::wp_style_engine_get_stylesheet_from_context(ctx, context, &options.to_themejson())
}

/// `safecss_filter_attr( $css )` (rf-themejson's port).
pub fn safecss_filter_attr(ctx: &Ctx, css: &str) -> String {
    rf_themejson::kses::safecss_filter_attr(Some(ctx), css)
}
