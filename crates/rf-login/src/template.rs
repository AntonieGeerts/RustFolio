//! Template helpers from `general-template.php`, `functions.php` and `link-template.php`
//! used by the entry scripts: admin notices, tooltips/toggletips, the privacy policy link,
//! resource hints, referrer/frame headers.

use crate::bridges::bridges;
use crate::util::{__, echo, esc_attr, esc_html, esc_url, sprintf};
use rf_core::hooks::apply_filters_str;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, Value, json};

// ---------------------------------------------------------------------------------------
// Admin notices (functions.php).
// ---------------------------------------------------------------------------------------

/// `wp_get_admin_notice( $message, $args )` (filters `wp_admin_notice_args`,
/// `wp_admin_notice_markup`): rf-formatting's shared implementation.
pub fn wp_get_admin_notice(ctx: &Ctx, message: &str, args: &Value) -> String {
    rf_formatting::notices::wp_get_admin_notice(ctx, message, args)
}

/// `wp_admin_notice( $message, $args )`: fires `wp_admin_notice` and echoes the notice
/// through `wp_kses_post()` (rf-formatting's shared implementation).
pub fn wp_admin_notice(ctx: &Ctx, message: &str, args: &Value) {
    rf_formatting::notices::wp_admin_notice(ctx, message, args)
}

// ---------------------------------------------------------------------------------------
// Tooltips (general-template.php, 7.1).
// ---------------------------------------------------------------------------------------

/// `wp_unique_id( $prefix )` — the shared per-request counter of rf-core.
pub fn wp_unique_id(ctx: &Ctx, prefix: &str) -> String {
    rf_core::util::wp_unique_id(ctx, prefix)
}

