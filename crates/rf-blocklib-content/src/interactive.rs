//! Interactivity-API blocks: blocks/accordion.php, accordion-item.php, tabs.php,
//! tab-list.php and tab-panel.php.

use crate::util::__;
use rf_blocks::Block;
use rf_blocks::php_json::php_empty;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Value, json};
use rf_html::TagProcessor;
use rf_html::interactivity::{
    wp_interactivity_get_context, wp_interactivity_state, wp_interactivity_state_derived,
};
use rf_html::types::TagQuery;
use std::collections::HashMap;

fn class_query(class: &str) -> TagQuery {
    let mut q = TagQuery::new();
    q.class_name = Some(class.to_string());
    q
}

fn attr_true(attributes: &Value, key: &str) -> bool {
    attributes.get(key).is_some_and(truthy)
}

/// `render_block_core_accordion( $attributes, $content )`.
pub fn render_block_core_accordion(
    _ctx: &Ctx,
    attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    if content.is_empty() || content == "0" {
        return content.to_string();
    }
    let mut p = TagProcessor::new(content);
    let autoclose = if attr_true(attributes, "autoclose") {
        "true"
    } else {
        "false"
    };
    if p.next_tag(class_query("wp-block-accordion")) {
        p.set_attribute("data-wp-interactive", "core/accordion");
        p.set_attribute(
            "data-wp-context",
            format!("{{ \"autoclose\": {autoclose}, \"accordionItems\": [] }}"),
        );
        return p.get_updated_html();
    }
    content.to_string()
}

/// `block_core_accordion_item_render( $attributes, $content )`.
pub fn block_core_accordion_item_render(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    if content.is_empty() {
        return String::new();
    }
    let mut content = content.to_string();
    let mut p = TagProcessor::new(content.clone());
    let unique_id = rf_core::util::wp_unique_id(ctx, "accordion-item-");
    wp_interactivity_state_derived(ctx, "core/accordion", "isOpen", |ctx| {
        let context = wp_interactivity_get_context(ctx, None);
        context.get("openByDefault").cloned().unwrap_or(Value::Null)
    });
    let open_by_default = attr_true(attributes, "openByDefault");
    if p.next_tag(class_query("wp-block-accordion-item")) {
        let obd = if open_by_default { "true" } else { "false" };
        p.set_attribute(
            "data-wp-context",
            format!("{{ \"id\": \"{unique_id}\", \"openByDefault\": {obd} }}"),
        );
        p.set_attribute("data-wp-class--is-open", "state.isOpen");
        p.set_attribute("data-wp-init", "callbacks.initAccordionItems");
        p.set_attribute("data-wp-on-window--hashchange", "callbacks.hashChange");
        if p.next_tag(class_query("wp-block-accordion-heading__toggle")) {
            p.set_attribute("data-wp-on--click", "actions.toggle");
            p.set_attribute("id", unique_id.as_str());
            p.set_attribute("aria-controls", format!("{unique_id}-panel"));
            p.set_attribute("data-wp-bind--aria-expanded", "state.isOpen");
            if p.next_tag(class_query("wp-block-accordion-panel")) {
                p.set_attribute("id", format!("{unique_id}-panel"));
                p.set_attribute("aria-labelledby", unique_id.as_str());
                p.set_attribute("data-wp-bind--hidden", "state.isHidden");
                p.set_attribute("data-wp-on--beforematch", "actions.handleBeforeMatch");
                content = p.get_updated_html();
            }
        }
    }
    if !open_by_default {
        content = crate::text::set_img_fetchpriority_low(&content);
    }
    content
}

/// `block_core_tabs_generate_tabs_list( $innerblocks, $tabs_id )` (operates on parsed-block
/// arrays, as PHP does).
pub fn block_core_tabs_generate_tabs_list(
    ctx: &Ctx,
    innerblocks: &[Value],
    tabs_id: &str,
) -> Vec<String> {
    let mut tabs_list = Vec::new();
    for inner_block in innerblocks {
        if inner_block.get("blockName").and_then(Value::as_str) != Some("core/tab-panels") {
            continue;
        }
        let mut tab_index = 0;
        for tab_block in inner_block
            .get("innerBlocks")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            if tab_block.get("blockName").and_then(Value::as_str) != Some("core/tab-panel") {
                continue;
            }
            let anchor = tab_block
                .get("attrs")
                .and_then(|a| a.get("anchor"))
                .filter(|v| !php_empty(v));
            let tab_id = match anchor {
                Some(a) => to_php_string(a),
                None if !tabs_id.is_empty() && tabs_id != "0" => {
                    format!("{tabs_id}-tab-{tab_index}")
                }
                None => format!("tab-{tab_index}"),
            };
            tabs_list.push(crate::util::esc_attr(ctx, &tab_id));
            tab_index += 1;
        }
        break;
    }
    tabs_list
}

