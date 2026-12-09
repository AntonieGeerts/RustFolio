//! Fluid typography — the public helpers from `wp-includes/block-supports/typography.php`
//! (`wp_get_typography_value_and_unit`, `wp_get_computed_fluid_typography_value`,
//! `wp_get_typography_font_size_value`). The block-supports code reuses these.

use crate::arr::{aget, is_arr, is_numeric, isset, php_empty, php_round, to_str};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::{Ctx, Map, Value};

/// A parsed CSS length (`array( 'value' => float, 'unit' => string )`).
#[derive(Debug, Clone, PartialEq)]
pub struct ValueAndUnit {
    pub value: f64,
    pub unit: String,
}

impl ValueAndUnit {
    /// `implode( '', $value_and_unit )`.
    pub fn to_css(&self) -> String {
        format!(
            "{}{}",
            crate::arr::php_float_to_string(self.value),
            self.unit
        )
    }
}

/// Options for [`wp_get_typography_value_and_unit`].
#[derive(Debug, Clone)]
pub struct ValueAndUnitOptions {
    pub coerce_to: String,
    pub root_size_value: f64,
    pub acceptable_units: Vec<String>,
}

impl Default for ValueAndUnitOptions {
    fn default() -> Self {
        ValueAndUnitOptions {
            coerce_to: String::new(),
            root_size_value: 16.0,
            acceptable_units: vec!["rem".into(), "px".into(), "em".into()],
        }
    }
}

impl ValueAndUnitOptions {
    /// Options with only `coerce_to` set.
    pub fn coerce(unit: &str) -> Self {
        ValueAndUnitOptions {
            coerce_to: unit.to_string(),
            ..Default::default()
        }
    }
}

static SIZE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]*\.?[0-9]+)([a-zA-Z]+|%)\n?$").unwrap());

/// `wp_get_typography_value_and_unit( $raw_value, $options )`.
pub fn wp_get_typography_value_and_unit(
    raw_value: &Value,
    options: &ValueAndUnitOptions,
) -> Option<ValueAndUnit> {
    if !matches!(raw_value, Value::String(_) | Value::Number(_)) {
        return None;
    }
    if php_empty(raw_value) {
        return None;
    }
    let mut raw = to_str(raw_value);
    if is_numeric(raw_value) {
        raw.push_str("px");
    }
    let caps = SIZE_RE.captures(&raw)?;
    let mut value: f64 = caps[1].parse().unwrap_or(0.0);
    let mut unit = caps[2].to_string();
    if !options.acceptable_units.contains(&unit) {
        return None;
    }
    if options.coerce_to == "px" && (unit == "em" || unit == "rem") {
        value *= options.root_size_value;
        unit = options.coerce_to.clone();
    }
    if unit == "px" && (options.coerce_to == "em" || options.coerce_to == "rem") {
        value /= options.root_size_value;
        unit = options.coerce_to.clone();
    }
    if (options.coerce_to == "em" || options.coerce_to == "rem") && (unit == "em" || unit == "rem")
    {
        unit = options.coerce_to.clone();
    }
    Some(ValueAndUnit {
        value: php_round(value, 3),
        unit,
    })
}

/// Arguments for [`wp_get_computed_fluid_typography_value`].
#[derive(Debug, Clone, Default)]
pub struct FluidTypographyArgs {
    pub maximum_viewport_width: Option<Value>,
    pub minimum_viewport_width: Option<Value>,
    pub maximum_font_size: Option<Value>,
    pub minimum_font_size: Option<Value>,
    pub scale_factor: Option<f64>,
}

