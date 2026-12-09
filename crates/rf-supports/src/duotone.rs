//! `WP_Duotone` (wp-includes/class-wp-duotone.php) and wp-includes/block-supports/duotone.php:
//! duotone presets and custom duotone filters on blocks (`filter.duotone` support), the SVG
//! filter definitions printed in the footer, the block CSS stored in the `block-supports`
//! context, the preset CSS custom properties added to `global-styles`, block editor
//! settings, and the `__experimentalDuotone` → `filter.duotone` metadata migration.
//!
//! The colour parser (`colord_*`) and the SVG filter markup live in rf-themejson
//! ([`rf_themejson::duotone`]) and are reused here. PHP's static properties are per-request
//! state ([`DuotoneState`]).

use crate::util::*;
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_blocks::block_type::BlockType;
use rf_core::{Ctx, Map, Value, json};
use rf_themejson::GlobalContext;
use rf_themejson::theme_json::ThemeJson;

pub use rf_blocks::core_supports::register_duotone_support;
pub use rf_themejson::duotone::{Rgba, colord_parse};

/// `WP_Duotone`'s static properties for the current request.
#[derive(Debug, Default, Clone)]
pub struct DuotoneState {
    /// `$global_styles_block_names` (block name → preset slug).
    pub global_styles_block_names: Option<IndexMap<String, String>>,
    /// `$global_styles_presets` (filter id → preset).
    pub global_styles_presets: Option<IndexMap<String, Value>>,
    /// `$used_global_styles_presets`.
    pub used_global_styles_presets: IndexMap<String, Value>,
    /// `$used_svg_filter_data`.
    pub used_svg_filter_data: IndexMap<String, Value>,
    /// `$block_css_declarations`.
    pub block_css_declarations: Vec<Rule>,
}

fn state(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<DuotoneState>> {
    ctx.st::<DuotoneState>()
}

static SLUG_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"var:preset\|duotone\|(\S+)|var\(--wp--preset--duotone--(\S+)\)")
        .expect("valid regex")
});

/// `WP_Duotone::get_slug_from_attribute( $duotone_attr )` — the slug of
/// `var:preset|duotone|slug` or `var(--wp--preset--duotone--slug)`.
pub fn get_slug_from_attribute(duotone_attr: &Value) -> String {
    let Value::String(s) = duotone_attr else {
        return String::new();
    };
    let Some(caps) = SLUG_RE.captures(s) else {
        return String::new();
    };
    let m = caps
        .get(1)
        .or_else(|| caps.get(2))
        .map(|m| m.as_str())
        .unwrap_or("");
    if m.is_empty() || m == "0" {
        String::new()
    } else {
        m.to_string()
    }
}

/// `WP_Duotone::is_preset( $duotone_attr )`.
pub fn is_preset(ctx: &Ctx, duotone_attr: &Value) -> bool {
    if !duotone_attr.is_string() {
        return false;
    }
    let slug = get_slug_from_attribute(duotone_attr);
    let filter_id = get_filter_id(&slug);
    get_all_global_styles_presets(ctx).contains_key(&filter_id)
}

/// `WP_Duotone::get_css_custom_property_name( $slug )`.
pub fn get_css_custom_property_name(slug: &str) -> String {
    format!("--wp--preset--duotone--{slug}")
}

/// `WP_Duotone::get_filter_id( $slug )`.
pub fn get_filter_id(slug: &str) -> String {
    format!("wp-duotone-{slug}")
}

/// `WP_Duotone::get_css_var( $slug )`.
pub fn get_css_var(slug: &str) -> String {
    format!("var({})", get_css_custom_property_name(slug))
}

/// `WP_Duotone::get_filter_url( $filter_id )`.
pub fn get_filter_url(filter_id: &str) -> String {
    format!("url(#{filter_id})")
}

/// `WP_Duotone::get_filter_svg( $filter_id, $colors )` (minified unless `SCRIPT_DEBUG`).
pub fn get_filter_svg(ctx: &Ctx, filter_id: &str, colors: &Value) -> String {
    rf_themejson::duotone::get_filter_svg(filter_id, colors, script_debug(ctx))
}

/// `WP_Duotone::get_filter_id_from_preset( $preset )` (deprecated in 6.3.0).
pub fn get_filter_id_from_preset(preset: &Value) -> String {
    match get(preset, &["slug"]) {
        Some(slug) => get_filter_id(&to_s(slug)),
        None => String::new(),
    }
}

