//! WordPress.org API clients used by the controllers (`plugins_api()` of
//! wp-admin/includes/plugin-install.php), through rf-core's HTTP API (so
//! `WP_HTTP_BLOCK_EXTERNAL`, `pre_http_request` ... behave like WordPress).

use crate::base::tr;
use rf_core::hooks::apply_filters;
use rf_core::http_api::{HttpArgs, wp_remote_get};
use rf_core::php::truthy;
use rf_core::{Ctx, Map, Value, WpError, json};

/// `wp_get_wp_version()`.
pub fn wp_version() -> &'static str {
    rf_core::WP_VERSION
}

/// `plugins_api( $action, $args )`: `Ok(result)` (decoded JSON object) or the
/// `plugins_api_failed` error.
pub fn plugins_api(ctx: &Ctx, action: &str, args: Map<String, Value>) -> Result<Value, WpError> {
    let mut args = args;
    if action == "query_plugins" && !args.contains_key("per_page") {
        args.insert("per_page".into(), json!(24));
    }
    if !args.contains_key("locale") {
        let uid = ctx.current_user_id();
        args.insert("locale".into(), json!(rf_l10n::get_user_locale(ctx, uid)));
    }
    if !args.contains_key("wp_version") {
        args.insert("wp_version".into(), json!(&wp_version()[..3]));
    }
    let args = apply_filters(ctx, "plugins_api_args", Value::Object(args), &[json!(action)]);
    let res = apply_filters(ctx, "plugins_api", Value::Bool(false), &[json!(action), args.clone()]);
    let res = if res == Value::Bool(false) {
        let http_url = rf_core::util::add_query_arg_values(
            &[("action", Some(json!(action))), ("request", Some(bool_to_int(&args)))],
            "http://api.wordpress.org/plugins/info/1.2/",
        );
        let url = format!("https{}", &http_url[4..]);
        let http_args = || HttpArgs {
            timeout: Some(15.0),
            user_agent: Some(format!("WordPress/{}; {}", wp_version(), rf_core::links::home_url(ctx, "/"))),
            ..HttpArgs::default()
        };
        let mut request = wp_remote_get(ctx, &url, http_args());
        if request.is_err() {
            request = wp_remote_get(ctx, &http_url, http_args());
        }
        match request {
            Err(e) => Err(plugins_api_failed(ctx, Value::String(e.get_error_message().to_string()))),
            Ok(resp) => {
                let body = resp.body_str();
                match serde_json::from_str::<Value>(&body) {
                    Ok(Value::Object(m)) => {
                        if let Some(e) = m.get("error") {
                            Err(WpError::new("plugins_api_failed", rf_core::php::to_php_string(e)))
                        } else {
                            Ok(Value::Object(m))
                        }
                    }
                    Ok(Value::Null) | Err(_) => Err(plugins_api_failed(ctx, Value::String(body))),
                    Ok(v) => Ok(v),
                }
            }
        }
    } else if let Some(e) = WpError::from_value(&res) {
        Err(e)
    } else {
        let mut res = res;
        if let Value::Object(m) = &mut res {
            m.insert("external".into(), Value::Bool(true));
        }
        Ok(res)
    };
    let as_value = match &res {
        Ok(v) => v.clone(),
        Err(e) => e.to_value(),
    };
    if !rf_core::hooks::has_filter(ctx, "plugins_api_result") {
        return res;
    }
    let filtered = apply_filters(ctx, "plugins_api_result", as_value, &[json!(action), args]);
    match WpError::from_value(&filtered) {
        Some(e) => Err(e),
        None => Ok(filtered),
    }
}

fn plugins_api_failed(ctx: &Ctx, data: Value) -> WpError {
    let msg = rf_rest::util::sprintf(
        &tr(
            ctx,
            "An unexpected error occurred. Something may be wrong with WordPress.org or this server&#8217;s configuration. If you continue to have problems, please try the <a href=\"%s\">support forums</a>.",
        ),
        &[&tr(ctx, "https://wordpress.org/support/forums/")],
    );
    WpError::with_data("plugins_api_failed", msg, data)
}

/// `http_build_query()` encodes booleans as `0` / `1`.
fn bool_to_int(v: &Value) -> Value {
    match v {
        Value::Bool(b) => json!(if *b { 1 } else { 0 }),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), bool_to_int(v))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(bool_to_int).collect()),
        other => other.clone(),
    }
}

/// `is_wp_error()` on a hook value.
pub fn is_error_value(v: &Value) -> bool {
    WpError::from_value(v).is_some() && truthy(v)
}
