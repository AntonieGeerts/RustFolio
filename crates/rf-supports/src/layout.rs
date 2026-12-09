//! wp-includes/block-supports/layout.php — the layout block support: container classes and
//! generated layout CSS (flow / constrained / flex / grid, block gap, responsive viewport
//! overrides), child layout (flex sizing, grid spans) with the parent layout made available by
//! `wp_add_parent_layout_to_parsed_block()`, and the classic-theme back-compat filters
//! `wp_restore_group_inner_container()` / `wp_restore_image_outer_container()`.
//!
//! `wp_register_layout_support()` lives in rf-blocks; `wp_get_layout_definitions()` in
//! rf-themejson (both re-exported).

use crate::util::*;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::{Ctx, Map, Value, json};
use rf_html::{AttributeValue, TagProcessor, TagQuery};
use rf_themejson::GlobalContext;

pub use rf_blocks::core_supports::wp_register_layout_support;
pub use rf_themejson::layout::wp_get_layout_definitions;

const CHILD_LAYOUT_KEYS: &[&str] = &[
    "selfStretch",
    "flexSize",
    "columnStart",
    "columnSpan",
    "rowStart",
    "rowSpan",
];

/// `wp_get_block_style_variation_name_from_registered_style( $class_name, $registered_styles )`
/// — the first `is-style-*` class naming a registered (non-default) style. `registered_names`
/// are the `name`s of the registered styles.
pub fn wp_get_block_style_variation_name_from_registered_style(
    class_name: &str,
    registered_names: &[String],
) -> Option<String> {
    if class_name.is_empty() || class_name == "0" {
        return None;
    }
    let names: Vec<&String> = registered_names
        .iter()
        .filter(|n| !n.is_empty() && n.as_str() != "0")
        .collect();
    for class in class_name.split(' ') {
        if let Some(variation) = class.strip_prefix("is-style-")
            && variation != "default"
            && names.iter().any(|n| n.as_str() == variation)
        {
            return Some(variation.to_string());
        }
    }
    None
}

/// `wp_get_layout_child_values( $layout )` — only the child layout keys.
pub fn wp_get_layout_child_values(layout: &Value) -> Value {
    if !is_array(layout) {
        return json!([]);
    }
    let m: Map<String, Value> = entries(layout)
        .into_iter()
        .filter(|(k, _)| CHILD_LAYOUT_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k, v.clone()))
        .collect();
    Value::Object(m)
}

/// `wp_get_layout_container_values( $layout )` — everything but the child layout keys.
pub fn wp_get_layout_container_values(layout: &Value) -> Value {
    if !is_array(layout) {
        return json!([]);
    }
    let m: Map<String, Value> = entries(layout)
        .into_iter()
        .filter(|(k, _)| !CHILD_LAYOUT_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k, v.clone()))
        .collect();
    Value::Object(m)
}

static UNSAFE_GAP_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\\(&=}]|/\*").expect("valid regex"));

fn unsafe_gap(v: &Value) -> bool {
    truthy(v) && UNSAFE_GAP_RE.is_match(&to_s(v))
}

/// `wp_sanitize_block_gap_value( $gap_value )` — drops values that could break out of a CSS
/// declaration.
pub fn wp_sanitize_block_gap_value(gap_value: &Value) -> Value {
    if is_array(gap_value) {
        let mut m = Map::new();
        for (k, v) in entries(gap_value) {
            let scalar = matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_));
            m.insert(
                k,
                if !scalar || unsafe_gap(v) {
                    Value::Null
                } else {
                    v.clone()
                },
            );
        }
        return match gap_value {
            Value::Array(_) => Value::Array(m.into_iter().map(|(_, v)| v).collect()),
            _ => Value::Object(m),
        };
    }
    if unsafe_gap(gap_value) {
        Value::Null
    } else {
        gap_value.clone()
    }
}

/// PHP `floatval()` of a value.
fn floatval(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => rf_core::php::floatval(s),
        Value::Bool(true) => 1.0,
        _ => 0.0,
    }
}

/// PHP `(string) $float`.
fn float_str(f: f64) -> String {
    rf_core::php::float_to_string(f)
}

/// PHP loose `$a && $b`-style truthiness of an optional value.
fn t(v: Option<&Value>) -> bool {
    v.is_some_and(truthy)
}

