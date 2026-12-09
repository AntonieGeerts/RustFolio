//! `WP_REST_Response` / `WP_HTTP_Response` (class-wp-rest-response.php,
//! class-wp-http-response.php).

use crate::server::RestEndpoint;
use indexmap::IndexMap;
use rf_core::{Ctx, Map, Value, WpError, json};
use std::rc::Rc;

/// One link of a response (`$this->links[$rel][]`).
#[derive(Debug, Clone, PartialEq)]
pub struct RestLink {
    pub href: String,
    pub attributes: Map<String, Value>,
}

/// `WP_REST_Response`.
#[derive(Clone)]
pub struct RestResponse {
    /// `$data`.
    pub data: Value,
    /// `$status`.
    pub status: u16,
    /// `$headers` (values are PHP scalars: strings or ints such as `X-WP-Total`).
    pub headers: IndexMap<String, Value>,
    links: IndexMap<String, Vec<RestLink>>,
    matched_route: String,
    matched_handler: Option<Rc<RestEndpoint>>,
}

impl Default for RestResponse {
    fn default() -> Self {
        RestResponse::new(Value::Null)
    }
}

impl std::fmt::Debug for RestResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field("links", &self.links)
            .field("data", &self.data)
            .finish()
    }
}

impl RestResponse {
    /// `new WP_REST_Response( $data )`.
    pub fn new(data: Value) -> Self {
        RestResponse {
            data,
            status: 200,
            headers: IndexMap::new(),
            links: IndexMap::new(),
            matched_route: String::new(),
            matched_handler: None,
        }
    }
    /// `new WP_REST_Response( $data, $status )`.
    pub fn with_status(data: Value, status: u16) -> Self {
        let mut r = RestResponse::new(data);
        r.status = status;
        r
    }

    /// `get_data()`.
    pub fn get_data(&self) -> &Value {
        &self.data
    }
    /// `set_data()`.
    pub fn set_data(&mut self, data: Value) {
        self.data = data;
    }
    /// `get_status()`.
    pub fn get_status(&self) -> u16 {
        self.status
    }
    /// `set_status()`.
    pub fn set_status(&mut self, code: u16) {
        self.status = code;
    }
    /// `get_headers()`.
    pub fn get_headers(&self) -> &IndexMap<String, Value> {
        &self.headers
    }
    /// `set_headers()`.
    pub fn set_headers(&mut self, headers: IndexMap<String, Value>) {
        self.headers = headers;
    }
    /// `header( $key, $value, $replace )`.
    pub fn header(&mut self, key: &str, value: impl Into<Value>, replace: bool) {
        let value = value.into();
        match self.headers.get_mut(key) {
            Some(existing) if !replace => {
                let joined = format!(
                    "{}, {}",
                    rf_core::php::to_php_string(existing),
                    rf_core::php::to_php_string(&value)
                );
                *existing = Value::String(joined);
            }
            _ => {
                self.headers.insert(key.to_string(), value);
            }
        }
    }

    /// `add_link( $rel, $href, $attributes )`.
    pub fn add_link(&mut self, rel: &str, href: &str, attributes: Map<String, Value>) {
        let mut attributes = attributes;
        attributes.shift_remove("href");
        self.links
            .entry(rel.to_string())
            .or_default()
            .push(RestLink {
                href: href.to_string(),
                attributes,
            });
    }

    /// `remove_link( $rel, $href )`.
    pub fn remove_link(&mut self, rel: &str, href: Option<&str>) {
        let Some(list) = self.links.get_mut(rel) else {
            return;
        };
        match href {
            Some(h) if !h.is_empty() => list.retain(|l| l.href != h),
            _ => list.clear(),
        }
        if list.is_empty() {
            self.links.shift_remove(rel);
        }
    }

    /// `add_links( $links )`: `rel => {href, ...attrs}` or `rel => [{href, ...}, ...]`.
    pub fn add_links(&mut self, links: &Map<String, Value>) {
        for (rel, set) in links {
            let items: Vec<Value> = if set.get("href").is_some() {
                vec![set.clone()]
            } else {
                crate::util::array_values(set)
            };
            for attrs in items {
                let href = attrs
                    .get("href")
                    .map(rf_core::php::to_php_string)
                    .unwrap_or_default();
                let attributes = attrs.as_object().cloned().unwrap_or_default();
                self.add_link(rel, &href, attributes);
            }
        }
    }

    /// `get_links()`.
    pub fn get_links(&self) -> &IndexMap<String, Vec<RestLink>> {
        &self.links
    }

    /// `link_header( $rel, $link, $other )`.
    pub fn link_header(&mut self, rel: &str, link: &str, other: &[(&str, &str)]) {
        let mut header = format!("<{link}>; rel=\"{rel}\"");
        for (k, v) in other {
            let v = if *k == "title" {
                format!("\"{v}\"")
            } else {
                (*v).to_string()
            };
            header.push_str(&format!("; {k}={v}"));
        }
        self.header("Link", header, false);
    }

    /// `get_matched_route()`.
    pub fn get_matched_route(&self) -> &str {
        &self.matched_route
    }
    /// `set_matched_route()`.
    pub fn set_matched_route(&mut self, route: &str) {
        self.matched_route = route.to_string();
    }
    /// `get_matched_handler()`.
    pub fn get_matched_handler(&self) -> Option<&Rc<RestEndpoint>> {
        self.matched_handler.as_ref()
    }
    /// `set_matched_handler()`.
    pub fn set_matched_handler(&mut self, handler: Option<Rc<RestEndpoint>>) {
        self.matched_handler = handler;
    }