/// `wp_get_toggletip( $content, $args )`.
pub fn wp_get_toggletip(ctx: &Ctx, content: &str, args: &Value) -> String {
    let mut a = match args {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    a.insert("type".into(), json!("toggletip"));
    wp_get_tooltip_helper(ctx, content, &Value::Object(a))
}

/// `wp_get_tooltip( $content, $args )`.
pub fn wp_get_tooltip(ctx: &Ctx, content: &str, args: &Value) -> String {
    let mut a = match args {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    a.insert("type".into(), json!("tooltip"));
    wp_get_tooltip_helper(ctx, content, &Value::Object(a))
}

/// `wp_get_tooltip_helper( $content, $args )`.
pub fn wp_get_tooltip_helper(ctx: &Ctx, content: &str, args: &Value) -> String {
    let content = content.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
    if content.is_empty() {
        return String::new();
    }
    let default_id = wp_unique_id(ctx, "wp-tooltip-");
    let defaults = json!({
        "id": default_id,
        "button": "",
        "label": __(ctx, "Help"),
        "close_label": __(ctx, "Close"),
        "icon": "dashicons-editor-help",
        "class": "",
        "type": "tooltip",
    });
    let args = rf_core::util::wp_parse_args(args, &defaults);
    let s = |k: &str| args.get(k).map(to_php_string).unwrap_or_default();
    let is_tooltip = s("type") == "tooltip";
    let mut classes = if is_tooltip { "wp-tooltip wp-is-tooltip".to_string() } else { "wp-tooltip wp-is-toggletip".to_string() };
    if !s("class").is_empty() {
        classes.push(' ');
        classes.push_str(&s("class"));
    }
    let icon = if truthy(args.get("icon").unwrap_or(&Value::Null)) {
        s("icon").trim().to_string()
    } else {
        "dashicons-editor-help".to_string()
    };
    let id = if truthy(args.get("id").unwrap_or(&Value::Null)) { s("id") } else { default_id };
    let label = if is_tooltip { rf_formatting::text::wp_strip_all_tags(content, true) } else { s("label") };
    let default_button = "<button type=\"button\"><span></span></button>";
    let has_button = truthy(args.get("button").unwrap_or(&Value::Null));
    let mut is_default = !has_button;
    let button = if has_button { s("button") } else { default_button.to_string() };

    let mut tag: Option<&str> = None;
    let mut p = rf_html::TagProcessor::new(button.clone());
    if p.next_tag("button") {
        tag = Some("button");
    } else {
        p = rf_html::TagProcessor::new(button.clone());
        if is_tooltip && p.next_tag("a") {
            tag = Some("a");
        }
    }
    let tag = match tag {
        Some(t) => t,
        None => {
            is_default = true;
            p = rf_html::TagProcessor::new(default_button);
            p.next_tag("button");
            "button"
        }
    };
    if p.get_attribute("aria-label").is_none() {
        p.set_attribute("aria-label", label.as_str());
    }
    p.add_class("wp-tooltip__toggle");
    if tag == "button" && !is_tooltip {
        p.set_attribute("popovertarget", id.as_str());
        p.set_attribute("aria-haspopup", "dialog");
    }
    if is_default && p.next_tag("span") {
        p.set_attribute("class", format!("dashicons {icon}"));
        p.set_attribute("aria-hidden", "true");
    }
    let button = p.get_updated_html();
    if is_tooltip {
        format!(
            "<span class=\"{}\">\n\t\t\t\t{}\n\t\t\t\t<span popover=\"hint\" id=\"{}\" class=\"wp-tooltip__bubble\" role=\"tooltip\"><span id=\"{}-text\" class=\"wp-tooltip__text\">{}</span></span></span>",
            esc_attr(ctx, &classes),
            button,
            esc_attr(ctx, &id),
            esc_attr(ctx, &id),
            esc_html(ctx, content)
        )
    } else {
        format!(
            "<span class=\"{}\">\n\t\t\t\t{}\n\t\t\t\t<span popover=\"auto\" id=\"{}\" class=\"wp-tooltip__bubble\" role=\"dialog\" aria-label=\"{}\" tabindex=\"-1\" autofocus><span id=\"{}-text\" class=\"wp-tooltip__text\">{}</span><button type=\"button\" class=\"wp-tooltip__close\" popovertarget=\"{}\" popovertargetaction=\"hide\" aria-label=\"{}\"><span class=\"dashicons dashicons-no-alt\" aria-hidden=\"true\"></span></button></span></span>",
            esc_attr(ctx, &classes),
            button,
            esc_attr(ctx, &id),
            esc_attr(ctx, &label),
            esc_attr(ctx, &id),
            esc_html(ctx, content),
            esc_attr(ctx, &id),
            esc_attr(ctx, &s("close_label"))
        )
    }
}

// ---------------------------------------------------------------------------------------
// Privacy policy link (link-template.php).
// ---------------------------------------------------------------------------------------

/// `get_the_title( $post_id )` through the bridge, else the local port.
pub fn get_the_title(ctx: &Ctx, post_id: u64) -> String {
    if let Some(f) = bridges(ctx).get_the_title {
        return f(ctx, post_id);
    }
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten();
    let mut title = post.as_ref().map(|p| p.post_title.clone()).unwrap_or_default();
    let id = post.as_ref().map(|p| p.id).unwrap_or(0);
    if !ctx.is_admin()
        && let Some(p) = &post {
            if !p.post_password.is_empty() {
                let fmt = apply_filters_str(ctx, "protected_title_format", __(ctx, "Protected: %s"), &[p.to_value()]);
                title = sprintf(&fmt, &[&title]);
            } else if p.post_status == "private" {
                let fmt = apply_filters_str(ctx, "private_title_format", __(ctx, "Private: %s"), &[p.to_value()]);
                title = sprintf(&fmt, &[&title]);
            }
        }
    apply_filters_str(ctx, "the_title", title, &[json!(id)])
}

/// `get_privacy_policy_url()` (filter `privacy_policy_url`).
pub fn get_privacy_policy_url(ctx: &Ctx) -> String {
    let mut url = String::new();
    let policy_page_id = rf_core::options::get_option_i64(ctx, "wp_page_for_privacy_policy");
    if policy_page_id > 0 {
        let id = policy_page_id as u64;
        if rf_models::posts::get_post_status(ctx, id).ok().flatten().as_deref() == Some("publish")
            && let Ok(Some(post)) = rf_models::posts::get_post(ctx, id) {
                url = rf_models::posts::insert::get_permalink(ctx, &post).unwrap_or_default();
            }
    }
    apply_filters_str(ctx, "privacy_policy_url", url, &[json!(policy_page_id)])
}

/// `get_the_privacy_policy_link( $before, $after )` (filter `the_privacy_policy_link`).
pub fn get_the_privacy_policy_link(ctx: &Ctx, before: &str, after: &str) -> String {
    let mut link = String::new();
    let url = get_privacy_policy_url(ctx);
    let policy_page_id = rf_core::options::get_option_i64(ctx, "wp_page_for_privacy_policy");
    let page_title = if policy_page_id != 0 { get_the_title(ctx, policy_page_id.max(0) as u64) } else { String::new() };
    if !url.is_empty() && !page_title.is_empty() {
        link = format!(
            "<a class=\"privacy-policy-link\" href=\"{}\" rel=\"privacy-policy\">{}</a>",
            esc_url(ctx, &url),
            esc_html(ctx, &page_title)
        );
    }
    let link = apply_filters_str(ctx, "the_privacy_policy_link", link, &[json!(url)]);
    if !link.is_empty() {
        return format!("{before}{link}{after}");
    }
    String::new()
}

/// `the_privacy_policy_link( $before, $after )`.
pub fn the_privacy_policy_link(ctx: &Ctx, before: &str, after: &str) {
    echo(ctx, &get_the_privacy_policy_link(ctx, before, after));
}

// ---------------------------------------------------------------------------------------
// Head output and headers.
// ---------------------------------------------------------------------------------------

/// `wp_strict_cross_origin_referrer()`.
pub fn wp_strict_cross_origin_referrer(ctx: &Ctx) {
    echo(ctx, "\t<meta name='referrer' content='strict-origin-when-cross-origin' />\n\t");
}

/// `send_frame_options_header()` (rf-core's shared implementation).
pub fn send_frame_options_header(ctx: &Ctx) {
    rf_core::http_api::send_frame_options_header(ctx)
}

/// `wp_admin_headers()` (filter `admin_referrer_policy`).
pub fn wp_admin_headers(ctx: &Ctx) {
    rf_core::http_api::wp_admin_headers(ctx)
}

/// `wp_dependencies_unique_hosts()`.
pub fn wp_dependencies_unique_hosts(ctx: &Ctx) -> Vec<String> {
    let server_name = ctx.req.host.split(':').next().unwrap_or("").to_string();
    let mut hosts: Vec<String> = Vec::new();
    let mut srcs: Vec<String> = Vec::new();
    if rf_assets::scripts::wp_scripts_instantiated(ctx) {
        rf_assets::scripts::with_scripts(ctx, (), |s| {
            for h in &s.deps.queue {
                if let Some(d) = s.deps.registered.get(h) {
                    srcs.push(to_php_string(&d.src));
                }
            }
        });
    }
    if rf_assets::styles::wp_styles_instantiated(ctx) {
        rf_assets::styles::with_styles(ctx, (), |s| {
            for h in &s.deps.queue {
                if let Some(d) = s.deps.registered.get(h) {
                    srcs.push(to_php_string(&d.src));
                }
            }
        });
    }
    for src in srcs {
        if let Some(host) = rf_formatting::url::wp_parse_url(&src).and_then(|p| p.host)
            && !host.is_empty() && !hosts.contains(&host) && host != server_name {
                hosts.push(host);
            }
    }
    hosts
}

/// `wp_resource_hints()` (filter `wp_resource_hints`).
pub fn wp_resource_hints(ctx: &Ctx) {
    rf_assets::resource_hints::wp_resource_hints(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_core::testing::offline_app;

    #[test]
    fn admin_notice_markup() {
        let ctx = Ctx::cli(offline_app());
        let h = wp_get_admin_notice(&ctx, "Hi", &json!({"type": "info", "additional_classes": ["message"]}));
        assert_eq!(h, "<div class=\"notice notice-info message\"><p>Hi</p></div>");
        let h = wp_get_admin_notice(&ctx, "<p>E</p>", &json!({"type": "error", "id": "login_error", "paragraph_wrap": false}));
        assert_eq!(h, "<div id=\"login_error\" class=\"notice notice-error\"><p>E</p></div>");
    }

    #[test]
    fn toggletip_markup() {
        let ctx = Ctx::cli(offline_app());
        let h = wp_get_toggletip(&ctx, "Text \"q\"", &json!({"id": "x", "label": "Help"}));
        assert_eq!(
            h,
            "<span class=\"wp-tooltip wp-is-toggletip\">\n\t\t\t\t<button aria-haspopup=\"dialog\" aria-label=\"Help\" class=\"wp-tooltip__toggle\" popovertarget=\"x\" type=\"button\"><span aria-hidden=\"true\" class=\"dashicons dashicons-editor-help\"></span></button>\n\t\t\t\t<span popover=\"auto\" id=\"x\" class=\"wp-tooltip__bubble\" role=\"dialog\" aria-label=\"Help\" tabindex=\"-1\" autofocus><span id=\"x-text\" class=\"wp-tooltip__text\">Text &quot;q&quot;</span><button type=\"button\" class=\"wp-tooltip__close\" popovertarget=\"x\" popovertargetaction=\"hide\" aria-label=\"Close\"><span class=\"dashicons dashicons-no-alt\" aria-hidden=\"true\"></span></button></span></span>"
        );
    }
}