/// `WP_Duotone::get_filter_svg_from_preset( $preset )` (deprecated in 6.3.0).
pub fn get_filter_svg_from_preset(ctx: &Ctx, preset: &Value) -> String {
    let filter_id = get_filter_id_from_preset(preset);
    get_filter_svg(ctx, &filter_id, &get_or_null(preset, &["colors"]))
}

/// `WP_Duotone::get_filter_css_property_value_from_preset( $preset )` (deprecated in 6.3.0).
pub fn get_filter_css_property_value_from_preset(preset: &Value) -> String {
    if let Some(Value::String(c)) = get(preset, &["colors"]) {
        return c.clone();
    }
    format!("url(#{})", get_filter_id_from_preset(preset))
}

/// `WP_Duotone::get_svg_definitions( $sources )`.
pub fn get_svg_definitions(ctx: &Ctx, sources: &IndexMap<String, Value>) -> String {
    let mut svgs = String::new();
    for (filter_id, filter_data) in sources {
        svgs.push_str(&get_filter_svg(
            ctx,
            filter_id,
            &get_or_null(filter_data, &["colors"]),
        ));
    }
    svgs
}

/// `WP_Duotone::get_global_styles_presets( $sources )` — the `:root{--wp--preset--duotone--*}`
/// rule.
pub fn get_global_styles_presets(sources: &IndexMap<String, Value>) -> String {
    let mut css = format!(
        "{}{{",
        rf_themejson::theme_json::consts::ROOT_CSS_PROPERTIES_SELECTOR
    );
    for (filter_id, filter_data) in sources {
        let slug = get(filter_data, &["slug"]).map(to_s).unwrap_or_default();
        let colors = get_or_null(filter_data, &["colors"]);
        let css_property_name = get_css_custom_property_name(&slug);
        let declaration_value = match &colors {
            Value::String(s) => s.clone(),
            _ => get_filter_url(filter_id),
        };
        css.push_str(&format!("{css_property_name}:{declaration_value};"));
    }
    css.push('}');
    css
}

/// `WP_Duotone::enqueue_block_css( $filter_id, $duotone_selector, $filter_value )`.
fn enqueue_block_css(ctx: &Ctx, filter_id: &str, duotone_selector: &str, filter_value: &str) {
    let selectors_scoped: Vec<String> = duotone_selector
        .split(',')
        .map(|part| format!(".{filter_id}{}", php_trim(part)))
        .collect();
    let selector = selectors_scoped.join(", ");
    state(ctx)
        .borrow_mut()
        .block_css_declarations
        .push(Rule::new(selector, vec![("filter", json!(filter_value))]));
}

/// `WP_Duotone::enqueue_custom_filter( $filter_id, $duotone_selector, $filter_value, $filter_data )`.
fn enqueue_custom_filter(
    ctx: &Ctx,
    filter_id: &str,
    duotone_selector: &str,
    filter_value: &str,
    filter_data: Value,
) {
    state(ctx)
        .borrow_mut()
        .used_svg_filter_data
        .insert(filter_id.to_string(), filter_data);
    enqueue_block_css(ctx, filter_id, duotone_selector, filter_value);
}

/// `WP_Duotone::enqueue_global_styles_preset( $filter_id, $duotone_selector, $filter_value )`.
fn enqueue_global_styles_preset(
    ctx: &Ctx,
    filter_id: &str,
    duotone_selector: &str,
    filter_value: &str,
) {
    let global_styles_presets = get_all_global_styles_presets(ctx);
    let Some(preset) = global_styles_presets.get(filter_id).cloned() else {
        tracing::debug!(
            "_doing_it_wrong: WP_Duotone::enqueue_global_styles_preset: The duotone id \"{filter_id}\" is not registered in theme.json settings"
        );
        return;
    };
    state(ctx)
        .borrow_mut()
        .used_global_styles_presets
        .insert(filter_id.to_string(), preset.clone());
    enqueue_custom_filter(ctx, filter_id, duotone_selector, filter_value, preset);
}

