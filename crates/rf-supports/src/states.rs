//! wp-includes/block-supports/states.php: per-instance pseudo-state (`:hover`, `:focus`, …)
//! and responsive viewport (`@mobile`, `@tablet`) block styles.
//!
//! `render_block` compiles the state styles of `attrs.style` into `!important` rules scoped to
//! a `wp-states-<hash>` class (stored in the `block-supports` context) and adds the class to
//! the wrapper.

use crate::util::*;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Map, Value, json};
use rf_themejson::GlobalContext;
use rf_themejson::style_engine::{CssDeclarations, DeclarationOptions};
use rf_themejson::theme_json::consts::{
    ELEMENTS, valid_block_pseudo_selectors, valid_element_pseudo_selectors,
};

/// `wp_normalize_state_preset_vars( $value )` — `var:preset|x|y` → `var(--wp--preset--x--y)`,
/// recursively.
pub fn wp_normalize_state_preset_vars(value: &Value) -> Value {
    match value {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), wp_normalize_state_preset_vars(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(wp_normalize_state_preset_vars).collect()),
        Value::String(s) if s.starts_with("var:preset|") => {
            let unwrapped_name = s["var:".len()..].replace('|', "--");
            Value::String(format!("var(--wp--{unwrapped_name})"))
        }
        _ => value.clone(),
    }
}

/// `wp_normalize_state_style_for_css_output( $style )` — drops `layout` and normalizes preset
/// vars.
pub fn wp_normalize_state_style_for_css_output(style: &Value) -> Value {
    let mut style = style.clone();
    if let Value::Object(m) = &mut style {
        m.shift_remove("layout");
    }
    wp_normalize_state_preset_vars(&style)
}

