//! `wp_resource_hints()` and `wp_dependencies_unique_hosts()` (general-template.php).
//!
//! Hooked by [`crate::register`] like WordPress' default filters: `wp_head` @2,
//! `login_head` @8, `customize_controls_print_styles` @1 and (outside the customizer
//! preview) `admin_print_styles` @1, all with the callback id `wp_resource_hints`.

use crate::esc::{esc_attr, esc_url, esc_url_protocols};
use rf_core::hooks::apply_filters;
use rf_core::php::to_php_string;
use rf_core::{Ctx, Map, Value, json};

/// `wp_dependencies_unique_hosts()`: the hosts of the queued scripts' and styles' sources,
/// without `$_SERVER['SERVER_NAME']`.
pub fn wp_dependencies_unique_hosts(ctx: &Ctx) -> Vec<String> {
    let server_name = ctx.req.host.split(':').next().unwrap_or("").to_string();
    let mut srcs: Vec<String> = Vec::new();
    let collect = |deps: &crate::dependencies::Dependencies, srcs: &mut Vec<String>| {
        for h in &deps.queue {
            if let Some(d) = deps.registered.get(h) {
                srcs.push(to_php_string(&d.src));
            }
        }
    };
    if crate::scripts::wp_scripts_instantiated(ctx) {
        crate::scripts::with_scripts(ctx, (), |s| collect(&s.deps, &mut srcs));
    }
    if crate::styles::wp_styles_instantiated(ctx) {
        crate::styles::with_styles(ctx, (), |s| collect(&s.deps, &mut srcs));
    }
    let mut hosts: Vec<String> = Vec::new();
    for src in srcs {
        let Some(host) = rf_themejson::util::wp_parse_url(&src).and_then(|p| p.host) else { continue };
        if !host.is_empty() && !hosts.contains(&host) && host != server_name {
            hosts.push(host);
        }
    }
    hosts
}

/// The `<link>` tags `wp_resource_hints()` prints (filter `wp_resource_hints`).
pub fn get_resource_hints(ctx: &Ctx) -> String {
    let hints: [(&str, Vec<Value>); 4] = [
        ("dns-prefetch", wp_dependencies_unique_hosts(ctx).into_iter().map(Value::String).collect()),
        ("preconnect", Vec::new()),
        ("prefetch", Vec::new()),
        ("prerender", Vec::new()),
    ];
    let mut out = String::new();
    for (relation_type, urls) in hints {
        let urls = apply_filters(ctx, "wp_resource_hints", Value::Array(urls), &[json!(relation_type)]);
        let items: Vec<Value> = match urls {
            Value::Array(a) => a,
            Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
            _ => Vec::new(),
        };
        let mut unique: indexmap::IndexMap<String, Map<String, Value>> = indexmap::IndexMap::new();
        for item in items {
            let (mut atts, url) = match &item {
                Value::Object(m) => match m.get("href").filter(|h| !h.is_null()) {
                    Some(h) => (m.clone(), to_php_string(h)),
                    None => continue,
                },
                Value::Array(_) => continue,
                v => (Map::new(), to_php_string(v)),
            };
            let mut url = esc_url_protocols(ctx, &url, &["http", "https"]);
            if url.is_empty() || url == "0" || unique.contains_key(&url) {
                continue;
            }
            if relation_type == "preconnect" || relation_type == "dns-prefetch" {
                let parsed = rf_themejson::util::wp_parse_url(&url);
                let host = parsed.as_ref().and_then(|p| p.host.clone()).unwrap_or_default();
                if host.is_empty() || host == "0" {
                    continue;
                }
                let scheme = parsed.and_then(|p| p.scheme).filter(|s| !s.is_empty() && s != "0");
                url = match scheme {
                    Some(scheme) if relation_type == "preconnect" => format!("{scheme}://{host}"),
                    _ => format!("//{host}"),
                };
            }
            atts.insert("rel".into(), json!(relation_type));
            atts.insert("href".into(), json!(url.clone()));
            unique.insert(url, atts);
        }
        for atts in unique.values() {
            let mut html = String::new();
            for (attr, value) in atts {
                let numeric = attr.parse::<i64>().is_ok();
                let scalar = matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_));
                if !scalar || (!["as", "crossorigin", "href", "pr", "rel", "type"].contains(&attr.as_str()) && !numeric) {
                    continue;
                }
                let v = to_php_string(value);
                let v = if attr == "href" { esc_url(ctx, &v) } else { esc_attr(&v) };
                if numeric {
                    html.push_str(&format!(" {v}"));
                } else {
                    html.push_str(&format!(" {attr}='{v}'"));
                }
            }
            out.push_str(&format!("<link {} />\n", html.trim()));
        }
    }
    out
}

/// `wp_resource_hints()`: echoes [`get_resource_hints`] (through `ctx.echo`).
pub fn wp_resource_hints(ctx: &Ctx) {
    let out = get_resource_hints(ctx);
    if !out.is_empty() {
        ctx.echo(&out);
    }
}