/// `WP_Duotone::get_selector( $block_type )` — the CSS selector duotone filters apply to.
pub fn get_selector(block_type: Option<&BlockType>) -> Option<String> {
    let bt = block_type?;
    if !has_support(Some(bt), &["filter", "duotone"], false) {
        return None;
    }
    // Backwards compatibility with __experimentalDuotone.
    let experimental_duotone = supports_get(bt, &["color", "__experimentalDuotone"]);
    if truthy(&experimental_duotone) {
        let root_selector = wp_get_block_css_selector(bt, "root", false).unwrap_or_default();
        return Some(match &experimental_duotone {
            Value::String(s) => ThemeJson::scope_selector(&root_selector, s),
            _ => root_selector,
        });
    }
    // Regular filter.duotone support uses filter.duotone selectors with fallbacks.
    wp_get_block_css_selector(bt, "filter.duotone", true)
}

/// `WP_Duotone::get_all_global_styles_presets()` — duotone presets of every origin keyed by
/// filter id.
pub fn get_all_global_styles_presets(ctx: &Ctx) -> IndexMap<String, Value> {
    if let Some(p) = state(ctx).borrow().global_styles_presets.clone() {
        return p;
    }
    let tree = rf_themejson::wp_get_global_settings_rc(ctx, &GlobalContext::default());
    let presets_by_origin = get_or_null(&tree, &["color", "duotone"]);
    let mut out = IndexMap::new();
    for presets in values(&presets_by_origin) {
        for preset in values(presets) {
            let slug = get(preset, &["slug"]).map(to_s).unwrap_or_default();
            out.insert(get_filter_id(&wp_to_kebab_case(&slug)), preset.clone());
        }
    }
    state(ctx).borrow_mut().global_styles_presets = Some(out.clone());
    out
}

/// `WP_Duotone::get_all_global_style_block_names()` — blocks whose global styles set a
/// duotone preset (block name → slug).
pub fn get_all_global_style_block_names(ctx: &Ctx) -> IndexMap<String, String> {
    if let Some(n) = state(ctx).borrow().global_styles_block_names.clone() {
        return n;
    }
    let tree = rf_themejson::resolver::get_merged_data(ctx, "custom");
    let block_nodes = tree.get_styles_block_nodes(ctx);
    let theme_json = tree.get_raw_data();
    let mut out = IndexMap::new();
    for block_node in &block_nodes {
        // This block definition doesn't include any duotone settings. Skip it.
        if empty_opt(get(block_node, &["duotone"])) {
            continue;
        }
        let mut path: Vec<String> = values(&get_or_null(block_node, &["path"]))
            .into_iter()
            .map(to_s)
            .collect();
        path.push("filter".into());
        path.push("duotone".into());
        let path_refs: Vec<&str> = path.iter().map(String::as_str).collect();
        let Some(duotone_attr) = get(theme_json, &path_refs).filter(|v| !empty(v)) else {
            continue;
        };
        // Only process if it's a string (preset reference), not an array (custom colors).
        let Value::String(attr) = duotone_attr else {
            continue;
        };
        let slug = get_slug_from_attribute(duotone_attr);
        if !slug.is_empty() && &slug != attr {
            out.insert(
                get(block_node, &["name"]).map(to_s).unwrap_or_default(),
                slug,
            );
        }
    }
    state(ctx).borrow_mut().global_styles_block_names = Some(out.clone());
    out
}

