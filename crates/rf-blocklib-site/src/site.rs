//! `core/site-title`, `core/site-tagline` and `core/site-logo`
//! (wp-includes/blocks/site-title.php, site-tagline.php, site-logo.php), including the
//! `site_logo` option / `custom_logo` theme mod synchronisation hooks.

use crate::util::*;
use rf_blocks::Block;
use rf_core::hooks::{add_action, add_filter, remove_filter};
use rf_core::options::{delete_option, get_option, get_option_i64, update_option};
use rf_core::php::to_php_string;
use rf_core::{AppBuilder, Ctx, Value, json};
use rf_query::conditionals as q;

/// `render_block_core_site_title( $attributes )`.
pub fn render_block_core_site_title(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let attributes = as_map(attributes);
    let site_title = rf_core::bloginfo::get_bloginfo(ctx, "name", "raw");
    if rf_blocks::php_json::php_empty_str(php_trim(&site_title)) {
        return String::new();
    }

    let mut tag_name = "h1".to_string();
    let mut classes = if empty(&attributes, "textAlign") { String::new() } else { format!("has-text-align-{}", s(&attributes, "textAlign")) };
    if isset_path(&attributes, &["style", "elements", "link", "color", "text"]) {
        classes.push_str(" has-link-color");
    }

    if let Some(level) = attributes.get("level").filter(|v| !v.is_null()) {
        tag_name = if is_int_zero(level) { "p".to_string() } else { format!("h{}", intval(level)) };
    }

    let is_link = truthy(&attributes, "isLink");
    let mut site_title_html = site_title.clone();
    if is_link {
        let aria_current = if !q::is_paged(ctx)
            && (q::is_front_page(ctx) || (q::is_home(ctx) && get_option_i64(ctx, "page_for_posts") != q::get_queried_object_id(ctx)))
        {
            " aria-current=\"page\""
        } else {
            ""
        };
        let link_target = if !empty(&attributes, "linkTarget") { s(&attributes, "linkTarget") } else { "_self".to_string() };
        site_title_html = format!(
            "<a href=\"{}\" target=\"{}\" rel=\"home\"{}>{}</a>",
            esc_url(ctx, &rf_core::links::home_url(ctx, "")),
            esc_attr(ctx, &link_target),
            aria_current,
            esc_html(ctx, &site_title)
        );
    }
    let wrapper_attributes = wrapper(ctx, &[("class", php_trim(&classes))]);

    format!(
        "<{tag_name} {wrapper_attributes}>{}</{tag_name}>",
        // already pre-escaped if it is a link.
        if is_link { site_title_html } else { esc_html(ctx, &site_title) }
    )
}

/// `0 === $value`.
fn is_int_zero(v: &Value) -> bool {
    v.as_i64() == Some(0) && !v.is_f64()
}

/// `render_block_core_site_tagline( $attributes )`.
pub fn render_block_core_site_tagline(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let attributes = as_map(attributes);
    let site_tagline = rf_core::bloginfo::get_bloginfo(ctx, "description", "raw");
    if !rf_core::php::truthy(&Value::String(site_tagline.clone())) {
        return String::new();
    }

    let mut tag_name = "p".to_string();
    let align_class_name = if empty(&attributes, "textAlign") { String::new() } else { format!("has-text-align-{}", s(&attributes, "textAlign")) };
    let wrapper_attributes = wrapper(ctx, &[("class", &align_class_name)]);

    if let Some(level) = attributes.get("level").filter(|v| !v.is_null())
        && !is_int_zero(level)
    {
        tag_name = format!("h{}", intval(level));
    }

    format!("<{tag_name} {wrapper_attributes}>{site_tagline}</{tag_name}>")
}