/// `wp_get_computed_fluid_typography_value( $args )`.
pub fn wp_get_computed_fluid_typography_value(args: &FluidTypographyArgs) -> Option<String> {
    let null = Value::Null;
    let max_vw_raw = args.maximum_viewport_width.as_ref().unwrap_or(&null);
    let min_vw_raw = args.minimum_viewport_width.as_ref().unwrap_or(&null);
    let max_fs_raw = args.maximum_font_size.as_ref().unwrap_or(&null);
    let min_fs_raw = args.minimum_font_size.as_ref().unwrap_or(&null);
    let scale_factor = args.scale_factor.unwrap_or(0.0);

    let minimum_font_size = wp_get_typography_value_and_unit(min_fs_raw, &Default::default());
    let font_size_unit = minimum_font_size
        .as_ref()
        .map(|m| m.unit.clone())
        .unwrap_or_else(|| "rem".into());
    let maximum_font_size =
        wp_get_typography_value_and_unit(max_fs_raw, &ValueAndUnitOptions::coerce(&font_size_unit));
    let (Some(maximum_font_size), Some(minimum_font_size)) = (maximum_font_size, minimum_font_size)
    else {
        return None;
    };
    let minimum_font_size_rem =
        wp_get_typography_value_and_unit(min_fs_raw, &ValueAndUnitOptions::coerce("rem"))?;
    let maximum_viewport_width =
        wp_get_typography_value_and_unit(max_vw_raw, &ValueAndUnitOptions::coerce(&font_size_unit));
    let minimum_viewport_width =
        wp_get_typography_value_and_unit(min_vw_raw, &ValueAndUnitOptions::coerce(&font_size_unit));
    let (Some(minimum_viewport_width), Some(maximum_viewport_width)) =
        (minimum_viewport_width, maximum_viewport_width)
    else {
        return None;
    };
    let denominator = maximum_viewport_width.value - minimum_viewport_width.value;
    if denominator == 0.0 {
        return None;
    }
    let view_port_width_offset = format!(
        "{}{}",
        crate::arr::php_float_to_string(php_round(minimum_viewport_width.value / 100.0, 3)),
        font_size_unit
    );
    let linear_factor = 100.0 * ((maximum_font_size.value - minimum_font_size.value) / denominator);
    let mut linear_factor_scaled = php_round(linear_factor * scale_factor, 3);
    if linear_factor_scaled == 0.0 {
        linear_factor_scaled = 1.0;
    }
    let fluid_target_font_size = format!(
        "{} + ((1vw - {view_port_width_offset}) * {})",
        minimum_font_size_rem.to_css(),
        crate::arr::php_float_to_string(linear_factor_scaled)
    );
    Some(format!(
        "clamp({}, {fluid_target_font_size}, {})",
        to_str(min_fs_raw),
        to_str(max_fs_raw)
    ))
}

/// `wp_get_typography_font_size_value( $preset, $settings )`.
///
/// `settings` are theme.json settings overriding the global settings (top-level merge, like
/// `wp_parse_args()`); the global settings are only fetched when needed.
pub fn wp_get_typography_font_size_value(ctx: &Ctx, preset: &Value, settings: &Value) -> Value {
    let Some(size) = aget(preset, "size").filter(|v| !v.is_null()) else {
        return Value::Null;
    };
    let fluid_font_size_settings = aget(preset, "fluid").cloned().unwrap_or(Value::Null);
    if fluid_font_size_settings == Value::Bool(false) || php_empty(size) {
        return size.clone();
    }
    // Deprecated boolean settings.
    let bool_settings;
    let settings = match settings {
        Value::Bool(b) => {
            bool_settings = rf_core::json!({"typography": {"fluid": b}});
            &bool_settings
        }
        other => other,
    };
    // Fallback to global settings as default (wp_parse_args: settings override globals).
    // Only `typography` and `layout` are read below, so only those two keys are merged
    // (the global tree is borrowed, not copied).
    let global = crate::global_styles::wp_get_global_settings_rc(ctx, &Default::default());
    let mut merged = Map::new();
    let own = crate::arr::entries(settings);
    for key in ["typography", "layout"] {
        let v = match own.iter().find(|(k, _)| k == key) {
            Some((_, v)) => Some(*v),
            None => match &*global {
                Value::Object(g) => g.get(key),
                _ => None,
            },
        };
        if let Some(v) = v {
            merged.insert(key.to_string(), v.clone());
        }
    }
    let merged = Value::Object(merged);
    font_size_value_with_settings(preset, size, &fluid_font_size_settings, &merged)
}

