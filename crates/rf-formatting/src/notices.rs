//! `wp_get_admin_notice()` / `wp_admin_notice()` (functions.php): the one implementation
//! shared by wp-login.php (rf-login), the admin screens (rf-admin) and the async upload
//! responses (rf-media).

use crate::escape::esc_attr;
use crate::phpfn::trim;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Value, json};

/// `wp_get_admin_notice( $message, $args )` (filters `wp_admin_notice_args` and
/// `wp_admin_notice_markup`). `args` is the PHP `$args` array (`type`, `dismissible`, `id`,
/// `additional_classes`, `attributes`, `paragraph_wrap`).
pub fn wp_get_admin_notice(ctx: &Ctx, message: &str, args: &Value) -> String {
    let defaults = json!({
        "type": "",
        "dismissible": false,
        "id": "",
        "additional_classes": [],
        "attributes": [],
        "paragraph_wrap": true,
    });
    let args = rf_core::util::wp_parse_args(args, &defaults);
    let args = apply_filters(ctx, "wp_admin_notice_args", args, &[json!(message)]);
    let mut id = String::new();
    let mut classes = String::from("notice");
    let mut attributes = String::new();
    if let Some(Value::String(i)) = args.get("id") {
        let t = trim(i);
        if !t.is_empty() {
            id = format!("id=\"{t}\" ");
        }
    }
    if let Some(Value::String(t)) = args.get("type") {
        let t = trim(t);
        if t.contains(' ') {
            tracing::debug!("_doing_it_wrong: wp_get_admin_notice(): The <code>type</code> key must be a string without spaces.");
        }
        if !t.is_empty() {
            classes.push_str(" notice-");
            classes.push_str(t);
        }
    }
    if args.get("dismissible") == Some(&Value::Bool(true)) {
        classes.push_str(" is-dismissible");
    }
    // `is_array( $x ) && ! empty( $x )`: a list or a map, iterated with its keys.
    let items = |v: Option<&Value>| -> Option<Vec<(String, Value)>> {
        match v {
            Some(Value::Array(a)) if !a.is_empty() => Some(a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect()),
            Some(Value::Object(m)) if !m.is_empty() => Some(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
            _ => None,
        }
    };
    if let Some(list) = items(args.get("additional_classes")) {
        classes.push(' ');
        classes.push_str(&list.iter().map(|(_, v)| to_php_string(v)).collect::<Vec<_>>().join(" "));
    }
    if let Some(list) = items(args.get("attributes")) {
        for (attr, val) in list {
            match val {
                Value::Bool(b) => {
                    if b {
                        attributes.push(' ');
                        attributes.push_str(&attr);
                    }
                }
                v if attr.parse::<i64>().is_ok() => {
                    attributes.push(' ');
                    attributes.push_str(&esc_attr(ctx, trim(&to_php_string(&v))));
                }
                v if truthy(&v) => {
                    attributes.push_str(&format!(" {attr}=\"{}\"", esc_attr(ctx, trim(&to_php_string(&v)))));
                }
                _ => {}
            }
        }
    }
    let message = if args.get("paragraph_wrap") != Some(&Value::Bool(false)) { format!("<p>{message}</p>") } else { message.to_string() };
    let markup = format!("<div {id}class=\"{classes}\"{attributes}>{message}</div>");
    // `$message` here is the (possibly) wrapped message, like PHP.
    apply_filters_str(ctx, "wp_admin_notice_markup", markup, &[json!(message), args])
}

/// `wp_admin_notice( $message, $args )`: fires `wp_admin_notice` and echoes the notice
/// through `wp_kses_post()`.
pub fn wp_admin_notice(ctx: &Ctx, message: &str, args: &Value) {
    do_action(ctx, "wp_admin_notice", &[json!(message), args.clone()]);
    let html = wp_get_admin_notice(ctx, message, args);
    ctx.echo(&crate::kses::wp_kses_post(ctx, &html));
}