/// `render_block_core_site_logo( $attributes )`.
pub fn render_block_core_site_logo(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    let attributes = as_map(attributes);
    let width = attributes.get("width").cloned().unwrap_or(Value::Null);

    // The `$adjust_width_height_filter` closure, added around get_custom_logo().
    const FILTER_ID: &str = "render_block_core_site_logo:adjust_width_height";
    {
        let width = width.clone();
        add_filter(ctx, "wp_get_attachment_image_src", FILTER_ID, 10, move |_ctx, image, _args| {
            if rf_blocks::php_json::php_empty(&width) || rf_blocks::php_json::php_empty(&image) {
                return image;
            }
            let Some(arr) = image.as_array() else { return image };
            let w = arr.get(1).cloned().unwrap_or(Value::Null);
            let h = arr.get(2).cloned().unwrap_or(Value::Null);
            if !rf_core::php::truthy(&w) || !rf_core::php::truthy(&h) {
                return image;
            }
            let fw = to_float(&width);
            let height = fw / (to_float(&w) / to_float(&h));
            json!([arr.first().cloned().unwrap_or(Value::Null), intval(&width), height as i64])
        });
    }
    let custom_logo = rf_theme::get_custom_logo(ctx, 0);
    remove_filter(ctx, "wp_get_attachment_image_src", FILTER_ID, Some(10));

    if custom_logo.is_empty() {
        return String::new(); // Return early if no custom logo is set, avoiding extraneous wrapper div.
    }

    let is_link = truthy(&attributes, "isLink");
    let mut custom_logo = custom_logo;
    if !is_link {
        // Remove the link.
        static LINK: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)<a.*?>(.*?)</a>").unwrap());
        custom_logo = LINK.replace_all(&custom_logo, "${1}").into_owned();
    }

    if is_link && s(&attributes, "linkTarget") == "_blank" {
        // Add the link target after the rel="home".
        // Add an aria-label for informing that the page opens in a new tab.
        let mut processor = rf_html::TagProcessor::new(custom_logo.clone());
        processor.next_tag("a");
        if processor.get_attribute_str("rel").as_deref() == Some("home") {
            processor.set_attribute_ctx(ctx, "aria-label", t(ctx, "(Home link, opens in a new tab)"));
            processor.set_attribute_ctx(ctx, "target", s(&attributes, "linkTarget"));
        }
        custom_logo = processor.get_updated_html();
    }

    let mut classnames: Vec<&str> = Vec::new();
    if rf_blocks::php_json::php_empty(&width) {
        classnames.push("is-default-size");
    }

    let wrapper_attributes = wrapper(ctx, &[("class", &classnames.join(" "))]);
    format!("<div {wrapper_attributes}>{custom_logo}</div>")
}

fn to_float(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::String(s) => rf_core::php::floatval(s),
        _ => 0.0,
    }
}

/// `register_block_core_site_logo_setting()` (`rest_api_init`).
pub fn register_block_core_site_logo_setting(ctx: &Ctx) {
    rf_core::options::register_setting(
        ctx,
        "general",
        "site_logo",
        json!({
            "show_in_rest": {"name": "site_logo"},
            "type": "integer",
            "label": t(ctx, "Logo"),
            "description": t(ctx, "Site logo."),
        }),
    );
}

/// `register_block_core_site_icon_setting()` (`rest_api_init`).
pub fn register_block_core_site_icon_setting(ctx: &Ctx) {
    rf_core::options::register_setting(
        ctx,
        "general",
        "site_icon",
        json!({
            "show_in_rest": true,
            "type": "integer",
            "label": t(ctx, "Icon"),
            "description": t(ctx, "Site icon."),
        }),
    );
}

/// `_override_custom_logo_theme_mod( $custom_logo )` (`theme_mod_custom_logo`).
pub fn _override_custom_logo_theme_mod(ctx: &Ctx, custom_logo: Value) -> Value {
    let site_logo = get_option(ctx, "site_logo");
    if site_logo == Value::Bool(false) { custom_logo } else { site_logo }
}

/// `_sync_custom_logo_to_site_logo( $value )` (`pre_set_theme_mod_custom_logo`).
pub fn _sync_custom_logo_to_site_logo(ctx: &Ctx, value: Value) -> Value {
    if rf_blocks::php_json::php_empty(&value) {
        let _ = delete_option(ctx, "site_logo");
    } else {
        let _ = update_option(ctx, "site_logo", value.clone(), None);
    }
    value
}