/// The settings-dependent part of `wp_get_typography_font_size_value()` with the settings
/// already merged with the global settings.
pub fn font_size_value_with_settings(
    preset: &Value,
    size: &Value,
    fluid_font_size_settings: &Value,
    settings: &Value,
) -> Value {
    let _ = preset;
    let empty = Value::Array(vec![]);
    let typography_settings = aget(settings, "typography").unwrap_or(&empty);
    let typography_fluid = aget(typography_settings, "fluid");
    if typography_fluid.is_none_or(php_empty) && php_empty(fluid_font_size_settings) {
        return size.clone();
    }
    let fluid_settings = typography_fluid
        .filter(|v| is_arr(v))
        .cloned()
        .unwrap_or(Value::Array(vec![]));
    let layout_settings = aget(settings, "layout")
        .cloned()
        .unwrap_or(Value::Array(vec![]));

    let default_maximum_viewport_width = "1600px";
    let default_minimum_viewport_width = "320px";
    let default_minimum_font_size_factor_max = 0.75;
    let default_minimum_font_size_factor_min = 0.25;
    let default_scale_factor = 1.0;
    let default_minimum_font_size_limit = "14px";

    let minimum_viewport_width = aget(&fluid_settings, "minViewportWidth")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or_else(|| Value::String(default_minimum_viewport_width.into()));
    let wide = aget(&layout_settings, "wideSize").filter(|v| !v.is_null());
    let mut maximum_viewport_width = match wide {
        Some(w) if wp_get_typography_value_and_unit(w, &Default::default()).is_some() => w.clone(),
        _ => Value::String(default_maximum_viewport_width.into()),
    };
    if let Some(m) = aget(&fluid_settings, "maxViewportWidth").filter(|v| !v.is_null()) {
        maximum_viewport_width = m.clone();
    }
    let min_fs_setting = aget(&fluid_settings, "minFontSize").filter(|v| !v.is_null());
    let has_min_font_size = min_fs_setting
        .is_some_and(|m| wp_get_typography_value_and_unit(m, &Default::default()).is_some());
    let minimum_font_size_limit_raw = if has_min_font_size {
        min_fs_setting.cloned().unwrap()
    } else {
        Value::String(default_minimum_font_size_limit.into())
    };

    let mut minimum_font_size_raw = aget(fluid_font_size_settings, "min")
        .filter(|v| !v.is_null())
        .cloned();
    let mut maximum_font_size_raw = aget(fluid_font_size_settings, "max")
        .filter(|v| !v.is_null())
        .cloned();

    let Some(preferred_size) = wp_get_typography_value_and_unit(size, &Default::default()) else {
        return size.clone();
    };
    if preferred_size.unit.is_empty() {
        return size.clone();
    }
    let minimum_font_size_limit = wp_get_typography_value_and_unit(
        &minimum_font_size_limit_raw,
        &ValueAndUnitOptions::coerce(&preferred_size.unit),
    );

    let truthy = |v: &Option<Value>| v.as_ref().is_some_and(|x| !php_empty(x));
    if let Some(limit) = &minimum_font_size_limit
        && !truthy(&minimum_font_size_raw)
        && !truthy(&maximum_font_size_raw)
        && preferred_size.value <= limit.value
    {
        return size.clone();
    }
    if !truthy(&maximum_font_size_raw) {
        maximum_font_size_raw = Some(Value::String(preferred_size.to_css()));
    }
    if !truthy(&minimum_font_size_raw) {
        let preferred_font_size_in_px = if preferred_size.unit == "px" {
            preferred_size.value
        } else {
            preferred_size.value * 16.0
        };
        let factor = (1.0 - 0.075 * preferred_font_size_in_px.log2()).clamp(
            default_minimum_font_size_factor_min,
            default_minimum_font_size_factor_max,
        );
        let calculated_minimum_font_size = php_round(preferred_size.value * factor, 3);
        match &minimum_font_size_limit {
            Some(limit) if calculated_minimum_font_size <= limit.value => {
                minimum_font_size_raw = Some(Value::String(limit.to_css()));
            }
            _ => {
                minimum_font_size_raw = Some(Value::String(format!(
                    "{}{}",
                    crate::arr::php_float_to_string(calculated_minimum_font_size),
                    preferred_size.unit
                )));
            }
        }
    }
    let fluid = wp_get_computed_fluid_typography_value(&FluidTypographyArgs {
        minimum_viewport_width: Some(minimum_viewport_width),
        maximum_viewport_width: Some(maximum_viewport_width),
        minimum_font_size: minimum_font_size_raw,
        maximum_font_size: maximum_font_size_raw,
        scale_factor: Some(default_scale_factor),
    });
    match fluid {
        Some(f) if !f.is_empty() => Value::String(f),
        _ => size.clone(),
    }
}

/// Whether `$preset['size']` is set (helper for callers).
pub fn preset_has_size(preset: &Value) -> bool {
    isset(aget(preset, "size"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::json;

    #[test]
    fn value_and_unit() {
        let r =
            wp_get_typography_value_and_unit(&json!("1.2em"), &ValueAndUnitOptions::coerce("px"))
                .unwrap();
        assert_eq!(
            r,
            ValueAndUnit {
                value: 19.2,
                unit: "px".into()
            }
        );
        assert!(wp_get_typography_value_and_unit(&json!("1vw"), &Default::default()).is_none());
        assert_eq!(
            wp_get_typography_value_and_unit(&json!(12), &Default::default())
                .unwrap()
                .unit,
            "px"
        );
    }

    #[test]
    fn fluid_values_match_php() {
        let s = json!({"typography": {"fluid": true}, "layout": {"wideSize": "1340px"}});
        let f = |p: Value| {
            font_size_value_with_settings(
                &p,
                p.get("size").unwrap(),
                p.get("fluid").unwrap_or(&Value::Null),
                &s,
            )
        };
        assert_eq!(
            f(json!({"size":"1.5rem"})),
            json!("clamp(0.984rem, 0.984rem + ((1vw - 0.2rem) * 0.809), 1.5rem)")
        );
        assert_eq!(
            f(json!({"size":"32px"})),
            json!("clamp(20px, 1.25rem + ((1vw - 3.2px) * 1.176), 32px)")
        );
        assert_eq!(
            f(json!({"size":"13px","fluid":{"min":"10px"}})),
            json!("clamp(10px, 0.625rem + ((1vw - 3.2px) * 0.294), 13px)")
        );
    }
}
