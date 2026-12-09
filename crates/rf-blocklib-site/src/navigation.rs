//! `core/navigation` (wp-includes/blocks/navigation.php: `WP_Navigation_Block_Renderer`,
//! the `block_core_navigation_*` helpers, the fallback, and the `render_block` /
//! `render_block_data` filters) and `WP_Navigation_Fallback`
//! (wp-includes/class-wp-navigation-fallback.php).

use crate::util::*;
use rf_blocks::block_hooks::HookedBlocksCallback;
use rf_blocks::php_json::{php_empty, php_empty_str};
use rf_blocks::{Block, BlockList, ParsedBlock};
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, Map, Value, json};
use std::collections::HashMap;

/// The static properties of `WP_Navigation_Block_Renderer` (per request).
#[derive(Default)]
pub struct NavigationRendererState {
    /// `static::$has_submenus` — once true, stays true for the rest of the request.
    pub has_submenus: bool,
    /// `static::$seen_menu_names`.
    pub seen_menu_names: HashMap<String, i64>,
}

/// `static::$needs_list_item_wrapper`.
const NEEDS_LIST_ITEM_WRAPPER: [&str; 3] = ["core/site-title", "core/site-logo", "core/social-links"];

/// `block_core_navigation_get_submenu_visibility( $attributes )`.
pub fn block_core_navigation_get_submenu_visibility(attributes: &Map<String, Value>) -> String {
    if let Some(deprecated) = attributes.get("openSubmenusOnClick").filter(|v| !v.is_null()) {
        return if php_empty(deprecated) { "hover".into() } else { "click".into() };
    }
    match attributes.get("submenuVisibility").filter(|v| !v.is_null()) {
        Some(v) => to_php_string(v),
        None => "hover".into(),
    }
}

/// `block_core_navigation_get_layout_custom_property_declarations( $layout )`.
pub fn block_core_navigation_get_layout_custom_property_declarations(layout: &Value) -> indexmap::IndexMap<String, Value> {
    let justification_of = |j: &str| -> Option<&'static str> {
        match j {
            "left" => Some("flex-start"),
            "center" => Some("center"),
            "right" => Some("flex-end"),
            "space-between" => Some("space-between"),
            _ => None,
        }
    };
    let is_array = layout.is_object() || layout.is_array();
    let mut justify_content = if is_array {
        match layout.get("justifyContent").filter(|v| !v.is_null()) {
            Some(Value::String(s)) => s.clone(),
            Some(_) => String::new(),
            None => "left".into(),
        }
    } else {
        "left".into()
    };
    if justification_of(&justify_content).is_none() {
        justify_content = "left".into();
    }
    let justification = justification_of(&justify_content).unwrap_or("flex-start");
    let is_vertical = is_array && layout.get("orientation").and_then(Value::as_str) == Some("vertical");
    let mut align = "center";
    let mut justify = justification;
    if is_vertical {
        align = if matches!(justify_content.as_str(), "center" | "right") { justification } else { "flex-start" };
        justify = if justify_content == "left" { "initial" } else { justification };
    }
    let wrap = if is_array && layout.get("flexWrap").and_then(Value::as_str) == Some("nowrap") { "nowrap" } else { "wrap" };
    let mut m = indexmap::IndexMap::new();
    m.insert("--navigation-layout-justification-setting".into(), json!(justification));
    m.insert("--navigation-layout-direction".into(), json!(if is_vertical { "column" } else { "row" }));
    m.insert("--navigation-layout-wrap".into(), json!(wrap));
    m.insert("--navigation-layout-justify".into(), json!(justify));
    m.insert("--navigation-layout-align".into(), json!(align));
    m
}

/// `block_core_navigation_build_css_colors( $attributes )`.
#[derive(Debug, Default, Clone)]
pub struct NavColors {
    pub css_classes: Vec<String>,
    pub inline_styles: String,
    pub overlay_css_classes: Vec<String>,
    pub overlay_inline_styles: String,
}

/// `block_core_navigation_build_css_colors( $attributes )`.
pub fn block_core_navigation_build_css_colors(attributes: &Map<String, Value>) -> NavColors {
    let mut colors = NavColors::default();
    let has = |k: &str| attributes.contains_key(k);
    // Text color.
    if has("customTextColor") || has("textColor") {
        colors.css_classes.push("has-text-color".into());
    }
    if has("textColor") {
        colors.css_classes.push(format!("has-{}-color", s(attributes, "textColor")));
    } else if has("customTextColor") {
        colors.inline_styles.push_str(&format!("color: {};", s(attributes, "customTextColor")));
    }
    // Background color.
    if has("customBackgroundColor") || has("backgroundColor") {
        colors.css_classes.push("has-background".into());
    }
    if has("backgroundColor") {
        colors.css_classes.push(format!("has-{}-background-color", s(attributes, "backgroundColor")));
    } else if has("customBackgroundColor") {
        colors.inline_styles.push_str(&format!("background-color: {};", s(attributes, "customBackgroundColor")));
    }
    // Overlay text color.
    if has("customOverlayTextColor") || has("overlayTextColor") {
        colors.overlay_css_classes.push("has-text-color".into());
    }
    if has("overlayTextColor") {
        colors.overlay_css_classes.push(format!("has-{}-color", s(attributes, "overlayTextColor")));
    } else if has("customOverlayTextColor") {
        colors.overlay_inline_styles.push_str(&format!("color: {};", s(attributes, "customOverlayTextColor")));
    }
    // Overlay background color.
    if has("customOverlayBackgroundColor") || has("overlayBackgroundColor") {
        colors.overlay_css_classes.push("has-background".into());
    }
    if has("overlayBackgroundColor") {
        colors.overlay_css_classes.push(format!("has-{}-background-color", s(attributes, "overlayBackgroundColor")));
    } else if has("customOverlayBackgroundColor") {
        colors.overlay_inline_styles.push_str(&format!("background-color: {};", s(attributes, "customOverlayBackgroundColor")));
    }
    colors
}

/// `block_core_navigation_build_css_font_sizes( $attributes )` → (css_classes, inline_styles).
pub fn block_core_navigation_build_css_font_sizes(attributes: &Map<String, Value>) -> (Vec<String>, String) {
    let mut classes = Vec::new();
    let mut inline = String::new();
    if attributes.contains_key("fontSize") {
        classes.push(format!("has-{}-font-size", s(attributes, "fontSize")));
    } else if attributes.contains_key("customFontSize") {
        inline = format!("font-size: {}px;", s(attributes, "customFontSize"));
    }
    (classes, inline)
}