/// `global $_ignore_site_logo_changes`.
#[derive(Default)]
struct IgnoreSiteLogoChanges(bool);

fn ignoring(ctx: &Ctx) -> bool {
    ctx.st::<IgnoreSiteLogoChanges>().borrow().0
}

/// `_delete_site_logo_on_remove_custom_logo( $old_value, $value )`.
pub fn _delete_site_logo_on_remove_custom_logo(ctx: &Ctx, old_value: &Value, value: &Value) {
    if ignoring(ctx) {
        return;
    }
    // If the custom_logo is being unset, it's being removed from theme mods.
    let isset = |v: &Value| v.get("custom_logo").is_some_and(|x| !x.is_null());
    if isset(old_value) && !isset(value) {
        let _ = delete_option(ctx, "site_logo");
    }
}

/// `_delete_site_logo_on_remove_theme_mods()`.
pub fn _delete_site_logo_on_remove_theme_mods(ctx: &Ctx) {
    if ignoring(ctx) {
        return;
    }
    if rf_theme::get_theme_support(ctx, "custom-logo") != Value::Bool(false) {
        let _ = delete_option(ctx, "site_logo");
    }
}

/// `_delete_site_logo_on_remove_custom_logo_on_setup_theme()` (`setup_theme`, 11).
pub fn _delete_site_logo_on_remove_custom_logo_on_setup_theme(ctx: &Ctx) {
    let theme = to_php_string(&get_option(ctx, "stylesheet"));
    add_action(ctx, &format!("update_option_theme_mods_{theme}"), "_delete_site_logo_on_remove_custom_logo", 10, |ctx, args| {
        let old = args.first().cloned().unwrap_or(Value::Null);
        let new = args.get(1).cloned().unwrap_or(Value::Null);
        _delete_site_logo_on_remove_custom_logo(ctx, &old, &new);
    });
    add_action(ctx, &format!("delete_option_theme_mods_{theme}"), "_delete_site_logo_on_remove_theme_mods", 10, |ctx, _| {
        _delete_site_logo_on_remove_theme_mods(ctx);
    });
}

/// `_delete_custom_logo_on_remove_site_logo()` (`delete_option_site_logo`).
pub fn _delete_custom_logo_on_remove_site_logo(ctx: &Ctx) {
    // Prevent _delete_site_logo_on_remove_custom_logo and
    // _delete_site_logo_on_remove_theme_mods from firing and causing an infinite loop.
    ctx.st::<IgnoreSiteLogoChanges>().borrow_mut().0 = true;
    // Remove the custom logo.
    let _ = rf_theme::remove_theme_mod(ctx, "custom_logo");
    ctx.st::<IgnoreSiteLogoChanges>().borrow_mut().0 = false;
}

/// Installs the site-logo.php hooks.
pub(crate) fn register_hooks(b: &mut AppBuilder) {
    b.hooks.add_action("rest_api_init", "register_block_core_site_logo_setting", 10, |ctx, _| register_block_core_site_logo_setting(ctx));
    b.hooks.add_action("rest_api_init", "register_block_core_site_icon_setting", 10, |ctx, _| register_block_core_site_icon_setting(ctx));
    b.hooks.add_filter("theme_mod_custom_logo", "_override_custom_logo_theme_mod", 10, |ctx, v, _| _override_custom_logo_theme_mod(ctx, v));
    b.hooks.add_filter("pre_set_theme_mod_custom_logo", "_sync_custom_logo_to_site_logo", 10, |ctx, v, _| _sync_custom_logo_to_site_logo(ctx, v));
    b.hooks.add_action("setup_theme", "_delete_site_logo_on_remove_custom_logo_on_setup_theme", 11, |ctx, _| {
        _delete_site_logo_on_remove_custom_logo_on_setup_theme(ctx)
    });
    b.hooks.add_action("delete_option_site_logo", "_delete_custom_logo_on_remove_site_logo", 10, |ctx, _| _delete_custom_logo_on_remove_site_logo(ctx));
}
