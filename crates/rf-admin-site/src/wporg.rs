//! `plugins_api()` (wp-admin/includes/plugin-install.php) and `themes_api()`
//! (wp-admin/includes/theme.php) through rf-core's HTTP API, so `WP_HTTP_BLOCK_EXTERNAL`,
//! `pre_http_request` and the `*_api` / `*_api_args` / `*_api_result` filters behave like
//! WordPress. Without network access both return their `*_api_failed` error.

use crate::util::*;
use rf_core::hooks::apply_filters;
use rf_core::http_api::{HttpArgs, wp_remote_get};
use rf_core::{Ctx, Value, WpError, json};

/// `http_build_query()` encodes booleans as `0` / `1`.
fn bool_to_int(v: &Value) -> Value {
    match v {
        Value::Bool(b) => json!(i32::from(*b)),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), bool_to_int(v))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(bool_to_int).collect()),
        other => other.clone(),
    }
}

fn api_failed(ctx: &Ctx, code: &str, data: Option<Value>) -> WpError {
    let msg = sprintf(
        &__(ctx, "An unexpected error occurred. Something may be wrong with WordPress.org or this server&#8217;s configuration. If you continue to have problems, please try the <a href=\"%s\">support forums</a>."),
        &[&__(ctx, "https://wordpress.org/support/forums/")],
    );
    match data {
        Some(d) => WpError::with_data(code, msg, d),
        None => WpError::new(code, msg),
    }
}

/// The shared body of `plugins_api()` / `themes_api()`; `kind` is `plugins` or `themes`.
fn wporg_api(ctx: &Ctx, kind: &str, action: &str, args: Value) -> Result<Value, WpError> {
    let mut args = match args {
        Value::Object(m) => m,
        _ => Default::default(),
    };
    let query_action = if kind == "plugins" { "query_plugins" } else { "query_themes" };
    if action == query_action && !args.contains_key("per_page") {
        args.insert("per_page".into(), json!(24));
    }
    if !args.contains_key("locale") {
        args.insert("locale".into(), json!(rf_l10n::l10n::get_user_locale(ctx, 0)));
    }
    if !args.contains_key("wp_version") {
        args.insert("wp_version".into(), json!(&wp_version()[..3]));
    }
    let mut args_v = Value::Object(args);
    args_v["__class"] = json!("stdClass");
    let args_v = apply_filters(ctx, &format!("{kind}_api_args"), args_v, &[json!(action)]);
    let res = apply_filters(ctx, &format!("{kind}_api"), Value::Bool(false), &[json!(action), args_v.clone()]);
    let code = format!("{kind}_api_failed");
    let unset = if kind == "plugins" { res == Value::Bool(false) } else { !rf_core::php::truthy(&res) };
    let res: Result<Value, WpError> = if unset {
        let mut query = args_v.clone();
        if let Value::Object(m) = &mut query {
            m.remove("__class");
        }
        let http_url = rf_core::util::add_query_arg_values(&[("action", Some(json!(action))), ("request", Some(bool_to_int(&query)))], &format!("http://api.wordpress.org/{kind}/info/1.2/"));
        let url = format!("https{}", &http_url[4..]);
        let http_args = || HttpArgs { timeout: Some(15.0), user_agent: Some(format!("WordPress/{}; {}", wp_version(), home_url(ctx, "/"))), ..HttpArgs::default() };
        let mut request = wp_remote_get(ctx, &url, http_args());
        if request.is_err() {
            request = wp_remote_get(ctx, &http_url, http_args());
        }
        match request {
            Err(e) => Err(api_failed(ctx, &code, Some(json!(e.get_error_message())))),
            Ok(resp) => {
                let body = resp.body_str();
                match serde_json::from_str::<Value>(&body) {
                    Ok(Value::Object(m)) => match m.get("error") {
                        Some(err) => Err(WpError::new(code.as_str(), vs(err))),
                        None => Ok(Value::Object(m)),
                    },
                    Ok(Value::Null) | Err(_) => Err(api_failed(ctx, &code, Some(json!(body)))),
                    Ok(v) => Ok(v),
                }
            }
        }
    } else if let Some(e) = WpError::from_value(&res) {
        Err(e)
    } else {
        Ok(res)
    };
    let as_value = match &res {
        Ok(v) => v.clone(),
        Err(e) => e.to_value(),
    };
    let filtered = apply_filters(ctx, &format!("{kind}_api_result"), as_value, &[json!(action), args_v]);
    match WpError::from_value(&filtered) {
        Some(e) => Err(e),
        None => Ok(filtered),
    }
}

/// `plugins_api( $action, $args )`.
pub fn plugins_api(ctx: &Ctx, action: &str, args: Value) -> Result<Value, WpError> {
    wporg_api(ctx, "plugins", action, args)
}

/// `themes_api( $action, $args )`.
pub fn themes_api(ctx: &Ctx, action: &str, args: Value) -> Result<Value, WpError> {
    wporg_api(ctx, "themes", action, args)
}