/// `block_core_navigation_filter_out_empty_blocks( $parsed_blocks )`.
pub fn block_core_navigation_filter_out_empty_blocks(parsed_blocks: Vec<ParsedBlock>) -> Vec<ParsedBlock> {
    parsed_blocks.into_iter().filter(|b| b.block_name.is_some()).collect()
}

/// `block_core_navigation_block_tree_has_block_type( $blocks, $block_type, $skip_block_types )`
/// over parsed block trees (the `WP_Block` tree mirrors them).
pub fn block_core_navigation_block_tree_has_block_type(blocks: &[ParsedBlock], block_type: &str, skip_block_types: &[&str]) -> bool {
    for block in blocks {
        let name = block.block_name.as_deref().unwrap_or("");
        if name == block_type {
            return true;
        }
        if !skip_block_types.contains(&name)
            && !block.inner_blocks.is_empty()
            && block_core_navigation_block_tree_has_block_type(&block.inner_blocks, block_type, skip_block_types)
        {
            return true;
        }
    }
    false
}

/// `block_core_navigation_overlay_html_has_close_block( $html )`.
pub fn block_core_navigation_overlay_html_has_close_block(html: &str) -> bool {
    let mut tags = rf_html::TagProcessor::new(html);
    tags.next_tag(rf_html::TagQuery::new().tag_name("BUTTON").class_name("wp-block-navigation-overlay-close"))
}

/// `block_core_navigation_add_directives_to_overlay_close( $tags )`.
pub fn block_core_navigation_add_directives_to_overlay_close(ctx: &Ctx, html: &str) -> String {
    let mut tags = rf_html::TagProcessor::new(html);
    while tags.next_tag(rf_html::TagQuery::new().tag_name("BUTTON").class_name("wp-block-navigation-overlay-close")) {
        tags.set_attribute_ctx(ctx, "data-wp-on--click", "actions.closeMenuOnClick");
    }
    tags.get_updated_html()
}

/// `block_core_navigation_set_overlay_image_fetch_priority( $overlay_blocks_html )`.
pub fn block_core_navigation_set_overlay_image_fetch_priority(ctx: &Ctx, html: &str) -> String {
    let mut tags = rf_html::TagProcessor::new(html);
    while tags.next_tag("IMG") {
        tags.set_attribute_ctx(ctx, "fetchpriority", "low");
    }
    tags.get_updated_html()
}

/// `block_core_navigation_add_directives_to_submenu( $tags, $block_attributes )`.
pub fn block_core_navigation_add_directives_to_submenu(ctx: &Ctx, html: &str, block_attributes: &Map<String, Value>) -> String {
    let mut tags = rf_html::TagProcessor::new(html);
    add_directives_to_submenu(ctx, &mut tags, block_attributes);
    tags.get_updated_html()
}

fn add_directives_to_submenu(ctx: &Ctx, tags: &mut rf_html::TagProcessor, block_attributes: &Map<String, Value>) {
    while tags.next_tag(rf_html::TagQuery::new().tag_name("LI").class_name("has-child")) {
        // Add directives to the parent `<li>`.
        tags.set_attribute_ctx(ctx, "data-wp-interactive", "core/navigation");
        tags.set_attribute_ctx(
            ctx,
            "data-wp-context",
            "{ \"submenuOpenedBy\": { \"click\": false, \"hover\": false, \"focus\": false }, \"type\": \"submenu\", \"modal\": null, \"previousFocus\": null }",
        );
        tags.set_attribute_ctx(ctx, "data-wp-watch", "callbacks.initMenu");
        tags.set_attribute_ctx(ctx, "data-wp-on--focusout", "actions.handleMenuFocusout");
        tags.set_attribute_ctx(ctx, "data-wp-on--keydown", "actions.handleMenuKeydown");
        // This is a fix for Safari.
        tags.set_attribute_ctx(ctx, "tabindex", "-1");

        let computed_visibility = block_core_navigation_get_submenu_visibility(block_attributes);
        if computed_visibility == "hover" {
            tags.set_attribute_ctx(ctx, "data-wp-on--pointerenter", "actions.openMenuOnHover");
            tags.set_attribute_ctx(ctx, "data-wp-on--pointerleave", "actions.closeMenuOnHover");
        }

        // Add directives to the toggle submenu button.
        if tags.next_tag(rf_html::TagQuery::new().tag_name("BUTTON").class_name("wp-block-navigation-submenu__toggle")) {
            tags.set_attribute_ctx(ctx, "data-wp-on--click", "actions.toggleMenuOnClick");
            tags.set_attribute_ctx(ctx, "data-wp-bind--aria-expanded", "state.isSubmenuOpen");
        }
        // Add directives to the submenu.
        if tags.next_tag(rf_html::TagQuery::new().tag_name("UL").class_name("wp-block-navigation__submenu-container")) {
            tags.set_attribute_ctx(ctx, "data-wp-on--focus", "actions.openMenuOnFocus");
        }
        // Iterate through subitems if exist.
        add_directives_to_submenu(ctx, tags, block_attributes);
    }
}

/// The `$inner_blocks` of the renderer: PHP's `array()` (no inner blocks) or a
/// `WP_Block_List`.
#[derive(Clone)]
enum InnerBlocks {
    /// `array()` — `empty()` is true.
    None,
    List(BlockList),
}

impl InnerBlocks {
    fn parsed(&self) -> &[ParsedBlock] {
        match self {
            InnerBlocks::None => &[],
            InnerBlocks::List(l) => l.parsed_blocks(),
        }
    }
}