/// `wp_get_child_layout_style_rules( $selector, $child_layout, $parent_layout, $viewport_overrides )`.
pub fn wp_get_child_layout_style_rules(
    selector: &str,
    child_layout: &Value,
    parent_layout: &Value,
    viewport_overrides: Option<&Value>,
) -> Vec<Rule> {
    let base_child_layout = if is_array(child_layout) {
        child_layout.clone()
    } else {
        json!([])
    };
    let viewport_overrides = viewport_overrides.filter(|v| is_array(v));
    let child_layout = match viewport_overrides {
        None => base_child_layout.clone(),
        Some(o) => array_replace(&base_child_layout, o),
    };
    let has_override = |p: &str| viewport_overrides.is_some_and(|o| key_exists(o, p));
    let mut decls: Vec<(String, Value)> = Vec::new();
    let set = |decls: &mut Vec<(String, Value)>, k: &str, v: Value| {
        if let Some(e) = decls.iter_mut().find(|(p, _)| p == k) {
            e.1 = v;
        } else {
            decls.push((k.to_string(), v));
        }
    };
    let mut child_layout_styles: Vec<Rule> = Vec::new();

    let self_stretch = get(&child_layout, &["selfStretch"]);
    let base_self_stretch = get(&base_child_layout, &["selfStretch"]);
    let is = |v: Option<&Value>, s: &str| v.and_then(Value::as_str) == Some(s);
    let in_size = |v: Option<&Value>| is(v, "fixed") || is(v, "fixedNoShrink");

    if viewport_overrides.is_none() || has_override("selfStretch") || has_override("flexSize") {
        if viewport_overrides.is_some()
            && (is(self_stretch, "fit") || is(self_stretch, "fill"))
            && in_size(base_self_stretch)
            && isset(&base_child_layout, &["flexSize"])
        {
            set(&mut decls, "flex-basis", json!("unset"));
            if is(base_self_stretch, "fixedNoShrink") {
                set(&mut decls, "flex-shrink", json!("unset"));
            }
        }
        if in_size(self_stretch) && isset(&child_layout, &["flexSize"]) {
            set(
                &mut decls,
                "flex-basis",
                get_or_null(&child_layout, &["flexSize"]),
            );
            if is(self_stretch, "fixedNoShrink") {
                set(&mut decls, "flex-shrink", json!("0"));
            } else if viewport_overrides.is_some() && is(base_self_stretch, "fixedNoShrink") {
                set(&mut decls, "flex-shrink", json!("unset"));
            }
            set(&mut decls, "box-sizing", json!("border-box"));
        } else if is(self_stretch, "fill") {
            set(&mut decls, "flex-grow", json!("1"));
        }
    }

    let column_start = get(&child_layout, &["columnStart"]);
    let column_span = get(&child_layout, &["columnSpan"]);
    if viewport_overrides.is_none() || has_override("columnStart") || has_override("columnSpan") {
        if t(column_start) && t(column_span) {
            set(
                &mut decls,
                "grid-column",
                Value::String(format!(
                    "{} / span {}",
                    to_s(column_start.unwrap()),
                    to_s(column_span.unwrap())
                )),
            );
        } else if t(column_start) {
            set(
                &mut decls,
                "grid-column",
                Value::String(to_s(column_start.unwrap())),
            );
        } else if t(column_span) {
            set(
                &mut decls,
                "grid-column",
                Value::String(format!("span {}", to_s(column_span.unwrap()))),
            );
        }
    }

    let row_start = get(&child_layout, &["rowStart"]);
    let row_span = get(&child_layout, &["rowSpan"]);
    if viewport_overrides.is_none() || has_override("rowStart") || has_override("rowSpan") {
        if t(row_start) && t(row_span) {
            set(
                &mut decls,
                "grid-row",
                Value::String(format!(
                    "{} / span {}",
                    to_s(row_start.unwrap()),
                    to_s(row_span.unwrap())
                )),
            );
        } else if t(row_start) {
            set(
                &mut decls,
                "grid-row",
                Value::String(to_s(row_start.unwrap())),
            );
        } else if t(row_span) {
            set(
                &mut decls,
                "grid-row",
                Value::String(format!("span {}", to_s(row_span.unwrap()))),
            );
        }
    }

    if !decls.is_empty() {
        child_layout_styles.push(Rule::from_pairs(selector, decls, None));
    }

    let minimum_column_width = get(parent_layout, &["minimumColumnWidth"]);
    let column_count = get(parent_layout, &["columnCount"]);

    // If columnSpan or columnStart is set, and the parent grid is responsive, the columnSpan
    // should be removed once the grid is smaller than the span, and columnStart once the
    // grid has less columns than the start.
    if viewport_overrides.is_none()
        && (t(column_span) || t(column_start))
        && (t(minimum_column_width) || !t(column_count))
    {
        let column_span_number = column_span.map(floatval).unwrap_or(0.0);
        let column_start_number = column_start.map(floatval).unwrap_or(0.0);
        let parent_column_width = if t(minimum_column_width) {
            to_s(minimum_column_width.unwrap())
        } else {
            "12rem".to_string()
        };
        let mut parent_column_value = rf_core::php::floatval(&parent_column_width);
        // explode( $parent_column_value, $parent_column_width ).
        let needle = float_str(parent_column_value);
        let parts: Vec<&str> = parent_column_width.split(needle.as_str()).collect();

        let num_cols_to_break_at = if column_span_number != 0.0 && column_start_number != 0.0 {
            column_start_number + column_span_number - 1.0
        } else if column_span_number != 0.0 {
            column_span_number
        } else {
            column_start_number
        };

        let parent_column_unit: String = if parts.len() <= 1 {
            parent_column_value = 12.0;
            "rem".into()
        } else {
            let u = parts[1];
            if ["px", "rem", "em"].contains(&u) {
                u.to_string()
            } else {
                "rem".into()
            }
        };

        let default_gap_value = if parent_column_unit == "px" {
            24.0
        } else {
            1.5
        };
        let container_query_value = num_cols_to_break_at * parent_column_value
            + (num_cols_to_break_at - 1.0) * default_gap_value;
        let minimum_container_query_value = parent_column_value * 2.0 + default_gap_value - 1.0;
        let container_query_value = format!(
            "{}{}",
            float_str(container_query_value.max(minimum_container_query_value)),
            parent_column_unit
        );
        let span_gt_one = column_span.is_some_and(|s| t(Some(s)) && floatval(s) > 1.0);
        let grid_column_value = if span_gt_one { "1/-1" } else { "auto" };

        child_layout_styles.push(
            Rule::new(
                selector,
                vec![
                    ("grid-column", json!(grid_column_value)),
                    ("grid-row", json!("auto")),
                ],
            )
            .with_rules_group(Some(format!(
                "@container (max-width: {container_query_value} )"
            ))),
        );
    }

    child_layout_styles
}

/// Options of [`wp_get_layout_style`] (`$options`).
#[derive(Debug, Clone, Default)]
pub struct LayoutStyleOptions {
    /// `rules_group` — e.g. a viewport media query.
    pub rules_group: Option<String>,
    /// `viewport_overrides` — the layout values changed for a viewport.
    pub viewport_overrides: Option<Value>,
    /// `has_block_gap_override`.
    pub has_block_gap_override: bool,
}

/// `var:preset|spacing|slug` → `var(--wp--preset--spacing--slug)`.
fn spacing_preset_var(v: &Value) -> Value {
    if let Value::String(s) = v
        && s.contains("var:preset|spacing|")
    {
        let index_to_splice = s.rfind('|').map(|i| i + 1).unwrap_or(0);
        let slug = wp_to_kebab_case(&s[index_to_splice..]);
        return Value::String(format!("var(--wp--preset--spacing--{slug})"));
    }
    v.clone()
}

/// PHP `reset( $array )` (first value, `false` when empty).
fn reset(v: &Value) -> Value {
    values(v)
        .first()
        .map(|x| (*x).clone())
        .unwrap_or(Value::Bool(false))
}

