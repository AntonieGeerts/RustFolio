//! `WP_oEmbed_Controller` (class-wp-oembed-controller.php) and the REST parts of
//! embed.php (`wp_oembed_register_route()`, `get_oembed_response_data()`,
//! `_oembed_rest_pre_serve_request()`).
//!
//! The HTML of the embed (`get_oembed_response_data_rich`, a default `oembed_response_data`
//! filter) and the proxy (`WP_oEmbed`) belong to rf-media: they are reached through the
//! `oembed_response_data` / `oembed_proxy` slots of [`crate::bridges::RestBridges`].

use crate::controller::rest_error;
use crate::request::RestRequest;
use crate::response::RestResponse;
use crate::server::{READABLE, RestEndpoint, RouteArgs};
use crate::util::tr;
use rf_core::hooks::{apply_filters, apply_filters_i64};
use rf_core::php::to_php_string;
use rf_core::{Ctx, RfResult, Value, json};
use rf_models::capabilities::current_user_can;

/// `wp_oembed_register_route()` → `WP_oEmbed_Controller::register_routes()`.
pub fn wp_oembed_register_route(ctx: &Ctx) {
    let maxwidth = apply_filters_i64(ctx, "oembed_default_width", 600, &[]);
    let embed = RestEndpoint::new(READABLE)
        .callback(get_item)
        .permission(|_, _| Ok(true))
        .args_value(json!({
            "url": {"description": tr(ctx, "The URL of the resource for which to fetch oEmbed data."), "required": true, "type": "string", "format": "uri"},
            "format": {"default": "json", "sanitize_callback": "wp_oembed_ensure_format"},
            "maxwidth": {"default": maxwidth, "sanitize_callback": "absint"}
        }));
    crate::api::register_rest_route(
        ctx,
        "oembed/1.0",
        "/embed",
        RouteArgs::new(vec![embed]),
        false,
    );
    let proxy = RestEndpoint::new(READABLE)
        .callback(get_proxy_item)
        .permission(|ctx, _| {
            if !current_user_can(ctx, "edit_posts", &[]) {
                return rest_error(
                    "rest_forbidden",
                    tr(ctx, "Sorry, you are not allowed to make proxied oEmbed requests."),
                    crate::api::rest_authorization_required_code(ctx),
                );
            }
            Ok(true)
        })
        .args_value(json!({
            "url": {"description": tr(ctx, "The URL of the resource for which to fetch oEmbed data."), "required": true, "type": "string", "format": "uri"},
            "format": {"description": tr(ctx, "The oEmbed format to use."), "type": "string", "default": "json", "enum": ["json", "xml"]},
            "maxwidth": {"description": tr(ctx, "The maximum width of the embed frame in pixels."), "type": "integer", "default": maxwidth, "sanitize_callback": "absint"},
            "maxheight": {"description": tr(ctx, "The maximum height of the embed frame in pixels."), "type": "integer", "sanitize_callback": "absint"},
            "discover": {"description": tr(ctx, "Whether to perform an oEmbed discovery request for unsanctioned providers."), "type": "boolean", "default": true}
        }));
    crate::api::register_rest_route(
        ctx,
        "oembed/1.0",
        "/proxy",
        RouteArgs::new(vec![proxy]),
        false,
    );
}

/// `wp_oembed_ensure_format( $format )`.
pub fn wp_oembed_ensure_format(format: &Value) -> Value {
    match format.as_str() {
        Some(f @ ("json" | "xml")) => json!(f),
        _ => json!("json"),
    }
}

/// `get_oembed_response_data( $post, $width )`: `None` = false.
pub fn get_oembed_response_data(ctx: &Ctx, post_id: u64, width: i64) -> RfResult<Option<Value>> {
    let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
        return Ok(None);
    };
    if !rf_models::posts::is_post_publicly_viewable(ctx, post.id)?
        || !rf_models::posts::is_post_embeddable(ctx, post.id)?
    {
        return Ok(None);
    }
    let width = width.max(0);
    if let Some(f) = ctx
        .reg::<crate::bridges::RestBridges>()
        .and_then(|b| b.oembed_response_data.clone())
    {
        let v = f(ctx, &post, width);
        return Ok(if rf_core::php::truthy(&v) {
            Some(v)
        } else {
            None
        });
    }
    let mm = apply_filters(
        ctx,
        "oembed_min_max_width",
        json!({"min": 200, "max": 600}),
        &[],
    );
    let min = mm.get("min").map(crate::util::int).unwrap_or(200);
    let max = mm.get("max").map(crate::util::int).unwrap_or(600);
    let width = width.clamp(min.min(max), max.max(min));
    let height = ((width as f64 / 16.0 * 9.0).ceil() as i64).max(200);
    let name = rf_core::options::get_option_str(ctx, "blogname");
    let home = rf_core::links::home_url(ctx, "");
    let mut data = json!({
        "version": "1.0",
        "provider_name": name,
        "provider_url": home,
        "author_name": name,
        "author_url": home,
        "title": crate::bridges::get_the_title(ctx, &post),
        "type": "link",
    });
    if let Some(author) = rf_models::users::get_userdata(ctx, post.post_author)? {
        data["author_name"] = json!(author.display_name);
        data["author_url"] = json!(crate::bridges::get_author_posts_url(ctx, author.id));
    }
    let v = apply_filters(
        ctx,
        "oembed_response_data",
        data,
        &[
            crate::util::post_hook_value(&post),
            json!(width),
            json!(height),
        ],
    );
    Ok(if rf_core::php::truthy(&v) {
        Some(v)
    } else {
        None
    })
}