fn nav_state(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<NavigationRendererState>> {
    ctx.st::<NavigationRendererState>()
}

/// `get_pages( array( 'sort_column' => 'menu_order,post_title', 'order' => 'asc' ) )`.
fn all_pages(ctx: &Ctx) -> Vec<rf_models::Post> {
    rf_models::posts::query::get_pages(ctx, &json!({"sort_column": "menu_order,post_title", "order": "asc"})).ok().flatten().unwrap_or_default()
}

/// `WP_Navigation_Block_Renderer` (static methods as free functions over the request state).
pub struct WpNavigationBlockRenderer;

impl WpNavigationBlockRenderer {
    /// `is_responsive( $attributes )`.
    fn is_responsive(attributes: &Map<String, Value>) -> bool {
        let has_old_responsive_attribute = !empty(attributes, "isResponsive");
        (isset(attributes, "overlayMenu") && !(attributes["overlayMenu"].as_str() == Some("never"))) || has_old_responsive_attribute
    }

    /// `has_submenus( $inner_blocks )`.
    fn has_submenus(ctx: &Ctx, inner_blocks: &InnerBlocks) -> bool {
        if nav_state(ctx).borrow().has_submenus {
            return true;
        }
        for inner_block in inner_blocks.parsed() {
            let name = inner_block.block_name.as_deref().unwrap_or("");
            // If this is a page list then work out if any of the pages have children.
            if name == "core/page-list" {
                for page in all_pages(ctx) {
                    if page.post_parent != 0 {
                        nav_state(ctx).borrow_mut().has_submenus = true;
                        break;
                    }
                }
            }
            // If this is a navigation submenu then we know we have submenus.
            if name == "core/navigation-submenu" {
                nav_state(ctx).borrow_mut().has_submenus = true;
                break;
            }
        }
        nav_state(ctx).borrow().has_submenus
    }

    /// `is_interactive( $attributes, $inner_blocks )`.
    fn is_interactive(ctx: &Ctx, attributes: &Map<String, Value>, inner_blocks: &InnerBlocks) -> bool {
        let has_submenus = Self::has_submenus(ctx, inner_blocks);
        let is_responsive_menu = Self::is_responsive(attributes);
        let computed_visibility = block_core_navigation_get_submenu_visibility(attributes);
        let open_on_click = computed_visibility == "click";
        let show_submenu_icon = !empty(attributes, "showSubmenuIcon");
        (has_submenus && (open_on_click || show_submenu_icon)) || is_responsive_menu
    }

    /// `does_block_need_a_list_item_wrapper( $block )`.
    fn does_block_need_a_list_item_wrapper(ctx: &Ctx, name: &str) -> bool {
        let list = if has_filter(ctx, "block_core_navigation_listable_blocks") {
            let v = apply_filters(ctx, "block_core_navigation_listable_blocks", json!(NEEDS_LIST_ITEM_WRAPPER), &[]);
            rf_blocks::php_json::php_values(&v).into_iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>()
        } else {
            NEEDS_LIST_ITEM_WRAPPER.iter().map(|s| s.to_string()).collect()
        };
        list.iter().any(|n| n == name)
    }

    /// `get_markup_for_inner_block( $inner_block )`.
    fn get_markup_for_inner_block(ctx: &Ctx, inner_block: &mut Block) -> String {
        let inner_block_content = inner_block.render(ctx);
        if !php_empty_str(&inner_block_content) && Self::does_block_need_a_list_item_wrapper(ctx, inner_block.name.as_deref().unwrap_or("")) {
            return format!("<li class=\"wp-block-navigation-item\">{inner_block_content}</li>");
        }
        inner_block_content
    }

    /// `get_template_part_blocks_html( $blocks )`.
    fn get_template_part_blocks_html(ctx: &Ctx, blocks: &mut BlockList) -> String {
        let mut html = String::new();
        for i in 0..blocks.len() {
            if let Some(b) = blocks.get(ctx, i) {
                html.push_str(&b.render(ctx));
            }
        }
        html
    }

    /// `get_inner_blocks_html( $attributes, $inner_blocks )`.
    fn get_inner_blocks_html(ctx: &Ctx, attributes: &Map<String, Value>, inner_blocks: &mut InnerBlocks) -> String {
        let has_submenus = Self::has_submenus(ctx, inner_blocks);
        let is_interactive = Self::is_interactive(ctx, attributes, inner_blocks);

        let style = Self::get_styles(attributes);
        let class = Self::get_classes(attributes);
        let container_attributes = wrapper(ctx, &[("class", &format!("wp-block-navigation__container {class}")), ("style", &style)]);

        let mut inner_blocks_html = String::new();
        let mut is_list_open = false;

        if let InnerBlocks::List(list) = inner_blocks {
            for i in 0..list.len() {
                let Some(inner_block) = list.get(ctx, i) else { continue };
                let inner_block_markup = Self::get_markup_for_inner_block(ctx, inner_block);
                let mut p = rf_html::TagProcessor::new(inner_block_markup.as_str());
                let is_list_item = p.next_tag("LI");

                if is_list_item && !is_list_open {
                    is_list_open = true;
                    inner_blocks_html.push_str(&format!("<ul {container_attributes}>"));
                }
                if !is_list_item && is_list_open {
                    is_list_open = false;
                    inner_blocks_html.push_str("</ul>");
                }
                inner_blocks_html.push_str(&inner_block_markup);
            }
        }

        if is_list_open {
            inner_blocks_html.push_str("</ul>");
        }

        // Add directives to the submenu if needed.
        if has_submenus && is_interactive {
            inner_blocks_html = block_core_navigation_add_directives_to_submenu(ctx, &inner_blocks_html, attributes);
        }
        inner_blocks_html
    }

    /// `get_inner_blocks_from_navigation_post( $attributes )`. `None` = PHP `null` (an
    /// unpublished navigation post).
    fn get_inner_blocks_from_navigation_post(ctx: &Ctx, attributes: &Map<String, Value>) -> Option<InnerBlocks> {
        let Some(navigation_post) = get_post_php(ctx, attributes.get("ref").unwrap_or(&Value::Null)) else {
            return Some(InnerBlocks::List(BlockList::new(Vec::new(), attributes.clone())));
        };
        // Only published posts are valid.
        if navigation_post.post_status == "publish" {
            let parsed_blocks = rf_blocks::parse_blocks(&navigation_post.post_content);
            let blocks = block_core_navigation_filter_out_empty_blocks(parsed_blocks);
            // Re-serialize, and run Block Hooks algorithm to inject hooked blocks.
            let markup = rf_blocks::serialize_blocks(&blocks);
            let markup = rf_blocks::apply_block_hooks_to_content_from_post_object(
                ctx,
                &markup,
                Some(&navigation_post.to_value()),
                HookedBlocksCallback::Insert,
                None,
            );
            let blocks = rf_blocks::parse_blocks(&markup);
            return Some(InnerBlocks::List(BlockList::new(blocks, attributes.clone())));
        }
        None
    }

    /// `get_inner_blocks_from_fallback( $attributes )`.
    fn get_inner_blocks_from_fallback(ctx: &Ctx, attributes: &Map<String, Value>) -> InnerBlocks {
        let fallback_blocks = block_core_navigation_get_fallback_blocks(ctx);
        match fallback_blocks {
            Some(blocks) if !blocks.is_empty() => InnerBlocks::List(BlockList::new(blocks, attributes.clone())),
            _ => InnerBlocks::List(BlockList::new(Vec::new(), attributes.clone())),
        }
    }

    /// `disable_overlay_menu_for_nested_navigation_blocks( $blocks )`.
    fn disable_overlay_menu_for_nested_navigation_blocks(mut blocks: Vec<ParsedBlock>) -> Vec<ParsedBlock> {
        for block in &mut blocks {
            if block.block_name.is_none() {
                continue;
            }
            if block.block_name.as_deref() == Some("core/navigation") {
                block.set_attr("overlayMenu", json!("never"));
                block.set_attr("_isWithinOverlayTemplatePart", Value::Bool(true));
            }
            if !block.inner_blocks.is_empty() {
                let inner = std::mem::take(&mut block.inner_blocks);
                block.inner_blocks = Self::disable_overlay_menu_for_nested_navigation_blocks(inner);
            }
        }
        blocks
    }

    /// `get_overlay_blocks_from_template_part( $overlay_template_part_id, $attributes )`.
    fn get_overlay_blocks_from_template_part(ctx: &Ctx, overlay_template_part_id: &Value, attributes: &Map<String, Value>) -> BlockList {
        let empty_list = || BlockList::new(Vec::new(), attributes.clone());
        let Value::String(id) = overlay_template_part_id else { return empty_list() };
        if php_empty_str(id) {
            return empty_list();
        }
        let (theme, slug) = match id.split_once("//") {
            Some((t, s)) => (t.to_string(), s.to_string()),
            None => (rf_theme::get_stylesheet(ctx), id.clone()),
        };
        // Only query for template parts from the active theme.
        if rf_theme::get_stylesheet(ctx) != theme {
            return empty_list();
        }

        let template_part_post = query_template_part_post(ctx, &slug, &theme);
        let Some(template_part_post) = template_part_post else {
            // Try to get from theme file if not in database.
            let full_template_part_id = format!("{theme}//{slug}");
            if let Some(block_template) = rf_theme::get_block_file_template(ctx, &full_template_part_id, "wp_template_part") {
                let content = rf_formatting::shortcode_unautop(ctx, &block_template.content);
                let content = rf_formatting::do_shortcode(ctx, &content, false);
                let parsed_blocks = rf_blocks::parse_blocks(&content);
                let blocks = block_core_navigation_filter_out_empty_blocks(parsed_blocks);
                let blocks = Self::disable_overlay_menu_for_nested_navigation_blocks(blocks);
                return BlockList::new(blocks, attributes.clone());
            }
            return empty_list();
        };

        let Ok(block_template) = rf_theme::block_templates::_build_block_template_result_from_post(ctx, &template_part_post) else {
            return empty_list();
        };
        let parsed_blocks = rf_blocks::parse_blocks(&block_template.content);
        let blocks = block_core_navigation_filter_out_empty_blocks(parsed_blocks);
        let markup = rf_blocks::serialize_blocks(&blocks);
        let markup = rf_blocks::apply_block_hooks_to_content_from_post_object(ctx, &markup, Some(&template_part_post.to_value()), HookedBlocksCallback::Insert, None);
        let markup = rf_formatting::shortcode_unautop(ctx, &markup);
        let markup = rf_formatting::do_shortcode(ctx, &markup, false);
        let blocks = rf_blocks::parse_blocks(&markup);
        let blocks = Self::disable_overlay_menu_for_nested_navigation_blocks(blocks);
        BlockList::new(blocks, attributes.clone())
    }

    /// `get_inner_blocks( $attributes, $block )`.
    fn get_inner_blocks(ctx: &Ctx, attributes: &Map<String, Value>, block: &Block) -> InnerBlocks {
        let mut attributes = attributes.clone();
        let mut inner_blocks = if block.parsed_block.inner_blocks.is_empty() { InnerBlocks::None } else { InnerBlocks::List(block.inner_blocks.clone()) };

        // Ensure that blocks saved with the legacy ref attribute name (navigationMenuId) continue to render.
        if let Some(v) = attributes.get("navigationMenuId").cloned() {
            attributes.insert("ref".into(), v);
        }

        // Load inner blocks from the navigation post.
        let mut is_null = false;
        if attributes.contains_key("ref") {
            match Self::get_inner_blocks_from_navigation_post(ctx, &attributes) {
                Some(l) => inner_blocks = l,
                None => is_null = true,
            }
        }

        // If there are no inner blocks then fallback to rendering an appropriate fallback.
        if is_null || matches!(inner_blocks, InnerBlocks::None) {
            inner_blocks = Self::get_inner_blocks_from_fallback(ctx, &attributes);
        }

        // Filter navigation block $inner_blocks.
        if has_filter(ctx, "block_core_navigation_render_inner_blocks") {
            let value = Value::Array(inner_blocks.parsed().iter().map(ParsedBlock::to_value).collect());
            let filtered = apply_filters(ctx, "block_core_navigation_render_inner_blocks", value.clone(), &[]);
            if !rf_blocks::php_json::php_identical(&filtered, &value) {
                let blocks: Vec<ParsedBlock> = rf_blocks::php_json::php_values(&filtered).into_iter().filter_map(ParsedBlock::from_value).collect();
                inner_blocks = InnerBlocks::List(BlockList::new(blocks, attributes.clone()));
            }
        }

        let mut post_ids: Vec<u64> = Vec::new();
        if let InnerBlocks::List(list) = &mut inner_blocks {
            block_core_navigation_get_post_ids(ctx, list, &mut post_ids);
        }
        if !post_ids.is_empty() {
            let _ = rf_models::posts::_prime_post_caches(ctx, &post_ids, false);
        }
        inner_blocks
    }

    /// `get_navigation_name( $attributes )`.
    fn get_navigation_name(ctx: &Ctx, attributes: &Map<String, Value>) -> String {
        let navigation_name = s(attributes, "ariaLabel");
        if !php_empty_str(&navigation_name) {
            return navigation_name;
        }
        if attributes.contains_key("ref") {
            let Some(navigation_post) = get_post_php(ctx, &attributes["ref"]) else { return navigation_name };
            if navigation_post.post_status == "publish" {
                return navigation_post.post_title;
            }
        }
        navigation_name
    }

    /// `get_layout_class( $attributes )`.
    fn get_layout_class(attributes: &Map<String, Value>) -> String {
        let mut layout_class = String::new();
        if let Some(j) = get_path(attributes, &["layout", "justifyContent"]).and_then(Value::as_str) {
            let c = match j {
                "left" => Some("items-justified-left"),
                "right" => Some("items-justified-right"),
                "center" => Some("items-justified-center"),
                "space-between" => Some("items-justified-space-between"),
                _ => None,
            };
            if let Some(c) = c {
                layout_class.push_str(c);
            }
        }
        if get_path(attributes, &["layout", "orientation"]).and_then(Value::as_str) == Some("vertical") {
            layout_class.push_str(" is-vertical");
        }
        if get_path(attributes, &["layout", "flexWrap"]).and_then(Value::as_str) == Some("nowrap") {
            layout_class.push_str(" no-wrap");
        }
        layout_class
    }

    /// `get_classes( $attributes )`.
    fn get_classes(attributes: &Map<String, Value>) -> String {
        let layout_class = Self::get_layout_class(attributes);
        let colors = block_core_navigation_build_css_colors(attributes);
        let (font_classes, _) = block_core_navigation_build_css_font_sizes(attributes);
        let is_responsive_menu = Self::is_responsive(attributes);
        let text_decoration = get_path(attributes, &["style", "typography", "textDecoration"]);

        let mut classes: Vec<String> = Vec::new();
        classes.extend(colors.css_classes);
        classes.extend(font_classes);
        if is_responsive_menu {
            classes.push("is-responsive".into());
        }
        if !php_empty_str(&layout_class) {
            classes.push(layout_class);
        }
        if let Some(td) = text_decoration.filter(|v| rf_core::php::truthy(v)) {
            classes.push(format!("has-text-decoration-{}", to_php_string(td)));
        }
        classes.join(" ")
    }

    /// `get_styles( $attributes )`.
    fn get_styles(attributes: &Map<String, Value>) -> String {
        let colors = block_core_navigation_build_css_colors(attributes);
        let (_, font_inline) = block_core_navigation_build_css_font_sizes(attributes);
        let block_styles = s(attributes, "styles");
        format!("{block_styles}{}{font_inline}", colors.inline_styles)
    }

    /// `get_responsive_container_classes( ... )`.
    fn get_responsive_container_classes(is_hidden_by_default: bool, has_custom_overlay: bool, colors: &NavColors) -> Vec<String> {
        let mut classes = vec!["wp-block-navigation__responsive-container".to_string()];
        if is_hidden_by_default {
            classes.push("hidden-by-default".into());
        }
        if has_custom_overlay {
            classes.push("disable-default-overlay".into());
        } else {
            classes.push(colors.overlay_css_classes.join(" "));
        }
        classes
    }

    /// `get_overlay_inline_styles( $has_custom_overlay, $colors )`.
    fn get_overlay_inline_styles(ctx: &Ctx, has_custom_overlay: bool, colors: &NavColors) -> String {
        let overlay_inline_styles = if has_custom_overlay {
            String::new()
        } else {
            esc_attr(ctx, &rf_blocks::hookpoints::safecss_filter_attr(ctx, &colors.overlay_inline_styles))
        };
        if php_empty_str(&overlay_inline_styles) { String::new() } else { format!("style=\"{overlay_inline_styles}\"") }
    }

    /// `get_responsive_container_markup( $attributes, $inner_blocks, $inner_blocks_html )`.
    fn get_responsive_container_markup(ctx: &Ctx, attributes: &Map<String, Value>, inner_blocks: &InnerBlocks, inner_blocks_html: &str) -> String {
        let is_interactive = Self::is_interactive(ctx, attributes, inner_blocks);
        let colors = block_core_navigation_build_css_colors(attributes);
        let modal_unique_id = rf_core::util::wp_unique_id(ctx, "modal-");

        let is_hidden_by_default = attributes.get("overlayMenu").and_then(Value::as_str) == Some("always");

        let mut has_custom_overlay_close_block = false;
        let mut overlay_blocks_html = String::new();
        let mut custom_overlay_markup = String::new();

        if !empty(attributes, "overlay") {
            let mut overlay_blocks = Self::get_overlay_blocks_from_template_part(ctx, &attributes["overlay"], attributes);
            overlay_blocks_html = Self::get_template_part_blocks_html(ctx, &mut overlay_blocks);
            has_custom_overlay_close_block = block_core_navigation_overlay_html_has_close_block(&overlay_blocks_html);
            if has_custom_overlay_close_block && is_interactive {
                overlay_blocks_html = block_core_navigation_add_directives_to_overlay_close(ctx, &overlay_blocks_html);
            }
            overlay_blocks_html = block_core_navigation_set_overlay_image_fetch_priority(ctx, &overlay_blocks_html);
        }

        let has_custom_overlay = !php_empty_str(&overlay_blocks_html);

        let responsive_container_classes = Self::get_responsive_container_classes(is_hidden_by_default, has_custom_overlay, &colors);
        let open_button_classes = ["wp-block-navigation__responsive-container-open", if is_hidden_by_default { "always-shown" } else { "" }];

        let should_display_icon_label = is_true(attributes, "hasIcon");
        let mut toggle_button_icon = "<svg width=\"24\" height=\"24\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M4 7.5h16v1.5H4z\"></path><path d=\"M4 15h16v1.5H4z\"></path></svg>";
        if attributes.get("icon").and_then(Value::as_str) == Some("menu") {
            toggle_button_icon = "<svg width=\"24\" height=\"24\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path d=\"M5 5v1.5h14V5H5z\"></path><path d=\"M5 12.8h14v-1.5H5v1.5z\"></path><path d=\"M5 19h14v-1.5H5V19z\"></path></svg>";
        }
        let toggle_button_content = if should_display_icon_label { toggle_button_icon.to_string() } else { t(ctx, "Menu") };
        let toggle_close_button_icon = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" width=\"24\" height=\"24\" aria-hidden=\"true\" focusable=\"false\"><path d=\"m13.06 12 6.47-6.47-1.06-1.06L12 10.94 5.53 4.47 4.47 5.53 10.94 12l-6.47 6.47 1.06 1.06L12 13.06l6.47 6.47 1.06-1.06L13.06 12Z\"></path></svg>";
        let toggle_close_button_content = if should_display_icon_label { toggle_close_button_icon.to_string() } else { t(ctx, "Close") };
        let toggle_aria_label_open = if should_display_icon_label { format!("aria-label=\"{}\"", t(ctx, "Open menu")) } else { String::new() };
        let toggle_aria_label_close = if should_display_icon_label { format!("aria-label=\"{}\"", t(ctx, "Close menu")) } else { String::new() };

        let (open_button_directives, responsive_container_directives, responsive_dialog_directives, close_button_directives, responsive_container_content_directives) = if is_interactive {
            (
                "\n\t\t\t\tdata-wp-on--click=\"actions.openMenuOnClick\"\n\t\t\t\tdata-wp-on--keydown=\"actions.handleMenuKeydown\"\n\t\t\t",
                "\n\t\t\t\tdata-wp-class--has-modal-open=\"state.isMenuOpen\"\n\t\t\t\tdata-wp-class--is-menu-open=\"state.isMenuOpen\"\n\t\t\t\tdata-wp-watch=\"callbacks.initMenu\"\n\t\t\t\tdata-wp-on--keydown=\"actions.handleMenuKeydown\"\n\t\t\t\tdata-wp-on--focusout=\"actions.handleMenuFocusout\"\n\t\t\t\ttabindex=\"-1\"\n\t\t\t",
                "\n\t\t\t\tdata-wp-bind--aria-modal=\"state.ariaModal\"\n\t\t\t\tdata-wp-bind--aria-label=\"state.ariaLabel\"\n\t\t\t\tdata-wp-bind--role=\"state.roleAttribute\"\n\t\t\t",
                "\n\t\t\t\tdata-wp-on--click=\"actions.closeMenuOnClick\"\n\t\t\t",
                "\n\t\t\t\tdata-wp-watch=\"callbacks.focusFirstElement\"\n\t\t\t",
            )
        } else {
            ("", "", "", "", "")
        };

        let overlay_inline_styles = Self::get_overlay_inline_styles(ctx, has_custom_overlay, &colors);

        if has_custom_overlay {
            custom_overlay_markup = format!("<div class=\"wp-block-navigation__overlay-container\">{overlay_blocks_html}</div>");
        }

        let mut close_button_markup = String::new();
        if !has_custom_overlay_close_block {
            close_button_markup = format!(
                "<button {toggle_aria_label_close} class=\"wp-block-navigation__responsive-container-close\" {close_button_directives}>{toggle_close_button_content}</button>"
            );
        }

        let id = esc_attr(ctx, &modal_unique_id);
        let container_classes = esc_attr(ctx, php_trim(&responsive_container_classes.join(" ")));
        let open_classes = esc_attr(ctx, php_trim(&open_button_classes.join(" ")));
        let custom = if has_custom_overlay { custom_overlay_markup.as_str() } else { "" };
        format!(
            "<button aria-haspopup=\"dialog\" {toggle_aria_label_open} class=\"{open_classes}\" {open_button_directives}>{toggle_button_content}</button>\n\
             \t\t\t\t<div class=\"{container_classes}\" {overlay_inline_styles} id=\"{id}\" {responsive_container_directives}>\n\
             \t\t\t\t\t<div class=\"wp-block-navigation__responsive-close\" tabindex=\"-1\">\n\
             \t\t\t\t\t\t<div class=\"wp-block-navigation__responsive-dialog\" {responsive_dialog_directives}>\n\
             \t\t\t\t\t\t\t{close_button_markup}\n\
             \t\t\t\t\t\t\t<div class=\"wp-block-navigation__responsive-container-content\" {responsive_container_content_directives} id=\"{id}-content\">\n\
             \t\t\t\t\t\t\t\t{inner_blocks_html}\n\
             \t\t\t\t\t\t\t\t{custom}\n\
             \t\t\t\t\t\t\t</div>\n\
             \t\t\t\t\t\t</div>\n\
             \t\t\t\t\t</div>\n\
             \t\t\t\t</div>"
        )
    }

    /// `get_nav_attributes( $attributes, $inner_blocks )`.
    fn get_nav_attributes(ctx: &Ctx, attributes: &Map<String, Value>, inner_blocks: &InnerBlocks) -> String {
        let is_interactive = Self::is_interactive(ctx, attributes, inner_blocks);
        let is_responsive_menu = Self::is_responsive(attributes);
        let style = Self::get_styles(attributes);
        let class = Self::get_classes(attributes);
        let mut extra = Map::new();
        extra.insert("class".into(), Value::String(class));
        extra.insert("style".into(), Value::String(style));
        let is_within_overlay = attributes.get("_isWithinOverlayTemplatePart").is_some_and(rf_core::php::truthy);
        let nav_menu_name = if is_within_overlay { Self::get_navigation_name(ctx, attributes) } else { Self::get_unique_navigation_name(ctx, attributes) };
        if !php_empty_str(&nav_menu_name) {
            extra.insert("aria-label".into(), Value::String(nav_menu_name));
        }
        let mut wrapper_attributes = rf_blocks::get_block_wrapper_attributes(ctx, &extra);
        if is_responsive_menu {
            let nav_element_directives = Self::get_nav_element_directives(ctx, is_interactive);
            wrapper_attributes.push(' ');
            wrapper_attributes.push_str(&nav_element_directives);
        }
        wrapper_attributes
    }

    /// `get_nav_element_directives( $is_interactive )`.
    fn get_nav_element_directives(ctx: &Ctx, is_interactive: bool) -> String {
        if !is_interactive {
            return String::new();
        }
        let nav_element_context = rf_html::interactivity::wp_interactivity_data_wp_context(
            &json!({
                "overlayOpenedBy": { "click": false, "hover": false, "focus": false },
                "type": "overlay",
                "roleAttribute": "",
                "ariaLabel": t(ctx, "Menu"),
            }),
            "",
        );
        format!("\n\t\t data-wp-interactive=\"core/navigation\" {nav_element_context}")
    }

    /// `handle_view_script_module_loading( $attributes, $block, $inner_blocks )`.
    fn handle_view_script_module_loading(ctx: &Ctx, attributes: &Map<String, Value>, inner_blocks: &InnerBlocks) {
        if Self::is_interactive(ctx, attributes, inner_blocks) {
            rf_blocks::assets::enqueue_block_script_module(ctx, "@wordpress/block-library/navigation/view");
        }
    }

    /// `get_inner_block_markup( $attributes, $inner_blocks )`.
    fn get_inner_block_markup(ctx: &Ctx, attributes: &Map<String, Value>, inner_blocks: &mut InnerBlocks) -> String {
        let inner_blocks_html = Self::get_inner_blocks_html(ctx, attributes, inner_blocks);
        if Self::is_responsive(attributes) {
            return Self::get_responsive_container_markup(ctx, attributes, inner_blocks, &inner_blocks_html);
        }
        inner_blocks_html
    }

    /// `get_unique_navigation_name( $attributes )`.
    fn get_unique_navigation_name(ctx: &Ctx, attributes: &Map<String, Value>) -> String {
        let nav_menu_name = Self::get_navigation_name(ctx, attributes);
        let st = nav_state(ctx);
        let mut st = st.borrow_mut();
        let count = st.seen_menu_names.entry(nav_menu_name.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            return format!("{nav_menu_name} {count}");
        }
        nav_menu_name
    }

    /// `WP_Navigation_Block_Renderer::render( $attributes, $content, $block )`.
    pub fn render(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
        let mut attributes = as_map(attributes);
        // Deprecated: the rgbTextColor and rgbBackgroundColor attributes.
        if isset(&attributes, "rgbTextColor") && empty(&attributes, "textColor") {
            let v = attributes["rgbTextColor"].clone();
            attributes.insert("customTextColor".into(), v);
        }
        if isset(&attributes, "rgbBackgroundColor") && empty(&attributes, "backgroundColor") {
            let v = attributes["rgbBackgroundColor"].clone();
            attributes.insert("customBackgroundColor".into(), v);
        }
        attributes.shift_remove("rgbTextColor");
        attributes.shift_remove("rgbBackgroundColor");

        let mut inner_blocks = Self::get_inner_blocks(ctx, &attributes, block);
        // Prevent navigation blocks referencing themselves from rendering.
        if block_core_navigation_block_tree_has_block_type(inner_blocks.parsed(), "core/navigation", &[]) {
            return String::new();
        }

        Self::handle_view_script_module_loading(ctx, &attributes, &inner_blocks);

        // Use div wrapper if this navigation block is within an overlay template part.
        let is_within_overlay = attributes.get("_isWithinOverlayTemplatePart").is_some_and(rf_core::php::truthy);
        let tag_name = if is_within_overlay { "div" } else { "nav" };

        let nav_attributes = Self::get_nav_attributes(ctx, &attributes, &inner_blocks);
        let inner = Self::get_inner_block_markup(ctx, &attributes, &mut inner_blocks);
        format!("<{tag_name} {nav_attributes}>{inner}</{tag_name}>")
    }
}

/// `render_block_core_navigation( $attributes, $content, $block )`.
pub fn render_block_core_navigation(ctx: &Ctx, attributes: &Value, content: &str, block: &Block) -> String {
    WpNavigationBlockRenderer::render(ctx, attributes, content, block)
}

/// `block_core_navigation_get_post_ids( $inner_blocks )` (+ `..._from_block_get_post_ids`).
pub fn block_core_navigation_get_post_ids(ctx: &Ctx, list: &mut BlockList, out: &mut Vec<u64>) {
    for i in 0..list.len() {
        let Some(block) = list.get(ctx, i) else { continue };
        let mut ids: Vec<u64> = Vec::new();
        if !block.parsed_block.inner_blocks.is_empty() {
            let mut inner = block.inner_blocks.clone();
            block_core_navigation_get_post_ids(ctx, &mut inner, &mut ids);
        }
        if matches!(block.name.as_deref(), Some("core/navigation-link") | Some("core/navigation-submenu")) {
            let attrs = block.attributes();
            if attrs.get("kind").and_then(Value::as_str) == Some("post-type")
                && let Some(id) = attrs.get("id").filter(|v| !v.is_null())
            {
                ids.push(rf_core::php::absint(id));
            }
        }
        for id in ids {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
}

/// `block_core_navigation_get_fallback_blocks()`. `None` = a filtered non-array.
pub fn block_core_navigation_get_fallback_blocks(ctx: &Ctx) -> Option<Vec<ParsedBlock>> {
    let page_list_fallback = vec![ParsedBlock::named("core/page-list")];

    // If `core/page-list` is not registered then return empty blocks.
    let mut fallback_blocks = if rf_blocks::is_block_type_registered(ctx, "core/page-list") { page_list_fallback } else { Vec::new() };
    let navigation_post = WpNavigationFallback::get_fallback(ctx);

    // Use the first non-empty Navigation as fallback if available.
    if let Some(navigation_post) = navigation_post {
        let parsed_blocks = rf_blocks::parse_blocks(&navigation_post.post_content);
        let maybe_fallback = block_core_navigation_filter_out_empty_blocks(parsed_blocks);
        if !maybe_fallback.is_empty() {
            fallback_blocks = maybe_fallback;
        }
        // Run Block Hooks algorithm to inject hooked blocks.
        let markup = rf_blocks::serialize_blocks(&fallback_blocks);
        let markup = rf_blocks::apply_block_hooks_to_content_from_post_object(ctx, &markup, Some(&navigation_post.to_value()), HookedBlocksCallback::Insert, None);
        fallback_blocks = rf_blocks::parse_blocks(&markup);
    }

    if !has_filter(ctx, "block_core_navigation_render_fallback") {
        return Some(fallback_blocks);
    }
    let value = Value::Array(fallback_blocks.iter().map(ParsedBlock::to_value).collect());
    let filtered = apply_filters(ctx, "block_core_navigation_render_fallback", value, &[]);
    match &filtered {
        Value::Array(_) | Value::Object(_) => Some(rf_blocks::php_json::php_values(&filtered).into_iter().filter_map(ParsedBlock::from_value).collect()),
        _ => None,
    }
}

/// `WP_Navigation_Fallback` (class-wp-navigation-fallback.php).
pub struct WpNavigationFallback;

impl WpNavigationFallback {
    /// `WP_Navigation_Fallback::get_fallback()`.
    pub fn get_fallback(ctx: &Ctx) -> Option<rf_models::Post> {
        let should_create_fallback = rf_core::hooks::apply_filters_bool(ctx, "wp_navigation_should_create_fallback", true, &[]);
        let fallback = Self::get_most_recently_published_navigation(ctx);
        if fallback.is_some() || !should_create_fallback {
            return fallback;
        }
        if Self::create_classic_menu_fallback(ctx).is_some() {
            return Self::get_most_recently_published_navigation(ctx);
        }
        if Self::create_default_fallback(ctx).is_some() {
            return Self::get_most_recently_published_navigation(ctx);
        }
        None
    }

    /// `get_most_recently_published_navigation()`.
    pub fn get_most_recently_published_navigation(ctx: &Ctx) -> Option<rf_models::Post> {
        let q = rf_query::WpQuery::new(
            ctx,
            &json!({
                "post_type": "wp_navigation",
                "no_found_rows": true,
                "update_post_meta_cache": false,
                "update_post_term_cache": false,
                "order": "DESC",
                "orderby": "date",
                "post_status": "publish",
                "posts_per_page": 1,
            }),
        );
        q.posts().into_iter().next()
    }

    /// `create_classic_menu_fallback()` — `Some(post id)` on success.
    pub fn create_classic_menu_fallback(ctx: &Ctx) -> Option<u64> {
        let classic = crate::classic_menus::get_fallback_classic_menu(ctx)?;
        let blocks = crate::classic_menus::convert(ctx, &classic)?;
        if blocks.is_empty() {
            return None;
        }
        rf_models::posts::insert::wp_insert_post(
            ctx,
            &json!({
                "post_content": blocks,
                "post_title": classic.name,
                "post_name": classic.slug,
                "post_status": "publish",
                "post_type": "wp_navigation",
            }),
            true,
        )
        .ok()
        .and_then(Result::ok)
        .filter(|id| *id > 0)
    }

    /// `create_default_fallback()`.
    fn create_default_fallback(ctx: &Ctx) -> Option<u64> {
        let default_blocks = if rf_blocks::is_block_type_registered(ctx, "core/page-list") { "<!-- wp:page-list /-->" } else { "" };
        rf_models::posts::insert::wp_insert_post(
            ctx,
            &json!({
                "post_content": default_blocks,
                "post_title": tx(ctx, "Navigation", "Title of a Navigation menu"),
                "post_name": "navigation",
                "post_status": "publish",
                "post_type": "wp_navigation",
            }),
            true,
        )
        .ok()
        .and_then(Result::ok)
        .filter(|id| *id > 0)
    }
}

/// The template part `WP_Query` of `render_block_core_template_part()` and the overlay:
/// the published `wp_template_part` post with `$slug` for `$theme`.
pub(crate) fn query_template_part_post(ctx: &Ctx, slug: &str, theme: &str) -> Option<rf_models::Post> {
    let q = rf_query::WpQuery::new(
        ctx,
        &json!({
            "post_type": "wp_template_part",
            "post_status": "publish",
            "post_name__in": [slug],
            "tax_query": [{ "taxonomy": "wp_theme", "field": "name", "terms": theme }],
            "posts_per_page": 1,
            "no_found_rows": true,
            "lazy_load_term_meta": false,
        }),
    );
    if q.have_posts(ctx) { q.next_post() } else { None }
}

/// `block_core_navigation_add_support_classes_to_container( $block_content, $block )`
/// (`render_block`, priority 11).
pub fn block_core_navigation_add_support_classes_to_container(ctx: &Ctx, block_content: &str, block: &Value) -> String {
    if block.get("blockName").and_then(Value::as_str) != Some("core/navigation") || php_empty_str(block_content) {
        return block_content.to_string();
    }
    let attributes = match block.get("attrs") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let style = match attributes.get("style") {
        Some(v @ Value::Object(_)) => v.clone(),
        _ => Value::Object(Map::new()),
    };

    let global_settings = rf_themejson::wp_get_global_settings_rc(ctx, &rf_themejson::global_styles::GlobalContext::default());
    let viewport_settings = global_settings.get("viewport").filter(|v| !v.is_null());
    let responsive_media_queries = rf_themejson::theme_json::selectors::get_viewport_media_queries(viewport_settings, false);

    let mut styles: Vec<(indexmap::IndexMap<String, Value>, String)> = Vec::new();
    let base_layout = match attributes.get("layout") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    for (breakpoint, media_query) in &responsive_media_queries {
        let viewport_style = match style.get(breakpoint) {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let viewport_layout = match viewport_style.get("layout") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        if viewport_layout.is_empty() {
            continue;
        }
        let mut merged = base_layout.clone();
        for (k, v) in viewport_layout {
            merged.insert(k, v);
        }
        styles.push((block_core_navigation_get_layout_custom_property_declarations(&Value::Object(merged)), media_query.clone()));
    }

    let mut processor = rf_html::TagProcessor::new(block_content);
    if !processor.next_tag(()) {
        return block_content.to_string();
    }

    static STATE_CLASS: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"\bwp-states-[a-f0-9]{8}\b").unwrap());
    let class_attribute = processor.get_attribute_str("class");
    let state_class = class_attribute.as_deref().and_then(|c| STATE_CLASS.find(c)).map(|m| m.as_str().to_string());

    let mut layout_class: Option<String> = None;
    if !styles.is_empty() {
        let lc = rf_core::util::wp_unique_id(ctx, "wp-block-navigation-");
        let selector = format!(".wp-block-navigation.{lc},.wp-block-navigation.wp-block-navigation__container.{lc}");
        processor.add_class(&lc);
        let rules: Vec<rf_themejson::style_engine::CssRuleInput> = styles
            .into_iter()
            .map(|(declarations, group)| rf_themejson::style_engine::CssRuleInput { selector: selector.clone(), declarations, rules_group: Some(group) })
            .collect();
        rf_themejson::style_engine::wp_style_engine_get_stylesheet_from_css_rules(
            ctx,
            &rules,
            &rf_themejson::style_engine::StylesheetOptions { context: Some("block-supports".into()), optimize: false, prettify: None },
        );
        layout_class = Some(lc);
    }

    if state_class.is_none() && layout_class.is_none() {
        return block_content.to_string();
    }

    while processor.next_tag(()) {
        // Custom overlay content can include nested Navigation blocks.
        if processor.has_class("wp-block-navigation") == Some(true) && processor.has_class("wp-block-navigation__container") != Some(true) {
            break;
        }
        if processor.has_class("wp-block-navigation__container") != Some(true) {
            continue;
        }
        if let Some(lc) = &layout_class {
            processor.add_class(lc);
        }
        let Some(sc) = &state_class else { continue };
        let class_attribute = processor.get_attribute_str("class");
        if class_attribute.as_deref().is_some_and(|c| STATE_CLASS.is_match(c)) {
            continue;
        }
        processor.add_class(sc);
    }
    processor.get_updated_html()
}

/// `block_core_navigation_typographic_presets_backcompatibility( $parsed_block )`
/// (`render_block_data`).
pub fn block_core_navigation_typographic_presets_backcompatibility(mut parsed_block: Value) -> Value {
    if parsed_block.get("blockName").and_then(Value::as_str) != Some("core/navigation") {
        return parsed_block;
    }
    let map = [
        ("fontStyle", "var:preset|font-style|"),
        ("fontWeight", "var:preset|font-weight|"),
        ("textDecoration", "var:preset|text-decoration|"),
        ("textTransform", "var:preset|text-transform|"),
    ];
    for (style_attribute, prefix) in map {
        let Some(typography) = parsed_block.pointer_mut("/attrs/style/typography").and_then(Value::as_object_mut) else { break };
        let Some(v) = typography.get(style_attribute).filter(|v| !php_empty(v)).cloned() else { continue };
        let mut value = to_php_string(&v);
        let mut changed = false;
        if let Some(rest) = value.strip_prefix(prefix) {
            value = rest.to_string();
            changed = true;
        }
        if style_attribute == "textDecoration" && value == "strikethrough" {
            value = "line-through".into();
            changed = true;
        }
        if changed {
            typography.insert(style_attribute.to_string(), Value::String(value));
        }
    }
    parsed_block
}

pub(crate) fn register_hooks(b: &mut AppBuilder) {
    b.hooks.add_filter("render_block", "block_core_navigation_add_support_classes_to_container", 11, |ctx, v, args| {
        static NULL: Value = Value::Null;
        let block = args.first().unwrap_or(&NULL);
        // Every block passes through here: only navigation blocks need the content.
        if block.get("blockName").and_then(Value::as_str) != Some("core/navigation") {
            return match v {
                Value::String(_) => v,
                other => Value::String(to_php_string(&other)),
            };
        }
        let content = to_php_string(&v);
        Value::String(block_core_navigation_add_support_classes_to_container(ctx, &content, block))
    });
    b.hooks.add_filter("render_block_data", "block_core_navigation_typographic_presets_backcompatibility", 10, |_ctx, v, _| {
        block_core_navigation_typographic_presets_backcompatibility(v)
    });
}