/// `block_core_tabs_provide_context( $context, $parsed_block )` (`render_block_context`).
pub fn block_core_tabs_provide_context(
    ctx: &Ctx,
    mut context: Value,
    parsed_block: &Value,
) -> Value {
    if parsed_block.get("blockName").and_then(Value::as_str) == Some("core/tabs") {
        let tabs_id = match parsed_block
            .get("attrs")
            .and_then(|a| a.get("anchor"))
            .filter(|v| !v.is_null())
        {
            Some(a) => to_php_string(a),
            None => rf_core::util::wp_unique_id(ctx, "tabs_"),
        };
        let inner: Vec<Value> = parsed_block
            .get("innerBlocks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let tabs_list = block_core_tabs_generate_tabs_list(ctx, &inner, &tabs_id);
        let m = rf_blocks::php_json::ensure_object(&mut context);
        m.insert("core/tabs-list".into(), json!(tabs_list));
        m.insert("core/tabs-id".into(), json!(tabs_id));
    }
    context
}

/// `block_core_tabs_render_block_callback( $attributes, $content, $block )`.
pub fn block_core_tabs_render_block_callback(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    block: &Block,
) -> String {
    let active_tab_index = attributes
        .get("activeTabIndex")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(json!(0));
    let tabs_list = block
        .context
        .get("core/tabs-list")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(json!([]));
    let tabs_id = block
        .context
        .get("core/tabs-id")
        .filter(|v| !php_empty(v))
        .cloned();
    let Some(tabs_id) = tabs_id else {
        return String::new();
    };
    let mut p = TagProcessor::new(content);
    p.next_tag(class_query("wp-block-tabs"));
    p.set_attribute("data-wp-interactive", "core/tabs");
    p.set_attribute(
        "data-wp-context",
        rf_core::util::wp_json_encode(
            &json!({"tabsId": tabs_id, "activeTabIndex": active_tab_index}),
        ),
    );
    p.set_attribute("data-wp-init", "callbacks.onTabsInit");
    p.set_attribute("data-wp-on--keydown", "actions.handleTabKeyDown");
    let output = p.get_updated_html();
    let mut state = rf_core::Map::new();
    state.insert(to_php_string(&tabs_id), tabs_list);
    wp_interactivity_state(ctx, Some("core/tabs"), Some(&Value::Object(state)));
    output
}

/// `block_core_tab_list_render_callback( $attributes, $content, $block )`.
pub fn block_core_tab_list_render_callback(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    block: &Block,
) -> String {
    let tabs_list: Vec<Value> = match block.context.get("core/tabs-list") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(m)) => m.values().cloned().collect(),
        _ => Vec::new(),
    };
    let aria_label = match attributes.get("ariaLabel").filter(|v| !php_empty(v)) {
        Some(l) => rf_formatting::text::wp_strip_all_tags(&to_php_string(l), false),
        None => __(ctx, "Tabbed content"),
    };
    let mut p = TagProcessor::new(content);
    if p.next_tag(class_query("wp-block-tab-list")) {
        p.set_attribute("aria-label", aria_label.as_str());
    }
    if tabs_list.is_empty() {
        return p.get_updated_html();
    }
    let mut tab_index = 0usize;
    while p.next_tag("button") {
        let Some(tab_id) = tabs_list
            .get(tab_index)
            .filter(|v| !v.is_null())
            .map(to_php_string)
        else {
            break;
        };
        p.set_attribute("id", format!("tab__{tab_id}"));
        p.set_attribute("aria-controls", tab_id.as_str());
        p.set_attribute("data-wp-on--click", "actions.handleTabClick");
        p.set_attribute("data-wp-on--keydown", "actions.handleTabKeyDown");
        p.set_attribute("data-wp-bind--aria-selected", "state.isActiveTab");
        p.set_attribute("data-wp-bind--tabindex", "state.tabIndexAttribute");
        p.set_attribute(
            "data-wp-context",
            rf_core::util::wp_json_encode(&json!({"tabIndex": tab_index})),
        );
        tab_index += 1;
    }
    p.get_updated_html()
}

/// Per-request `static $tab_counters` of `block_core_tab_panel_render()`.
#[derive(Default)]
struct TabCounters(HashMap<String, u64>);

/// `block_core_tab_panel_render( $attributes, $content, $block )`.
pub fn block_core_tab_panel_render(
    ctx: &Ctx,
    _attributes: &Value,
    content: &str,
    block: &Block,
) -> String {
    let tabs_id = block
        .context
        .get("core/tabs-id")
        .filter(|v| !v.is_null())
        .map(to_php_string)
        .unwrap_or_default();
    let tab_index = {
        let st = ctx.st::<TabCounters>();
        let mut st = st.borrow_mut();
        let c = st.0.entry(tabs_id.clone()).or_insert(0);
        let i = *c;
        *c += 1;
        i
    };
    let mut p = TagProcessor::new(content);
    p.next_tag(class_query("wp-block-tab-panel"));
    // `(string) $tag_processor->get_attribute( 'id' )`: a boolean attribute is `'1'`.
    let mut tab_id = match p.get_attribute("id") {
        Some(rf_html::types::AttributeValue::True) => "1".to_string(),
        _ => p.get_attribute_str("id").unwrap_or_default(),
    };
    if tab_id.is_empty() || tab_id == "0" {
        tab_id = if !tabs_id.is_empty() && tabs_id != "0" {
            format!("{tabs_id}-tab-{tab_index}")
        } else {
            format!("tab-{tab_index}")
        };
        p.set_attribute("id", tab_id.as_str());
    }
    p.set_attribute("aria-labelledby", format!("tab__{tab_id}"));
    p.set_attribute("data-wp-bind--hidden", "!state.isActiveTab");
    p.get_updated_html()
}