/// `WP_oEmbed_Controller::get_item( $request )`.
pub fn get_item(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let url = request.param_str("url");
    let mut post_id = crate::bridges::url_to_postid(ctx, &url);
    post_id = crate::util::absint(&apply_filters(
        ctx,
        "oembed_request_post_id",
        json!(post_id),
        &[json!(url)],
    ));
    let width = crate::util::int(&request.get_param("maxwidth"));
    match get_oembed_response_data(ctx, post_id, width)? {
        Some(d) => Ok(RestResponse::new(d)),
        None => rest_error("oembed_invalid_url", "Not Found".into(), 404),
    }
}

/// `WP_oEmbed_Controller::get_proxy_item( $request )` (through the `oembed_proxy` slot).
pub fn get_proxy_item(ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
    let mut args = request.get_params(ctx);
    args.shift_remove("_wpnonce");
    let key = format!(
        "oembed_{}",
        crate::util::md5_hex(&rf_core::php::serialize(&Value::Object(args.clone())))
    );
    let cached = rf_core::options::get_transient(ctx, &key);
    if rf_core::php::truthy(&cached) {
        let mut c = cached;
        if let Value::Object(m) = &mut c {
            m.shift_remove("scripts");
        }
        return Ok(RestResponse::new(c));
    }
    match ctx
        .reg::<crate::bridges::RestBridges>()
        .and_then(|b| b.oembed_proxy.clone())
    {
        Some(f) => match f(ctx, &args)? {
            Ok(data) => {
                let ttl = apply_filters_i64(
                    ctx,
                    "rest_oembed_ttl",
                    86400,
                    &[
                        json!(to_php_string(&request.get_param("url"))),
                        Value::Object(args),
                    ],
                );
                rf_core::options::set_transient(ctx, &key, data.clone(), ttl)?;
                Ok(RestResponse::new(data))
            }
            Err(e) => crate::controller::wp_err(e),
        },
        None => rest_error("oembed_invalid_url", "Not Found".into(), 404),
    }
}

/// `_oembed_create_xml( $data )`.
pub fn oembed_create_xml(ctx: &Ctx, data: &Value) -> Option<String> {
    fn node(ctx: &Ctx, out: &mut String, key: &str, v: &Value) {
        let key = if crate::util::is_numeric(&json!(key)) {
            "oembed"
        } else {
            key
        };
        match v {
            Value::Object(_) | Value::Array(_) => {
                let items: Vec<(String, Value)> = match v {
                    Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
                    Value::Array(a) => a
                        .iter()
                        .enumerate()
                        .map(|(i, x)| (i.to_string(), x.clone()))
                        .collect(),
                    _ => vec![],
                };
                if items.is_empty() {
                    out.push_str(&format!("<{key}/>"));
                    return;
                }
                out.push_str(&format!("<{key}>"));
                for (k, x) in items {
                    node(ctx, out, &k, &x);
                }
                out.push_str(&format!("</{key}>"));
            }
            other => {
                // addChild( $key, esc_html( $value ) ) on a document without an encoding
                // declaration: libxml resolves the references and asXML() writes ASCII.
                let s = rf_formatting::libxml::simplexml_text(
                    &rf_formatting::escape::esc_html(ctx, &to_php_string(other)),
                    true,
                );
                if s.is_empty() {
                    out.push_str(&format!("<{key}/>"));
                } else {
                    out.push_str(&format!("<{key}>{s}</{key}>"));
                }
            }
        }
    }
    let Value::Object(m) = data else { return None };
    if m.is_empty() {
        return None;
    }
    let mut out = String::from("<?xml version=\"1.0\"?>\n<oembed>");
    for (k, v) in m {
        node(ctx, &mut out, k, v);
    }
    out.push_str("</oembed>\n");
    Some(out)
}

/// `_oembed_rest_pre_serve_request( $served, $result, $request, $server )` on Values.
pub fn oembed_rest_pre_serve_request(ctx: &Ctx, served: Value, args: &[Value]) -> Value {
    let (Some(result), Some(request)) = (args.first(), args.get(1)) else {
        return served;
    };
    if request.get("route").and_then(Value::as_str) != Some("/oembed/1.0/embed")
        || request.get("method").and_then(Value::as_str) != Some("GET")
    {
        return served;
    }
    if request.pointer("/params/format").and_then(Value::as_str) != Some("xml") {
        return served;
    }
    let data = result.get("data").cloned().unwrap_or(Value::Null);
    match oembed_create_xml(ctx, &data) {
        Some(xml) => {
            let charset = rf_core::options::get_option_str(ctx, "blog_charset");
            ctx.header("Content-Type", &format!("text/xml; charset={charset}"));
            ctx.echo(&xml);
            Value::Bool(true)
        }
        None => {
            ctx.status(501);
            ctx.echo("Not Implemented");
            Value::Bool(true)
        }
    }
}