    /// `is_error()`.
    pub fn is_error(&self) -> bool {
        self.status >= 400
    }

    /// `as_error()`.
    pub fn as_error(&self) -> Option<WpError> {
        if !self.is_error() {
            return None;
        }
        let mut e = WpError::default();
        if let Value::Object(d) = &self.data {
            let code = d
                .get("code")
                .map(rf_core::php::to_php_string)
                .unwrap_or_default();
            let msg = d
                .get("message")
                .map(rf_core::php::to_php_string)
                .unwrap_or_default();
            e.add(code, msg, d.get("data").cloned().filter(|v| !v.is_null()));
            if let Some(Value::Array(more)) = d.get("additional_errors") {
                for err in more {
                    let code = err
                        .get("code")
                        .map(rf_core::php::to_php_string)
                        .unwrap_or_default();
                    let msg = err
                        .get("message")
                        .map(rf_core::php::to_php_string)
                        .unwrap_or_default();
                    e.add(code, msg, err.get("data").cloned().filter(|v| !v.is_null()));
                }
            }
        } else {
            e.add(
                self.status.to_string(),
                "",
                Some(json!({"status": self.status})),
            );
        }
        Some(e)
    }

    /// `get_curies()` (filter `rest_response_link_curies`).
    pub fn get_curies(&self, ctx: &Ctx) -> Vec<Value> {
        let mut curies =
            vec![json!({"name": "wp", "href": "https://api.w.org/{rel}", "templated": true})];
        if rf_core::hooks::has_filter(ctx, "rest_response_link_curies") {
            let extra =
                rf_core::hooks::apply_filters(ctx, "rest_response_link_curies", json!([]), &[]);
            curies.extend(crate::util::array_values(&extra));
        }
        curies
    }

    /// The response as a hook value (`{"__class":"WP_REST_Response","data","status",
    /// "headers","links","matched_route"}`), used for Value-based filters such as
    /// `rest_prepare_{$post_type}` and `rest_post_dispatch`.
    pub fn to_value(&self) -> Value {
        let links: Map<String, Value> = self
            .links
            .iter()
            .map(|(rel, items)| {
                (
                    rel.clone(),
                    Value::Array(
                        items.iter().map(|l| json!({"href": l.href, "attributes": Value::Object(l.attributes.clone())})).collect(),
                    ),
                )
            })
            .collect();
        let headers: Map<String, Value> = self
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        json!({
            "__class": "WP_REST_Response",
            "data": self.data,
            "status": self.status,
            "headers": headers,
            "links": links,
            "matched_route": self.matched_route,
        })
    }

    /// Apply a hook value produced by [`RestResponse::to_value`] (possibly modified by
    /// filters) back onto this response. Values that are not response objects replace the
    /// data (`rest_ensure_response()` semantics).
    pub fn update_from_value(&mut self, v: Value) {
        if !is_rest_response_value(&v) {
            self.data = v;
            return;
        }
        let Value::Object(mut m) = v else { return };
        if let Some(d) = m.shift_remove("data") {
            self.data = d;
        }
        if let Some(s) = m.get("status") {
            self.status = crate::util::absint(s) as u16;
        }
        if let Some(Value::Object(h)) = m.get("headers") {
            self.headers = h.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        }
        if let Some(Value::Object(l)) = m.get("links") {
            let mut links: IndexMap<String, Vec<RestLink>> = IndexMap::new();
            for (rel, items) in l {
                let list = crate::util::array_values(items)
                    .into_iter()
                    .map(|it| RestLink {
                        href: it
                            .get("href")
                            .map(rf_core::php::to_php_string)
                            .unwrap_or_default(),
                        attributes: it
                            .get("attributes")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default(),
                    })
                    .collect();
                links.insert(rel.clone(), list);
            }
            self.links = links;
        }
        if let Some(r) = m.get("matched_route").and_then(Value::as_str) {
            self.matched_route = r.to_string();
        }
    }

    /// Build a response from a hook value (`rest_ensure_response()` on a Value).
    pub fn from_value(v: Value) -> RestResponse {
        let mut r = RestResponse::new(Value::Null);
        r.update_from_value(v);
        r
    }
}

/// Is `v` a hook value representing a `WP_REST_Response` / `WP_HTTP_Response`?
pub fn is_rest_response_value(v: &Value) -> bool {
    matches!(
        v.get("__class").and_then(Value::as_str),
        Some("WP_REST_Response" | "WP_HTTP_Response")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_headers() {
        let mut r = RestResponse::new(json!({"a": 1}));
        r.add_link("self", "http://x/1", Map::new());
        let mut attrs = Map::new();
        attrs.insert("embeddable".into(), json!(true));
        attrs.insert("href".into(), json!("ignored"));
        r.add_link("author", "http://x/u/1", attrs);
        assert_eq!(r.get_links()["author"][0].attributes.len(), 1);
        r.link_header("next", "http://x?page=2", &[]);
        r.link_header("alternate", "http://x/p", &[("type", "text/html")]);
        assert_eq!(
            r.headers["Link"],
            json!(
                "<http://x?page=2>; rel=\"next\", <http://x/p>; rel=\"alternate\"; type=text/html"
            )
        );
        let v = r.to_value();
        let back = RestResponse::from_value(v);
        assert_eq!(back.get_links(), r.get_links());
        r.remove_link("self", None);
        assert!(!r.get_links().contains_key("self"));
    }
}