/// `WP_Duotone::render_duotone_support( $block_content, $block, $wp_block )` — a
/// `render_block` filter adding the `wp-duotone-*` class and enqueuing the filter.
pub fn render_duotone_support(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    let Some(name) = block_name(block).filter(|n| !n.is_empty() && *n != "0") else {
        return block_content.to_string();
    };
    let block_type = get_block_type(ctx, Some(name));
    let Some(duotone_selector) =
        get_selector(block_type.as_deref()).filter(|s| !s.is_empty() && s != "0")
    else {
        return block_content.to_string();
    };
    let global_styles_block_names = get_all_global_style_block_names(ctx);

    // The block should have a duotone attribute or have duotone defined in its theme.json to
    // be processed.
    let duotone_attr = get(block, &["attrs", "style", "color", "duotone"]).cloned();
    let has_global_styles_duotone = global_styles_block_names.contains_key(name);
    if duotone_attr.is_none() && !has_global_styles_duotone {
        return block_content.to_string();
    }

    // Generate the pieces needed for rendering a duotone to the page.
    let mut filter_id = String::new();
    if let Some(duotone_attr) = duotone_attr {
        let preset = duotone_attr.is_string() && is_preset(ctx, &duotone_attr);
        let is_css = duotone_attr.is_string() && !preset;
        let is_custom = is_array(&duotone_attr);
        if preset {
            let slug = get_slug_from_attribute(&duotone_attr);
            filter_id = get_filter_id(&slug);
            let filter_value = get_css_var(&slug);
            // CSS custom property, SVG filter, and block CSS.
            enqueue_global_styles_preset(ctx, &filter_id, &duotone_selector, &filter_value);
        } else if is_css {
            let attr = to_s(&duotone_attr);
            let slug = wp_unique_id(ctx, &sanitize_key(ctx, &format!("{attr}-")));
            filter_id = get_filter_id(&slug);
            // Just block CSS.
            enqueue_block_css(ctx, &filter_id, &duotone_selector, &attr);
        } else if is_custom {
            let joined: Vec<String> = values(&duotone_attr).into_iter().map(to_s).collect();
            let slug = wp_unique_id(ctx, &sanitize_key(ctx, &format!("{}-", joined.join("-"))));
            filter_id = get_filter_id(&slug);
            let filter_value = get_filter_url(&filter_id);
            let filter_data = json!({"slug": slug, "colors": duotone_attr});
            // SVG filter and block CSS.
            enqueue_custom_filter(
                ctx,
                &filter_id,
                &duotone_selector,
                &filter_value,
                filter_data,
            );
        }
    } else if has_global_styles_duotone {
        let slug = global_styles_block_names
            .get(name)
            .cloned()
            .unwrap_or_default();
        filter_id = get_filter_id(&slug);
        let filter_value = get_css_var(&slug);
        // CSS custom property, SVG filter, and block CSS.
        enqueue_global_styles_preset(ctx, &filter_id, &duotone_selector, &filter_value);
    }

    // Like the layout hook, this assumes the hook only applies to blocks with a single
    // wrapper.
    on_first_tag(block_content, |tags| {
        tags.add_class(&filter_id);
    })
}

/// `WP_Duotone::restore_image_outer_container( $block_content )` — classic themes: moves the
/// `wp-duotone-*` class from the figure to the legacy `div.wp-block-image` wrapper.
pub fn restore_image_outer_container(ctx: &Ctx, block_content: &str) -> String {
    if rf_themejson::theme_env::wp_theme_has_theme_json(ctx) {
        return block_content.to_string();
    }
    let mut tags = rf_html::TagProcessor::new(block_content);
    if !tags.next_tag(
        rf_html::TagQuery::new()
            .tag_name("div")
            .class_name("wp-block-image"),
    ) {
        return block_content.to_string();
    }
    tags.set_bookmark("wrapper-div");
    tags.next_tag(());
    for classname in tags.class_list() {
        if classname.starts_with("wp-duotone") {
            tags.remove_class(&classname);
            tags.seek("wrapper-div");
            tags.add_class(&classname);
            break;
        }
    }
    tags.get_updated_html()
}

/// `WP_Duotone::output_block_styles()` — `wp_enqueue_scripts` (priority 9): stores the block
/// duotone CSS in the `block-supports` context.
pub fn output_block_styles(ctx: &Ctx) {
    let rules = state(ctx).borrow().block_css_declarations.clone();
    if !rules.is_empty() {
        stylesheet_from_css_rules(ctx, &rules, Some("block-supports"), None);
    }
}

/// `WP_Duotone::output_global_styles()` — `wp_enqueue_scripts` (priority 11): the used
/// preset custom properties as an inline `global-styles` style.
pub fn output_global_styles(ctx: &Ctx) {
    let used = state(ctx).borrow().used_global_styles_presets.clone();
    if !used.is_empty() {
        rf_assets::styles::wp_add_inline_style(
            ctx,
            "global-styles",
            &get_global_styles_presets(&used),
        );
    }
}

/// `WP_Duotone::output_footer_assets()` — `wp_footer`: the SVG filters, plus (classic themes)
/// the `core-block-supports-duotone` style.
pub fn output_footer_assets(ctx: &Ctx) {
    let st = state(ctx).borrow().clone();
    if !st.used_svg_filter_data.is_empty() {
        rf_assets::output::echo(ctx, &get_svg_definitions(ctx, &st.used_svg_filter_data));
    }
    // In block themes, the CSS is added in the head via wp_add_inline_style in the
    // wp_enqueue_scripts action.
    if !rf_themejson::theme_env::wp_is_block_theme(ctx) {
        let style_tag_id = "core-block-supports-duotone";
        rf_assets::styles::wp_register_style(ctx, style_tag_id, "", &[], Value::Bool(false), "all");
        if !st.used_global_styles_presets.is_empty() {
            rf_assets::styles::wp_add_inline_style(
                ctx,
                style_tag_id,
                &get_global_styles_presets(&st.used_global_styles_presets),
            );
        }
        if !st.block_css_declarations.is_empty() {
            rf_assets::styles::wp_add_inline_style(
                ctx,
                style_tag_id,
                &stylesheet_from_css_rules(ctx, &st.block_css_declarations, None, None),
            );
        }
        rf_assets::styles::wp_enqueue_style_handle(ctx, style_tag_id);
    }
}