fn has_decl(d: &IndexMap<String, Value>, k: &str) -> bool {
    match d.get(k) {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `wp_get_state_declarations_with_fallback_border_styles( $declarations )` — adds
/// `border(-side)-style: solid` when only a border color/width is set.
pub fn wp_get_state_declarations_with_fallback_border_styles(
    declarations: &IndexMap<String, Value>,
) -> IndexMap<String, Value> {
    let mut d = declarations.clone();
    let has_border_style = has_decl(&d, "border-style");
    let has_border_color = has_decl(&d, "border-color");
    let has_border_width = has_decl(&d, "border-width");
    if !has_border_style && (has_border_color || has_border_width) {
        d.insert("border-style".into(), json!("solid"));
    }
    for side in ["top", "right", "bottom", "left"] {
        let style_p = format!("border-{side}-style");
        let has_side_style = has_decl(&d, &style_p);
        let has_side_color = has_decl(&d, &format!("border-{side}-color"));
        let has_side_width = has_decl(&d, &format!("border-{side}-width"));
        if !has_border_style && !has_side_style && (has_side_color || has_side_width) {
            d.insert(style_p, json!("solid"));
        }
    }
    d
}

/// `wp_get_state_declarations_with_background_resets( $declarations )` — a state background
/// color must override a base gradient: adds `background-image: unset`.
pub fn wp_get_state_declarations_with_background_resets(
    declarations: &IndexMap<String, Value>,
) -> IndexMap<String, Value> {
    let mut d = declarations.clone();
    if has_decl(&d, "background-color")
        && !has_decl(&d, "background")
        && !has_decl(&d, "background-image")
    {
        d.insert("background-image".into(), json!("unset"));
    }
    d
}

fn dimension_is_set(v: Option<&Value>) -> bool {
    match v {
        Some(Value::String(s)) => !php_trim(s).is_empty(),
        Some(Value::Number(_)) => true,
        _ => false,
    }
}

/// `wp_get_state_style_with_fallback_dimension_styles( $state_style )` — an explicit aspect
/// ratio unsets heights, a height unsets the aspect ratio.
pub fn wp_get_state_style_with_fallback_dimension_styles(state_style: &Value) -> Value {
    if !is_array(state_style) {
        return state_style.clone();
    }
    let dimensions = get(state_style, &["dimensions"])
        .filter(|d| is_array(d))
        .cloned()
        .unwrap_or(json!([]));
    if empty(&dimensions) {
        return state_style.clone();
    }
    if crate::dimensions::wp_is_explicit_aspect_ratio_value(&get_or_null(
        &dimensions,
        &["aspectRatio"],
    )) {
        return array_replace_recursive(
            state_style,
            &json!({"dimensions": {"minHeight": "unset", "height": "unset"}}),
        );
    }
    if dimension_is_set(get(&dimensions, &["minHeight"]))
        || dimension_is_set(get(&dimensions, &["height"]))
    {
        return array_replace_recursive(
            state_style,
            &json!({"dimensions": {"aspectRatio": "unset"}}),
        );
    }
    state_style.clone()
}

/// One `array( 'selector' => ..., 'style' => ... )` group of [`wp_get_state_style_groups`].
#[derive(Debug, Clone, PartialEq)]
pub struct StateStyleGroup {
    /// `selector` (a string or `null`).
    pub selector: Value,
    /// `style`
    pub style: Value,
}

/// `wp_add_state_style_group( &$groups, $selector, $style )`.
fn wp_add_state_style_group(
    groups: &mut IndexMap<String, StateStyleGroup>,
    selector: &Value,
    style: Value,
) {
    let key = match selector {
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    let g = groups.entry(key).or_insert_with(|| StateStyleGroup {
        selector: selector.clone(),
        style: json!([]),
    });
    g.style = array_replace_recursive(&g.style, &style);
}

fn obj(k: &str, v: Value) -> Value {
    let mut m = Map::new();
    m.insert(k.to_string(), v);
    Value::Object(m)
}

/// `wp_get_state_style_groups( $state_style, $block_selectors )` — splits a state style by
/// the block's feature selectors.
pub fn wp_get_state_style_groups(
    state_style: &Value,
    block_selectors: &Value,
) -> Vec<StateStyleGroup> {
    let mut groups: IndexMap<String, StateStyleGroup> = IndexMap::new();
    let root = get_or_null(block_selectors, &["root"]);
    for (feature, feature_styles) in entries(state_style) {
        let feature_selectors = get(block_selectors, &[&feature]);
        if let Some(Value::String(_)) = feature_selectors {
            wp_add_state_style_group(
                &mut groups,
                feature_selectors.unwrap_or(&Value::Null),
                obj(&feature, feature_styles.clone()),
            );
            continue;
        }
        if let Some(fs) = feature_selectors.filter(|v| is_array(v))
            && is_array(feature_styles)
        {
            let mut remaining = to_map(feature_styles);
            for (subfeature, subfeature_selector) in entries(fs) {
                if subfeature == "root"
                    || !subfeature_selector.is_string()
                    || !key_exists(feature_styles, &subfeature)
                {
                    continue;
                }
                let sub = get_or_null(feature_styles, &[&subfeature]);
                wp_add_state_style_group(
                    &mut groups,
                    subfeature_selector,
                    obj(&feature, obj(&subfeature, sub)),
                );
                remaining.shift_remove(&subfeature);
            }
            if !remaining.is_empty() {
                let sel = get(fs, &["root"]).cloned().unwrap_or_else(|| root.clone());
                wp_add_state_style_group(
                    &mut groups,
                    &sel,
                    obj(&feature, Value::Object(remaining)),
                );
            }
            continue;
        }
        wp_add_state_style_group(&mut groups, &root, obj(&feature, feature_styles.clone()));
    }
    groups.into_values().collect()
}

/// `wp_get_root_state_style( $state_style, $nested_keys )` — the style without the nested
/// keys.
pub fn wp_get_root_state_style(state_style: &Value, nested_keys: &[&str]) -> Value {
    let mut root = state_style.clone();
    if let Value::Object(m) = &mut root {
        for k in nested_keys {
            m.shift_remove(*k);
        }
    }
    root
}

/// `wp_get_block_state_element_selectors( $root_selector )` — `WP_Theme_JSON::ELEMENTS`
/// selectors scoped to the block's root selector.
pub fn wp_get_block_state_element_selectors(
    root_selector: Option<&str>,
) -> IndexMap<String, String> {
    let Some(root_selector) = root_selector.filter(|s| !php_trim(s).is_empty()) else {
        return IndexMap::new();
    };
    let block_selectors = wp_split_selector_list(root_selector);
    let mut element_selectors = IndexMap::new();
    for (element_name, element_selector) in ELEMENTS {
        let mut selectors: Vec<String> = Vec::new();
        for block_selector in &block_selectors {
            let block_selector = php_trim(block_selector);
            if block_selector.is_empty() {
                continue;
            }
            if block_selector == *element_selector {
                selectors = vec![element_selector.to_string()];
                break;
            }
            let prefix = format!("{block_selector} ");
            if !element_selector.contains(',') {
                selectors.push(format!("{prefix}{element_selector}"));
                continue;
            }
            let prepended: Vec<String> = wp_split_selector_list(element_selector)
                .iter()
                .map(|s| format!("{prefix}{s}"))
                .collect();
            selectors.push(prepended.join(","));
        }
        if !selectors.is_empty() {
            element_selectors.insert(element_name.to_string(), selectors.join(","));
        }
    }
    element_selectors
}

/// One state CSS rule (`array( 'state', 'selector', 'declarations', 'rules_group' )`).
#[derive(Debug, Clone, PartialEq)]
pub struct StateCssRule {
    /// `state` (`:hover`, or `''` for responsive root styles).
    pub state: String,
    /// `selector` (a string or `null`).
    pub selector: Value,
    /// `declarations`
    pub declarations: IndexMap<String, Value>,
    /// `rules_group`
    pub rules_group: Option<String>,
}

impl StateCssRule {
    /// The rule as the PHP array (for `wp_json_encode()`).
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("state".into(), Value::String(self.state.clone()));
        m.insert("selector".into(), self.selector.clone());
        m.insert(
            "declarations".into(),
            Value::Object(
                self.declarations
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            ),
        );
        if let Some(g) = &self.rules_group {
            m.insert("rules_group".into(), Value::String(g.clone()));
        }
        Value::Object(m)
    }
}

/// `wp_add_block_state_style_rule( &$css_rules, $state, $selector, $style, $rules_group )`.
pub fn wp_add_block_state_style_rule(
    ctx: &Ctx,
    css_rules: &mut Vec<StateCssRule>,
    state: &str,
    selector: &Value,
    style: &Value,
    rules_group: Option<&str>,
) {
    if empty(style) || !is_array(style) {
        return;
    }
    let compiled = get_styles(ctx, &wp_normalize_state_style_for_css_output(style));
    let mut declarations = compiled.declarations.unwrap_or_default();
    // Base text alignment is class-based, so state styles need a declaration.
    if let Some(Value::String(text_align)) = get(style, &["typography", "textAlign"])
        && !php_trim(text_align).is_empty()
    {
        declarations.insert("text-align".into(), Value::String(text_align.clone()));
    }
    if declarations.is_empty() {
        return;
    }
    css_rules.push(StateCssRule {
        state: state.to_string(),
        selector: selector.clone(),
        declarations,
        rules_group: rules_group
            .filter(|g| !g.is_empty() && *g != "0")
            .map(str::to_string),
    });
}

/// `wp_get_block_state_style_rules( $state_styles, $block_type, $rules_group )`.
pub fn wp_get_block_state_style_rules(
    ctx: &Ctx,
    state_styles: &[(String, Value)],
    block_type: &BlockType,
    rules_group: Option<&str>,
) -> Vec<StateCssRule> {
    let mut css_rules = Vec::new();
    let block_selectors = Value::Object(block_type.selectors.clone());
    for (state, state_style) in state_styles {
        if empty(state_style) || !is_array(state_style) {
            continue;
        }
        for group in wp_get_state_style_groups(state_style, &block_selectors) {
            wp_add_block_state_style_rule(
                ctx,
                &mut css_rules,
                state,
                &group.selector,
                &group.style,
                rules_group,
            );
        }
    }
    css_rules
}

/// `wp_get_block_state_unique_class( $block_name, $css_rules )` — `wp-states-` + 8 hex chars
/// of the md5 of the JSON-encoded rules.
pub fn wp_get_block_state_unique_class(block_name: &str, css_rules: &[StateCssRule]) -> String {
    let data = json!({
        "blockName": block_name,
        "rules": css_rules.iter().map(StateCssRule::to_value).collect::<Vec<_>>(),
    });
    format!("wp-states-{}", &md5(&php_json_encode(&data))[..8])
}

/// `wp_split_selector_list( $selector )` — splits on top-level commas (not inside
/// parentheses).
pub fn wp_split_selector_list(selector: &str) -> Vec<String> {
    if !selector.contains(',') {
        return vec![selector.to_string()];
    }
    let mut selectors = Vec::new();
    let mut current = Vec::new();
    let mut depth = 0usize;
    for &c in selector.as_bytes() {
        if c == b'(' {
            depth += 1;
        } else if c == b')' && depth > 0 {
            depth -= 1;
        } else if c == b',' && depth == 0 {
            selectors.push(String::from_utf8_lossy(&current).into_owned());
            current.clear();
            continue;
        }
        current.push(c);
    }
    selectors.push(String::from_utf8_lossy(&current).into_owned());
    selectors
}

static LEADING_SELECTOR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([.#]?[-_a-zA-Z0-9]+|\[[^\]]+\])").expect("valid regex"));

/// `wp_build_state_selector( $base_selector, $block_selector, $state )` — replaces the leading
/// compound of each block selector with the instance class and appends the state.
pub fn wp_build_state_selector(base_selector: &str, block_selector: &Value, state: &str) -> String {
    let Value::String(block_selector) = block_selector else {
        return format!("{base_selector}{state}");
    };
    if php_trim(block_selector).is_empty() {
        return format!("{base_selector}{state}");
    }
    let mut scoped = Vec::new();
    for selector in wp_split_selector_list(block_selector) {
        let selector = php_trim(&selector);
        if selector.is_empty() {
            continue;
        }
        if let Some(m) = LEADING_SELECTOR_RE.find(selector) {
            scoped.push(format!("{base_selector}{}{state}", &selector[m.end()..]));
            continue;
        }
        scoped.push(format!("{base_selector}{state}"));
    }
    if scoped.is_empty() {
        format!("{base_selector}{state}")
    } else {
        scoped.join(", ")
    }
}

/// `wp_render_block_states_support( $block_content, $block )` — `render_block`.
pub fn wp_render_block_states_support(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    let Some(block_name) = get(block, &["blockName"]).filter(|v| !empty(v)).map(to_s) else {
        return block_content.to_string();
    };
    if block_content.is_empty() || block_content == "0" {
        return block_content.to_string();
    }
    let style = get_or_null(block, &["attrs", "style"]);
    if empty(&style) || !is_array(&style) {
        return block_content.to_string();
    }
    let Some(block_type) = get_block_type(ctx, Some(&block_name)) else {
        return block_content.to_string();
    };

    let supported_pseudo_states: &[&str] = valid_block_pseudo_selectors(&block_name).unwrap_or(&[]);
    let mut css_rules: Vec<StateCssRule> = Vec::new();
    // `wp_get_global_settings( array( 'viewport' ) )`, borrowed (the settings themselves
    // when the path is missing, like `_wp_array_get()`'s default).
    let global_settings = rf_themejson::wp_get_global_settings_rc(ctx, &GlobalContext::default());
    let viewport_settings =
        rf_themejson::arr::wp_array_get_ref(&global_settings, &["viewport"]).unwrap_or(&global_settings);
    let responsive_media_queries = rf_themejson::theme_json::selectors::get_viewport_media_queries(
        Some(viewport_settings),
        false,
    );

    for pseudo_state in supported_pseudo_states {
        let s = get_or_null(&style, &[pseudo_state]);
        if empty(&s) || !is_array(&s) {
            continue;
        }
        css_rules.extend(wp_get_block_state_style_rules(
            ctx,
            &[(pseudo_state.to_string(), s)],
            &block_type,
            None,
        ));
    }

    for (breakpoint, media_query) in &responsive_media_queries {
        let bp_style = get_or_null(&style, &[breakpoint]);
        if empty(&bp_style) || !is_array(&bp_style) {
            continue;
        }
        let mut nested: Vec<&str> = vec!["elements"];
        nested.extend_from_slice(supported_pseudo_states);
        let root_state_style = wp_get_root_state_style(&bp_style, &nested);
        if !empty(&root_state_style) {
            css_rules.extend(wp_get_block_state_style_rules(
                ctx,
                &[(String::new(), root_state_style)],
                &block_type,
                Some(media_query),
            ));
        }

        let elements = get_or_null(&bp_style, &["elements"]);
        if !empty(&elements) && is_array(&elements) {
            let root_selector = wp_get_block_css_selector(&block_type, "root", false);
            let element_selectors = wp_get_block_state_element_selectors(root_selector.as_deref());
            for (element_name, element_style) in entries(&elements) {
                let Some(element_selector) = element_selectors
                    .get(&element_name)
                    .filter(|s| !s.is_empty() && *s != "0")
                else {
                    continue;
                };
                if empty(element_style) || !is_array(element_style) {
                    continue;
                }
                let element_pseudo_states: &[&str] =
                    valid_element_pseudo_selectors(&element_name).unwrap_or(&[]);
                let root_element_style =
                    wp_get_root_state_style(element_style, element_pseudo_states);
                let sel = Value::String(element_selector.clone());
                wp_add_block_state_style_rule(
                    ctx,
                    &mut css_rules,
                    "",
                    &sel,
                    &root_element_style,
                    Some(media_query),
                );
                for pseudo_state in element_pseudo_states {
                    let ps = get_or_null(element_style, &[pseudo_state]);
                    if empty(&ps) || !is_array(&ps) {
                        continue;
                    }
                    wp_add_block_state_style_rule(
                        ctx,
                        &mut css_rules,
                        pseudo_state,
                        &sel,
                        &ps,
                        Some(media_query),
                    );
                }
            }
        }

        for pseudo_state in supported_pseudo_states {
            let s = get_or_null(&bp_style, &[pseudo_state]);
            if empty(&s) || !is_array(&s) {
                continue;
            }
            css_rules.extend(wp_get_block_state_style_rules(
                ctx,
                &[(pseudo_state.to_string(), s)],
                &block_type,
                Some(media_query),
            ));
        }
    }

    if css_rules.is_empty() {
        return block_content.to_string();
    }
    let unique_class = wp_get_block_state_unique_class(&block_name, &css_rules);

    // State styles are output as !important so they override the block's base (inline or
    // preset class) styles.
    let mut style_rules: Vec<Rule> = Vec::new();
    for rule in &css_rules {
        let important_values = wp_get_state_declarations_with_background_resets(&rule.declarations);
        let mut important = CssDeclarations::default();
        for (property, value) in &important_values {
            important.add_declaration(ctx, property, value, DeclarationOptions { important: true });
        }
        let selector =
            wp_build_state_selector(&format!(".{unique_class}"), &rule.selector, &rule.state);
        style_rules.push(Rule {
            selector: selector.clone(),
            declarations: RuleDeclarations::Object(important),
            rules_group: rule.rules_group.clone(),
        });

        let mut fallback =
            wp_get_state_declarations_with_fallback_border_styles(&rule.declarations);
        for property in rule.declarations.keys() {
            fallback.shift_remove(property);
        }
        if fallback.is_empty() {
            continue;
        }
        style_rules.push(Rule::from_pairs(
            selector,
            fallback.into_iter().collect(),
            rule.rules_group.clone(),
        ));
    }
    stylesheet_from_css_rules(ctx, &style_rules, Some("block-supports"), Some(false));

    on_first_tag(block_content, |tags| {
        tags.add_class(&unique_class);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_vars() {
        assert_eq!(
            wp_normalize_state_preset_vars(&json!({"a": "var:preset|color|red"})),
            json!({"a": "var(--wp--preset--color--red)"})
        );
    }

    #[test]
    fn split_and_build() {
        assert_eq!(
            wp_split_selector_list("a, b:is(c,d)"),
            vec!["a", " b:is(c,d)"]
        );
        assert_eq!(
            wp_build_state_selector(
                ".x",
                &json!(".wp-block-button .wp-block-button__link"),
                ":hover"
            ),
            ".x .wp-block-button__link:hover"
        );
        assert_eq!(
            wp_build_state_selector(".x", &Value::Null, ":hover"),
            ".x:hover"
        );
        assert_eq!(
            wp_build_state_selector(".x", &json!(".a, .b c"), ""),
            ".x, .x c"
        );
    }

    #[test]
    fn border_fallbacks() {
        let mut d = IndexMap::new();
        d.insert("border-top-color".to_string(), json!("red"));
        let f = wp_get_state_declarations_with_fallback_border_styles(&d);
        assert_eq!(f.get("border-top-style"), Some(&json!("solid")));
    }
}