/// The `top`/`left` gap combination shared by the flex and grid layouts.
fn combined_gap(gap_value: &Value, fallback_gap_value: &Value) -> String {
    let mut combined = String::new();
    let sides: &[&str] = if is_array(gap_value) {
        &["top", "left"]
    } else {
        &["top"]
    };
    for side in sides {
        let mut process_value = gap_value.clone();
        if is_array(gap_value) {
            let fallback_value = if is_array(fallback_gap_value) {
                get(fallback_gap_value, &[side])
                    .cloned()
                    .unwrap_or_else(|| reset(fallback_gap_value))
            } else {
                fallback_gap_value.clone()
            };
            process_value = get(gap_value, &[side]).cloned().unwrap_or(fallback_value);
        }
        process_value = spacing_preset_var(&process_value);
        combined.push_str(&to_s(&process_value));
        combined.push(' ');
    }
    php_trim(&combined).to_string()
}

/// `wp_get_layout_style( $selector, $layout, $has_block_gap_support, $gap_value,
/// $should_skip_gap_serialization, $fallback_gap_value, $block_spacing, $options )` — stores
/// the layout rules in the `block-supports` style engine store and returns the compiled CSS.
#[allow(clippy::too_many_arguments)]
pub fn wp_get_layout_style(
    ctx: &Ctx,
    selector: &str,
    layout: &Value,
    has_block_gap_support: bool,
    gap_value: &Value,
    should_skip_gap_serialization: bool,
    fallback_gap_value: &Value,
    block_spacing: &Value,
    options: &LayoutStyleOptions,
) -> String {
    let base_layout = if is_array(layout) {
        layout.clone()
    } else {
        json!([])
    };
    let viewport_overrides = options.viewport_overrides.as_ref().filter(|v| !v.is_null());
    let layout_for_styles = match viewport_overrides {
        None => base_layout.clone(),
        Some(o) => array_replace(&base_layout, o),
    };
    let layout_type = get(&base_layout, &["type"])
        .map(to_s)
        .unwrap_or_else(|| "default".into());
    let rules_group = options.rules_group.clone();
    let has_block_gap_override = options.has_block_gap_override;
    let should_output_block_gap = viewport_overrides.is_none() || has_block_gap_override;
    let has_override = |p: &str| viewport_overrides.is_some_and(|o| key_exists(o, p));
    let lfs = |k: &str| get(&layout_for_styles, &[k]);
    let mut layout_styles: Vec<Rule> = Vec::new();
    let mut gap_value = gap_value.clone();

    let push_flow_gap = |layout_styles: &mut Vec<Rule>, gap_value: &mut Value| {
        if is_array(gap_value) {
            *gap_value = get_or_null(gap_value, &["top"]);
        }
        if !gap_value.is_null() && !should_skip_gap_serialization {
            *gap_value = spacing_preset_var(gap_value);
            layout_styles.push(Rule::new(
                format!("{selector} > *"),
                vec![
                    ("margin-block-start", json!("0")),
                    ("margin-block-end", json!("0")),
                ],
            ));
            layout_styles.push(Rule::new(
                format!("{selector} > * + *"),
                vec![
                    ("margin-block-start", gap_value.clone()),
                    ("margin-block-end", json!("0")),
                ],
            ));
        }
    };

    match layout_type.as_str() {
        "default" => {
            if has_block_gap_support && should_output_block_gap {
                push_flow_gap(&mut layout_styles, &mut gap_value);
            }
        }
        "constrained" => {
            let content_size = lfs("contentSize").cloned().unwrap_or(json!(""));
            let wide_size = lfs("wideSize").cloned().unwrap_or(json!(""));
            let justify_content = lfs("justifyContent").cloned().unwrap_or(json!("center"));
            let has_justify_content_override = has_override("justifyContent");
            let has_content_size_override = has_override("contentSize");
            let has_wide_size_override = has_override("wideSize");
            let should_output_constrained_sizes =
                viewport_overrides.is_none() || has_content_size_override || has_wide_size_override;
            let is_resetting_constrained_sizes = viewport_overrides.is_some()
                && ((has_content_size_override && !truthy(&content_size))
                    || (has_wide_size_override && !truthy(&wide_size)));

            let all_max_width_value = if truthy(&content_size) {
                to_s(&content_size)
            } else if truthy(&wide_size) && !has_content_size_override {
                to_s(&wide_size)
            } else {
                "var(--wp--style--global--content-size, none)".into()
            };
            let wide_max_width_value = if truthy(&wide_size) {
                to_s(&wide_size)
            } else if truthy(&content_size) && !has_wide_size_override {
                to_s(&content_size)
            } else {
                "var(--wp--style--global--wide-size, none)".into()
            };
            // Make sure there is a single CSS rule, and all tags are stripped for security.
            let all_max_width_value =
                safecss_filter_attr(ctx, all_max_width_value.split(';').next().unwrap_or(""));
            let wide_max_width_value =
                safecss_filter_attr(ctx, wide_max_width_value.split(';').next().unwrap_or(""));

            let jc = justify_content.as_str();
            let margin_left = if jc == Some("left") {
                "0 !important"
            } else {
                "auto !important"
            };
            let margin_right = if jc == Some("right") {
                "0 !important"
            } else {
                "auto !important"
            };

            if should_output_constrained_sizes
                && (truthy(&content_size) || truthy(&wide_size) || is_resetting_constrained_sizes)
            {
                let mut content_size_declarations = vec![("max-width", json!(all_max_width_value))];
                if viewport_overrides.is_none() || has_justify_content_override {
                    content_size_declarations.push(("margin-left", json!(margin_left)));
                    content_size_declarations.push(("margin-right", json!(margin_right)));
                }
                layout_styles.push(Rule::new(
                    format!(
                        "{selector} > :where(:not(.alignleft):not(.alignright):not(.alignfull))"
                    ),
                    content_size_declarations,
                ));
                layout_styles.push(Rule::new(
                    format!("{selector} > .alignwide"),
                    vec![("max-width", json!(wide_max_width_value))],
                ));
                layout_styles.push(Rule::new(
                    format!("{selector} .alignfull"),
                    vec![("max-width", json!("none"))],
                ));
            }

            if viewport_overrides.is_none() && !block_spacing.is_null() {
                let block_spacing_values = get_styles(ctx, &json!({ "spacing": block_spacing }));
                let decls = block_spacing_values.declarations.unwrap_or_default();
                // Handle negative margins for alignfull children of blocks with custom
                // padding set. They're added separately because padding might only be set on
                // one side.
                for (side, prop) in [("right", "padding-right"), ("left", "padding-left")] {
                    if let Some(v) = decls.get(prop).filter(|v| !v.is_null()) {
                        let mut padding = to_s(v);
                        // Add unit if 0.
                        if v == &json!("0") {
                            padding = "0px".into();
                        }
                        layout_styles.push(Rule::new(
                            format!("{selector} > .alignfull"),
                            vec![(
                                &format!("margin-{side}"),
                                json!(format!("calc({padding} * -1)")),
                            )],
                        ));
                    }
                }
            }

            if has_justify_content_override && !should_output_constrained_sizes {
                layout_styles.push(Rule::new(
                    format!(
                        "{selector} > :where(:not(.alignleft):not(.alignright):not(.alignfull))"
                    ),
                    vec![
                        ("margin-left", json!(margin_left)),
                        ("margin-right", json!(margin_right)),
                    ],
                ));
            } else if viewport_overrides.is_none() {
                if jc == Some("left") {
                    layout_styles.push(Rule::new(
                        format!(
                            "{selector} > :where(:not(.alignleft):not(.alignright):not(.alignfull))"
                        ),
                        vec![("margin-left", json!("0 !important"))],
                    ));
                }
                if jc == Some("right") {
                    layout_styles.push(Rule::new(
                        format!(
                            "{selector} > :where(:not(.alignleft):not(.alignright):not(.alignfull))"
                        ),
                        vec![("margin-right", json!("0 !important"))],
                    ));
                }
            }

            if has_block_gap_support && should_output_block_gap {
                push_flow_gap(&mut layout_styles, &mut gap_value);
            }
        }
        "flex" => {
            let layout_orientation = lfs("orientation").cloned().unwrap_or(json!("horizontal"));
            let horizontal = layout_orientation.as_str() == Some("horizontal");
            let mut justify_content_options: Vec<(&str, &str)> = vec![
                ("left", "flex-start"),
                ("right", "flex-end"),
                ("center", "center"),
            ];
            let mut vertical_alignment_options: Vec<(&str, &str)> = vec![
                ("top", "flex-start"),
                ("center", "center"),
                ("bottom", "flex-end"),
            ];
            if horizontal {
                justify_content_options.push(("space-between", "space-between"));
                vertical_alignment_options.push(("stretch", "stretch"));
            } else {
                justify_content_options.push(("stretch", "stretch"));
                vertical_alignment_options.push(("space-between", "space-between"));
            }
            let lookup =
                |opts: &[(&str, &'static str)], v: Option<&Value>| -> Option<&'static str> {
                    let v = v.filter(|v| truthy(v))?;
                    let k = to_s(v);
                    opts.iter().find(|(o, _)| *o == k).map(|(_, x)| *x)
                };
            let should_output_flex_wrap = viewport_overrides.is_none() || has_override("flexWrap");
            let should_output_flex_orientation =
                viewport_overrides.is_none() || has_override("orientation");
            let should_output_flex_justification = viewport_overrides.is_none()
                || has_override("justifyContent")
                || has_override("orientation");
            let should_output_flex_alignment = viewport_overrides.is_none()
                || has_override("verticalAlignment")
                || has_override("orientation");

            if should_output_flex_wrap
                && lfs("flexWrap").is_some_and(|v| truthy(v) && v.as_str() == Some("nowrap"))
            {
                layout_styles.push(Rule::new(selector, vec![("flex-wrap", json!("nowrap"))]));
            }

            if has_block_gap_support && should_output_block_gap && !gap_value.is_null() {
                let combined = combined_gap(&gap_value, fallback_gap_value);
                if !should_skip_gap_serialization {
                    layout_styles.push(Rule::new(selector, vec![("gap", json!(combined))]));
                }
            }

            if horizontal {
                // Add this style only if is not empty for backwards compatibility, since we
                // intend to convert blocks that had flex layout implemented by custom css.
                if should_output_flex_justification
                    && let Some(v) = lookup(&justify_content_options, lfs("justifyContent"))
                {
                    layout_styles.push(Rule::new(selector, vec![("justify-content", json!(v))]));
                }
                if should_output_flex_alignment
                    && let Some(v) = lookup(&vertical_alignment_options, lfs("verticalAlignment"))
                {
                    layout_styles.push(Rule::new(selector, vec![("align-items", json!(v))]));
                }
            } else {
                if should_output_flex_orientation {
                    layout_styles.push(Rule::new(
                        selector,
                        vec![("flex-direction", json!("column"))],
                    ));
                }
                if should_output_flex_justification
                    && let Some(v) = lookup(&justify_content_options, lfs("justifyContent"))
                {
                    layout_styles.push(Rule::new(selector, vec![("align-items", json!(v))]));
                } else if should_output_flex_justification {
                    layout_styles.push(Rule::new(
                        selector,
                        vec![("align-items", json!("flex-start"))],
                    ));
                }
                if should_output_flex_alignment
                    && let Some(v) = lookup(&vertical_alignment_options, lfs("verticalAlignment"))
                {
                    layout_styles.push(Rule::new(selector, vec![("justify-content", json!(v))]));
                }
            }
        }
        "grid" => {
            // If the gap value is an array, use the "left" value: it represents the vertical
            // gap, which is the relevant one for computing responsive grid columns.
            let mut responsive_gap_value = if is_array(fallback_gap_value) {
                get(fallback_gap_value, &["left"])
                    .cloned()
                    .unwrap_or_else(|| reset(fallback_gap_value))
            } else {
                fallback_gap_value.clone()
            };
            if has_block_gap_support && !gap_value.is_null() {
                let combined = combined_gap(&gap_value, fallback_gap_value);
                gap_value = json!(combined);
                responsive_gap_value = gap_value.clone();
            }
            // Ensure 0 values have a unit so they work in calc().
            if responsive_gap_value == json!("0") || responsive_gap_value == json!(0) {
                responsive_gap_value = json!("0px");
            }
            let responsive_gap = to_s(&responsive_gap_value);

            let mut should_output_grid_columns = viewport_overrides.is_none()
                || has_override("minimumColumnWidth")
                || has_override("columnCount")
                || has_override("autoFit");
            let column_count = lfs("columnCount").filter(|v| truthy(v)).cloned();
            let minimum_column_width = lfs("minimumColumnWidth").filter(|v| truthy(v)).cloned();
            let uses_gap_in_grid_columns = column_count.is_some() && minimum_column_width.is_some();
            if has_block_gap_override && uses_gap_in_grid_columns {
                should_output_grid_columns = true;
            }
            let should_output_grid_rows = (viewport_overrides.is_none()
                || has_override("rowCount"))
                && column_count.is_some()
                && lfs("rowCount").is_some_and(truthy);
            let mut grid_declarations: Vec<(&str, Value)> = Vec::new();
            let auto_placement = if lfs("autoFit").is_some_and(truthy) {
                "auto-fit"
            } else {
                "auto-fill"
            };

            if should_output_grid_columns
                && let (Some(cc), Some(mcw)) = (&column_count, &minimum_column_width)
            {
                let cc = to_s(cc);
                let max_value = format!(
                    "max(min({}, 100%), (100% - ({responsive_gap} * ({cc} - 1))) /{cc})",
                    to_s(mcw)
                );
                grid_declarations.push((
                    "grid-template-columns",
                    json!(format!(
                        "repeat({auto_placement}, minmax({max_value}, 1fr))"
                    )),
                ));
            } else if should_output_grid_columns && let Some(cc) = &column_count {
                grid_declarations.push((
                    "grid-template-columns",
                    json!(format!("repeat({}, minmax(0, 1fr))", to_s(cc))),
                ));
            } else if should_output_grid_columns {
                let mcw = minimum_column_width
                    .as_ref()
                    .map(to_s)
                    .unwrap_or_else(|| "12rem".into());
                grid_declarations.push((
                    "grid-template-columns",
                    json!(format!(
                        "repeat({auto_placement}, minmax(min({mcw}, 100%), 1fr))"
                    )),
                ));
            }

            if !grid_declarations.is_empty() {
                let base_cc = get(&base_layout, &["columnCount"]).is_some_and(truthy);
                let base_mcw = get(&base_layout, &["minimumColumnWidth"]).is_some_and(truthy);
                let base_has_container_type = !base_cc || base_mcw;
                if (column_count.is_none() || minimum_column_width.is_some())
                    && (viewport_overrides.is_none() || !base_has_container_type)
                {
                    grid_declarations.push(("container-type", json!("inline-size")));
                }
                layout_styles.push(Rule::new(selector, grid_declarations));
            }

            if should_output_grid_rows {
                let rc = lfs("rowCount").map(to_s).unwrap_or_default();
                layout_styles.push(Rule::new(
                    selector,
                    vec![(
                        "grid-template-rows",
                        json!(format!("repeat({rc}, minmax(1rem, auto))")),
                    )],
                ));
            }

            if has_block_gap_support
                && should_output_block_gap
                && !gap_value.is_null()
                && !should_skip_gap_serialization
            {
                layout_styles.push(Rule::new(selector, vec![("gap", gap_value.clone())]));
            }
        }
        _ => {}
    }

    if layout_styles.is_empty() {
        return String::new();
    }
    if let Some(g) = rules_group.filter(|g| !g.is_empty() && g != "0") {
        for s in &mut layout_styles {
            s.rules_group = Some(g.clone());
        }
    }
    // Add to the style engine store to enqueue and render layout styles. Return compiled
    // layout styles to retain backwards compatibility.
    stylesheet_from_css_rules(ctx, &layout_styles, Some("block-supports"), Some(false))
}

/// Per-request `static $global_styles` of `wp_render_layout_support_flag()`.
#[derive(Default)]
struct LayoutGlobalStyles(Option<std::rc::Rc<Value>>);

/// `wp_render_layout_support_flag( $block_content, $block )` — adds the layout container
/// classes (`is-layout-*`, `wp-container-*`, `wp-block-*-is-layout-*`) and generates the
/// layout CSS, and the child layout class/CSS for blocks inside flex/grid layouts.
pub fn wp_render_layout_support_flag(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    let block_type = get_block_type(ctx, block_name(block));
    let bt = block_type.as_deref();
    let block_supports_layout =
        has_support(bt, &["layout"], false) || has_support(bt, &["__experimentalLayout"], false);
    let style_attr = get(block, &["attrs", "style"])
        .cloned()
        .unwrap_or(json!([]));
    // A block with no layout support and no style attribute at all cannot produce layout
    // output, so return before resolving global settings.
    if !block_supports_layout && empty(&style_attr) {
        return block_content.to_string();
    }

    let global_settings = rf_themejson::wp_get_global_settings_rc(ctx, &GlobalContext::default());
    let viewport_settings = get(&global_settings, &["viewport"]);
    let responsive_media_queries =
        rf_themejson::theme_json::selectors::get_viewport_media_queries(viewport_settings, false);
    let child_layout = get(&style_attr, &["layout"])
        .cloned()
        .unwrap_or(Value::Null);

    // Collect responsive viewport child layout overrides so that a block with only responsive
    // child layout (no base child layout) is still processed.
    let mut viewport_child_layouts: Vec<(String, String, Value)> = Vec::new();
    for (breakpoint, media_query) in &responsive_media_queries {
        let viewport_child =
            wp_get_layout_child_values(&get_or_null(&style_attr, &[breakpoint, "layout"]));
        if !empty(&viewport_child) {
            viewport_child_layouts.push((breakpoint.clone(), media_query.clone(), viewport_child));
        }
    }

    if !block_supports_layout && !truthy(&child_layout) && viewport_child_layouts.is_empty() {
        return block_content.to_string();
    }

    let mut outer_class_names: Vec<String> = Vec::new();

    // Child layout specific logic.
    if truthy(&child_layout) || !viewport_child_layouts.is_empty() {
        let base_child_layout = wp_get_layout_child_values(&child_layout);
        let parent_layout = get(block, &["parentLayout"]).cloned().unwrap_or(json!([]));
        // Generates a unique class for child block layout styles from the properties that
        // affect layout styling only, so it is stable across renders.
        let parent_subset: Map<String, Value> = entries(&parent_layout)
            .into_iter()
            .filter(|(k, _)| k == "minimumColumnWidth" || k == "columnCount")
            .map(|(k, v)| (k, v.clone()))
            .collect();
        let mut hash_input = Map::new();
        hash_input.insert("layout".into(), base_child_layout.clone());
        hash_input.insert("parentLayout".into(), Value::Object(parent_subset));
        for (breakpoint, _, viewport_child) in &viewport_child_layouts {
            hash_input.insert(breakpoint.clone(), viewport_child.clone());
        }
        let container_content_class =
            wp_unique_id_from_values(&Value::Object(hash_input), "wp-container-content-");
        let selector = format!(".{container_content_class}");
        let mut child_layout_styles =
            wp_get_child_layout_style_rules(&selector, &base_child_layout, &parent_layout, None);

        // Emit responsive child layout CSS using the same container-content class so that
        // base and responsive child layout share the exact same selector.
        for (_, media_query, viewport_child) in &viewport_child_layouts {
            let viewport_child_styles = wp_get_child_layout_style_rules(
                &selector,
                &base_child_layout,
                &parent_layout,
                Some(viewport_child),
            );
            for rule in viewport_child_styles {
                child_layout_styles.push(rule.with_rules_group(Some(media_query.clone())));
            }
        }

        // Add to the style engine store to enqueue and render layout styles. Return styles
        // here just to check if any exist.
        let child_css = stylesheet_from_css_rules(
            ctx,
            &child_layout_styles,
            Some("block-supports"),
            Some(false),
        );
        if !child_css.is_empty() && child_css != "0" {
            outer_class_names.push(container_content_class);
        }
    }

    // Prep the processor for modifying the block output.
    let mut processor = TagProcessor::new(block_content);

    // Having no tags implies there are no tags onto which to add class names.
    if !processor.next_tag(()) {
        return block_content.to_string();
    }

    // A block may not support layout but still be affected by a parent block's layout.
    if !block_supports_layout && !outer_class_names.is_empty() {
        for class_name in &outer_class_names {
            processor.add_class(class_name);
        }
        return processor.get_updated_html();
    } else if !block_supports_layout {
        // Ensure layout classnames are not injected if there is no layout support.
        return block_content.to_string();
    }
    let bt = bt.expect("layout support implies a registered block type");

    let mut fallback_layout = supports_get(bt, &["layout", "default"]);
    if empty(&fallback_layout) {
        fallback_layout = supports_get(bt, &["__experimentalLayout", "default"]);
    }
    if fallback_layout.is_null() {
        fallback_layout = json!([]);
    }
    let mut used_layout = get(block, &["attrs", "layout"])
        .cloned()
        .unwrap_or(fallback_layout);

    let mut class_names: Vec<String> = Vec::new();
    let layout_definitions = rf_themejson::layout::layout_definitions();

    // Set the correct layout type for blocks using legacy content width.
    if get(&used_layout, &["inherit"]).is_some_and(truthy)
        || get(&used_layout, &["contentSize"]).is_some_and(truthy)
    {
        let mut m = to_map(&used_layout);
        m.insert("type".into(), json!("constrained"));
        used_layout = Value::Object(m);
    }

    let root_padding_aware_alignments =
        get(&global_settings, &["useRootPaddingAwareAlignments"]).is_some_and(truthy);
    if root_padding_aware_alignments
        && get(&used_layout, &["type"]).and_then(Value::as_str) == Some("constrained")
    {
        class_names.push("has-global-padding".into());
    }

    // The following section was added to reintroduce a small set of layout classnames that
    // were removed in the 5.9 release.
    if let Some(orientation) = get(block, &["attrs", "layout", "orientation"]).filter(|v| !empty(v))
    {
        class_names.push(format!("is-{}", sanitize_title(ctx, &to_s(orientation))));
    }
    if let Some(justify) = get(block, &["attrs", "layout", "justifyContent"]).filter(|v| !empty(v))
    {
        class_names.push(format!(
            "is-content-justification-{}",
            sanitize_title(ctx, &to_s(justify))
        ));
    }
    if get(block, &["attrs", "layout", "flexWrap"])
        .is_some_and(|v| !empty(v) && v.as_str() == Some("nowrap"))
    {
        class_names.push("is-nowrap".into());
    }

    // Get classname for layout type.
    let layout_type_key = match get(&used_layout, &["type"]) {
        Some(t) => to_s(t),
        None => "default".into(),
    };
    let layout_classname = get(layout_definitions, &[&layout_type_key, "className"])
        .cloned()
        .unwrap_or(json!(""));
    let layout_classname_s = match &layout_classname {
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    if !layout_classname_s.is_empty() && layout_classname_s != "0" {
        class_names.push(sanitize_title(ctx, &layout_classname_s));
    }

    // Only generate Layout styles if the theme has not opted-out. Attribute-based Layout
    // classnames are output in all cases.
    if !rf_themejson::theme_env::current_theme_supports(ctx, "disable-layout-styles") {
        let gap_value =
            wp_sanitize_block_gap_value(&get_or_null(&style_attr, &["spacing", "blockGap"]));
        let mut fallback_gap_value = supports_ref(bt, &["spacing", "blockGap", "__experimentalDefault"])
        .cloned()
        .unwrap_or(json!("0.5em"));
        let block_spacing = get_or_null(&style_attr, &["spacing"]);

        // If a block's block.json skips serialization for spacing or spacing.blockGap, don't
        // apply the user-defined value to the styles.
        let should_skip_gap_serialization =
            skip_serialization(Some(bt), "spacing", Some("blockGap"));

        let block_gap = get(&global_settings, &["spacing", "blockGap"]);
        let has_block_gap_support = block_gap.is_some();

        // Get default blockGap value from global styles for use in layouts like grid. Check
        // style variation first, then block-specific styles, then fall back to root styles.
        let block_name_s = block_name(block).unwrap_or("").to_string();
        let global_styles = {
            let st = ctx.st::<LayoutGlobalStyles>();
            let cached = st.borrow().0.clone();
            match cached {
                Some(g) => g,
                None => {
                    let g = std::rc::Rc::new(rf_themejson::wp_get_global_styles(ctx, &[], &GlobalContext::default()));
                    st.borrow_mut().0 = Some(g.clone());
                    g
                }
            }
        };

        // Check if the block has an active style variation with a blockGap value.
        let mut variation_block_gap_value: Option<Value> = None;
        let block_class_name = match get(block, &["attrs", "className"]) {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        if !block_class_name.is_empty()
            && block_class_name != "0"
            && block_class_name.contains("is-style-")
            && !block_name_s.is_empty()
            && block_name_s != "0"
        {
            let registered = registered_block_style_names(ctx, &block_name_s);
            if let Some(variation_name) = wp_get_block_style_variation_name_from_registered_style(
                &block_class_name,
                &registered,
            ) {
                variation_block_gap_value = get(
                    &global_styles,
                    &[
                        "blocks",
                        &block_name_s,
                        "variations",
                        &variation_name,
                        "spacing",
                        "blockGap",
                    ],
                )
                .cloned();
            }
        }
        let global_block_gap_value = variation_block_gap_value
            .or_else(|| {
                get(
                    &global_styles,
                    &["blocks", &block_name_s, "spacing", "blockGap"],
                )
                .cloned()
            })
            .or_else(|| get(&global_styles, &["spacing", "blockGap"]).cloned());
        if let Some(v) = global_block_gap_value {
            fallback_gap_value = v;
        }

        let mut container_class_hash_input: Vec<Value> = vec![
            used_layout.clone(),
            Value::Bool(has_block_gap_support),
            gap_value.clone(),
            Value::Bool(should_skip_gap_serialization),
            fallback_gap_value.clone(),
            block_spacing.clone(),
        ];
        for breakpoint in responsive_media_queries.keys() {
            let viewport_style = get_or_null(&style_attr, &[breakpoint]);
            if !is_array(&viewport_style) {
                continue;
            }
            let viewport_container_layout =
                wp_get_layout_container_values(&get_or_null(&viewport_style, &["layout"]));
            if !empty(&viewport_container_layout) {
                container_class_hash_input
                    .push(json!({"breakpoint": breakpoint, "layout": viewport_container_layout}));
            }
            if let Some(bg) = get(&viewport_style, &["spacing", "blockGap"]) {
                container_class_hash_input.push(
                    json!({"breakpoint": breakpoint, "blockGap": wp_sanitize_block_gap_value(bg)}),
                );
            }
        }

        // Generates a unique ID based on all the data required to obtain the corresponding
        // layout style, stable across pages.
        let container_class = wp_unique_id_from_values(
            &Value::Array(container_class_hash_input),
            &format!(
                "wp-container-{}-is-layout-",
                sanitize_title(ctx, &block_name_s)
            ),
        );

        let style = wp_get_layout_style(
            ctx,
            &format!(".{container_class}"),
            &used_layout,
            has_block_gap_support,
            &gap_value,
            should_skip_gap_serialization,
            &fallback_gap_value,
            &block_spacing,
            &LayoutStyleOptions::default(),
        );

        // Emit responsive container layout styles using the same $container_class selector as
        // the base layout so they target the inner block wrapper.
        for (breakpoint, media_query) in &responsive_media_queries {
            let viewport_style = get_or_null(&style_attr, &[breakpoint]);
            if !is_array(&viewport_style) {
                continue;
            }
            let viewport_container_layout =
                wp_get_layout_container_values(&get_or_null(&viewport_style, &["layout"]));
            let has_viewport_layout = !empty(&viewport_container_layout);
            let has_viewport_block_gap = isset(&viewport_style, &["spacing", "blockGap"]);
            if !has_viewport_layout && !has_viewport_block_gap {
                continue;
            }
            let viewport_gap_value = if has_viewport_block_gap {
                wp_sanitize_block_gap_value(&get_or_null(&viewport_style, &["spacing", "blockGap"]))
            } else {
                gap_value.clone()
            };
            let viewport_spacing = get_or_null(&viewport_style, &["spacing"]);
            let viewport_block_spacing = if is_array(&viewport_spacing) {
                let empty_arr = json!([]);
                array_replace(
                    if is_array(&block_spacing) {
                        &block_spacing
                    } else {
                        &empty_arr
                    },
                    &viewport_spacing,
                )
            } else {
                block_spacing.clone()
            };
            let viewport_styles = wp_get_layout_style(
                ctx,
                &format!(".{container_class}"),
                &used_layout,
                has_block_gap_support,
                &viewport_gap_value,
                should_skip_gap_serialization,
                &fallback_gap_value,
                &viewport_block_spacing,
                &LayoutStyleOptions {
                    rules_group: Some(media_query.clone()),
                    viewport_overrides: Some(viewport_container_layout),
                    has_block_gap_override: has_viewport_block_gap,
                },
            );
            if !viewport_styles.is_empty()
                && viewport_styles != "0"
                && !class_names.contains(&container_class)
            {
                class_names.push(container_class.clone());
            }
        }

        // Only add container class and enqueue block support styles if unique styles were
        // generated.
        if !style.is_empty() && style != "0" {
            class_names.push(container_class);
        }
    }

    // Add combined layout and block classname for global styles to hook onto.
    let block_name_s = block_name(block).unwrap_or("");
    let split_block_name: Vec<&str> = block_name_s.split('/').collect();
    let full_block_name = if split_block_name[0] == "core" {
        split_block_name.last().copied().unwrap_or("").to_string()
    } else {
        split_block_name.join("-")
    };
    class_names.push(format!("wp-block-{full_block_name}-{layout_classname_s}"));

    // Add classes to the outermost HTML tag if necessary.
    for outer_class_name in &outer_class_names {
        processor.add_class(outer_class_name);
    }

    let mut inner_block_wrapper_classes: Option<String> = None;
    let inner_content = get_or_null(block, &["innerContent"]);
    let first_chunk = get(&inner_content, &["0"]);
    if let Some(Value::String(first_chunk)) = first_chunk
        && values(&inner_content).len() > 1
    {
        let mut first_chunk_processor = TagProcessor::new(first_chunk.as_str());
        // Track open elements as tags are visited: elements still open at the end of the
        // chunk contain the inner blocks. The last unclosed element with a class attribute is
        // the best candidate for the inner-block wrapper.
        let mut tag_stack: Vec<Option<AttributeValue>> = Vec::new();
        while first_chunk_processor.next_tag(TagQuery::new().visit_closers()) {
            if first_chunk_processor.is_tag_closer() {
                tag_stack.pop();
            } else if !rf_html::elements::is_void(
                &first_chunk_processor.get_tag().unwrap_or_default(),
            ) {
                tag_stack.push(first_chunk_processor.get_attribute("class"));
            }
        }
        for class_attribute in tag_stack.iter().rev() {
            if let Some(AttributeValue::Str(s)) = class_attribute
                && !s.is_empty()
                && s != "0"
            {
                inner_block_wrapper_classes = Some(s.clone());
                break;
            }
        }
    }

    // If necessary, advance to what is likely to be an inner block wrapper tag.
    while let Some(wrapper_classes) = inner_block_wrapper_classes.as_deref() {
        if let Some(AttributeValue::Str(class_attribute)) = processor.get_attribute("class")
            && class_attribute.contains(wrapper_classes)
        {
            break;
        }
        if !processor.next_tag(()) {
            break;
        }
    }

    // Add the remaining class names.
    for class_name in &class_names {
        processor.add_class(class_name);
    }
    processor.get_updated_html()
}

/// `wp_add_parent_layout_to_parsed_block( $parsed_block, $source_block, $parent_block )` —
/// a `render_block_data` filter: `parentLayout` = the parent block's `layout` attribute.
pub fn wp_add_parent_layout_to_parsed_block(parsed_block: Value, parent_block: &Value) -> Value {
    if let Some(layout) = get(parent_block, &["parsed_block", "attrs", "layout"]) {
        let mut pb = parsed_block;
        if let Value::Object(m) = &mut pb {
            m.insert("parentLayout".into(), layout.clone());
        }
        return pb;
    }
    parsed_block
}

/// PCRE `\s` (no `/u`).
const WS: &str = r"[\t\n\x0B\x0C\r ]";

/// `wp_restore_group_inner_container( $block_content, $block )` — classic themes: restores
/// the `wp-block-group__inner-container` wrapper (and moves the layout classes onto it).
pub fn wp_restore_group_inner_container(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    let tag_name = get(block, &["attrs", "tagName"])
        .map(to_s)
        .unwrap_or_else(|| "div".into());
    let q = regex::escape(&tag_name);
    let has_inner = cached_regex(&format!(
        r#"^{WS}*<{q}(?-u:\b)[^>]*wp-block-group({WS}|")[^>]*>{WS}*<div(?-u:\b)[^>]*wp-block-group__inner-container({WS}|")[^>]*>"#
    ))
    .map(|re| re.is_match(block_content))
    .unwrap_or(false);
    let layout_type = get(block, &["attrs", "layout", "type"]).and_then(Value::as_str);
    if rf_themejson::theme_env::wp_theme_has_theme_json(ctx)
        || has_inner
        || matches!(layout_type, Some("flex") | Some("grid"))
    {
        return block_content.to_string();
    }

    // This filter runs after the layout classnames have been added to the block, so they
    // have to be removed from the outer wrapper and then added to the inner.
    let mut layout_classes: Vec<String> = Vec::new();
    let mut processor = TagProcessor::new(block_content);
    if processor.next_tag(TagQuery::new().class_name("wp-block-group")) {
        for class_name in processor.class_list() {
            if class_name.contains("is-layout-") {
                processor.remove_class(&class_name);
                layout_classes.push(class_name);
            }
        }
    }
    let content_without_layout_classes = processor.get_updated_html();
    let replace_re = cached_regex(&format!(
        r"(?ms)(^{WS}*<{q}(?-u:\b)[^>]*wp-block-group[^>]*>)(.*)(</{q}>{WS}*$)"
    ));
    let mut updated_content = match replace_re {
        Some(re) => re
            .replace(&content_without_layout_classes, |caps: &regex::Captures| {
                format!(
                    "{}<div class=\"wp-block-group__inner-container\">{}</div>{}",
                    &caps[1], &caps[2], &caps[3]
                )
            })
            .into_owned(),
        None => content_without_layout_classes,
    };

    // Add layout classes to inner wrapper.
    if !layout_classes.is_empty() {
        let mut processor = TagProcessor::new(updated_content.as_str());
        if processor.next_tag(TagQuery::new().class_name("wp-block-group__inner-container")) {
            for class_name in &layout_classes {
                processor.add_class(class_name);
            }
        }
        updated_content = processor.get_updated_html();
    }
    updated_content
}

/// `wp_restore_image_outer_container( $block_content, $block )` — classic themes: wraps
/// left/center/right aligned images in the legacy `div.wp-block-image`.
pub fn wp_restore_image_outer_container(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    if rf_themejson::theme_env::wp_theme_has_theme_json(ctx) {
        return block_content.to_string();
    }
    let mut figure_processor = TagProcessor::new(block_content);
    if !figure_processor.next_tag("FIGURE")
        || figure_processor.has_class("wp-block-image") != Some(true)
        || !(figure_processor.has_class("alignleft") == Some(true)
            || figure_processor.has_class("aligncenter") == Some(true)
            || figure_processor.has_class("alignright") == Some(true))
    {
        return block_content.to_string();
    }

    // Wrap the existing figure in a new DIV element, transferring the layout and the
    // additional CSS class names from the original figure upward to the wrapper.
    let mut wrapper_processor = TagProcessor::new("<div>");
    wrapper_processor.next_token();
    let class = match get(block, &["attrs", "className"]) {
        Some(Value::String(c)) => format!("wp-block-image {c}"),
        _ => "wp-block-image".into(),
    };
    wrapper_processor.set_attribute("class", class);

    // And remove them from the existing content; it has been transferred upward.
    figure_processor.remove_class("wp-block-image");
    for class_name in wrapper_processor.class_list() {
        figure_processor.remove_class(&class_name);
    }
    format!(
        "{}{}</div>",
        wrapper_processor.get_updated_html(),
        figure_processor.get_updated_html()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_values() {
        let l = json!({"type": "flex", "selfStretch": "fill", "columnSpan": 2});
        assert_eq!(
            wp_get_layout_child_values(&l),
            json!({"selfStretch": "fill", "columnSpan": 2})
        );
        assert_eq!(wp_get_layout_container_values(&l), json!({"type": "flex"}));
        assert_eq!(wp_get_layout_child_values(&json!("x")), json!([]));
    }

    #[test]
    fn gap_sanitize() {
        assert_eq!(wp_sanitize_block_gap_value(&json!("1em")), json!("1em"));
        assert_eq!(wp_sanitize_block_gap_value(&json!("1em}")), Value::Null);
        assert_eq!(
            wp_sanitize_block_gap_value(&json!({"top": "a(b", "left": "2px", "x": [1]})),
            json!({"top": null, "left": "2px", "x": null})
        );
    }

    #[test]
    fn variation_name() {
        let names = vec!["rounded".to_string(), "default".to_string()];
        assert_eq!(
            wp_get_block_style_variation_name_from_registered_style(
                "a is-style-default is-style-rounded",
                &names
            ),
            Some("rounded".into())
        );
        assert_eq!(
            wp_get_block_style_variation_name_from_registered_style("is-style-other", &names),
            None
        );
    }
}