/// `WP_Duotone::add_editor_settings( $settings )` — `block_editor_settings_all`: all preset
/// SVG filters and custom properties as editor styles.
pub fn add_editor_settings(ctx: &Ctx, settings: Value) -> Value {
    let global_styles_presets = get_all_global_styles_presets(ctx);
    if global_styles_presets.is_empty() {
        return settings;
    }
    let mut settings = match settings {
        Value::Object(m) => m,
        Value::Array(a) if a.is_empty() => Map::new(),
        other => return other,
    };
    let mut styles: Vec<Value> = match settings.get("styles") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(m)) => m.values().cloned().collect(),
        _ => Vec::new(),
    };
    styles.push(json!({
        // For the editor we can add all of the presets by default.
        "assets": get_svg_definitions(ctx, &global_styles_presets),
        // The 'svgs' type is new in 6.3 and requires the corresponding JS changes in the
        // EditorStyles component to work.
        "__unstableType": "svgs",
        // These styles not generated by global styles, so this must be false or they will be
        // stripped out in wp_get_block_editor_settings.
        "isGlobalStyles": false,
    }));
    styles.push(json!({
        "css": get_global_styles_presets(&global_styles_presets),
        "__unstableType": "presets",
        "isGlobalStyles": false,
    }));
    settings.insert("styles".into(), Value::Array(styles));
    Value::Object(settings)
}

/// `WP_Duotone::migrate_experimental_duotone_support_flag( $settings, $metadata )` —
/// `block_type_metadata_settings`: `supports.color.__experimentalDuotone` →
/// `supports.filter.duotone`.
pub fn migrate_experimental_duotone_support_flag(settings: Value, metadata: &Value) -> Value {
    let duotone_support = get(metadata, &["supports", "color", "__experimentalDuotone"]);
    if !isset(&settings, &["supports", "filter", "duotone"])
        && let Some(d) = duotone_support
    {
        let mut settings = settings;
        array_set(
            &mut settings,
            &["supports", "filter", "duotone"],
            Value::Bool(truthy(d)),
        );
        return settings;
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_from_attribute() {
        assert_eq!(
            get_slug_from_attribute(&json!("var:preset|duotone|blue-orange")),
            "blue-orange"
        );
        assert_eq!(
            get_slug_from_attribute(&json!("var(--wp--preset--duotone--blue-orange)")),
            "blue-orange"
        );
        assert_eq!(get_slug_from_attribute(&json!("unset")), "");
        assert_eq!(get_slug_from_attribute(&json!(["#000", "#fff"])), "");
    }

    #[test]
    fn global_styles_presets_css() {
        let mut m = IndexMap::new();
        m.insert(
            "wp-duotone-a".to_string(),
            json!({"slug": "a", "colors": ["#000", "#fff"]}),
        );
        m.insert(
            "wp-duotone-b".to_string(),
            json!({"slug": "b", "colors": "unset"}),
        );
        assert_eq!(
            get_global_styles_presets(&m),
            ":root{--wp--preset--duotone--a:url(#wp-duotone-a);--wp--preset--duotone--b:unset;}"
        );
    }

    #[test]
    fn migrate_flag() {
        let s = migrate_experimental_duotone_support_flag(
            json!({"supports": {}}),
            &json!({"supports": {"color": {"__experimentalDuotone": "img"}}}),
        );
        assert_eq!(s, json!({"supports": {"filter": {"duotone": true}}}));
        let s = migrate_experimental_duotone_support_flag(
            json!({"supports": {"filter": {"duotone": false}}}),
            &json!({"supports": {"color": {"__experimentalDuotone": "img"}}}),
        );
        assert_eq!(s, json!({"supports": {"filter": {"duotone": false}}}));
    }
}
