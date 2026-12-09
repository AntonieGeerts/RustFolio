//! The View Config API (wp-includes/view-config.php, `WP_View_Config_Data`) and
//! `WP_REST_View_Config_Controller` (`/wp/v2/view-config`).
//!
//! PHP passes the `WP_View_Config_Data` object through the
//! `get_entity_view_config_{kind}_{name}` filter and callbacks mutate it. Here the filter
//! value is [`ViewConfigData::to_value`] (`{"config": …, "defaults": …}`); a callback reads
//! it with [`ViewConfigData::from_value`], applies `set()` / `merge()` / `replace()` /
//! `remove()` and returns `to_value()`. The core callbacks
//! (`_wp_get_entity_view_config_posttype_{page,wp_block,wp_template_part,wp_template}`) are
//! installed at priority 5 by [`register_hooks`], as in default-filters.php.

use crate::base::*;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;

/// `WP_View_Config_Data::LATEST_VERSION`.
pub const LATEST_VERSION: i64 = 1;
/// `WP_View_Config_Data::CONFIG_KEYS`.
pub const CONFIG_KEYS: [&str; 4] = ["default_view", "default_layouts", "view_list", "form"];

// --- PHP array helpers ------------------------------------------------------------------

fn is_arr(v: &Value) -> bool {
    v.is_array() || v.is_object()
}

/// `array_is_list()`.
fn is_list(v: &Value) -> bool {
    match v {
        Value::Array(_) => true,
        Value::Object(m) => m.keys().enumerate().all(|(i, k)| *k == i.to_string()),
        _ => false,
    }
}

/// `array() === $v`.
fn is_empty_arr(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => m.is_empty(),
        _ => false,
    }
}

/// `( key, value )` pairs of a PHP array.
fn pairs(v: &Value) -> Vec<(String, Value)> {
    match v {
        Value::Array(a) => a.iter().enumerate().map(|(i, x)| (i.to_string(), x.clone())).collect(),
        Value::Object(m) => m.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
        _ => Vec::new(),
    }
}

fn values(v: &Value) -> Vec<Value> {
    pairs(v).into_iter().map(|(_, x)| x).collect()
}

/// An associative PHP array (`[]` when empty).
fn assoc(m: Map<String, Value>) -> Value {
    if m.is_empty() { json!([]) } else { Value::Object(m) }
}

fn doing_it_wrong(what: &str) {
    tracing::debug!("_doing_it_wrong: WP_View_Config_Data: {what}");
}

/// `WP_View_Config_Data`.
#[derive(Clone, Debug, Default)]
pub struct ViewConfigData {
    config: Map<String, Value>,
    defaults: Map<String, Value>,
}

impl ViewConfigData {
    /// `new WP_View_Config_Data( $config )`.
    pub fn new(config: Map<String, Value>) -> ViewConfigData {
        ViewConfigData { defaults: config.clone(), config }
    }

    /// The filter value (see the module docs).
    pub fn to_value(&self) -> Value {
        json!({"config": Value::Object(self.config.clone()), "defaults": Value::Object(self.defaults.clone())})
    }

    /// Read a filter value back (`None` when it is not one).
    pub fn from_value(v: &Value) -> Option<ViewConfigData> {
        Some(ViewConfigData { config: v.get("config")?.as_object()?.clone(), defaults: v.get("defaults")?.as_object()?.clone() })
    }

    /// `apply_filters( $kind, $name )`: the config keys of the filtered data.
    pub fn apply_filters(self, ctx: &Ctx, kind: &str, name: &str) -> Map<String, Value> {
        let hook = format!("get_entity_view_config_{kind}_{name}").to_lowercase();
        let mut data = self;
        if rf_core::hooks::has_filter(ctx, &hook) {
            let v = rf_core::hooks::apply_filters(ctx, &hook, data.to_value(), &[json!({"kind": kind, "name": name})]);
            if let Some(d) = ViewConfigData::from_value(&v) {
                data = d;
            }
        }
        data.config.into_iter().filter(|(k, _)| CONFIG_KEYS.contains(&k.as_str())).collect()
    }

    /// `set( $patch, $version )`.
    pub fn set(&mut self, patch: &Value, version: i64) -> &mut Self {
        self.apply(patch, version, "set")
    }

    /// `replace( $patch, $version )`.
    pub fn replace(&mut self, patch: &Value, version: i64) -> &mut Self {
        self.apply(patch, version, "replace")
    }

    /// `merge( $patch, $version )`.
    pub fn merge(&mut self, patch: &Value, version: i64) -> &mut Self {
        self.apply(patch, version, "merge")
    }

    /// `remove( $spec, $version )`.
    pub fn remove(&mut self, spec: &Value, version: i64) -> &mut Self {
        if version <= 0 || version > LATEST_VERSION {
            doing_it_wrong("A view configuration patch must declare a supported schema version.");
            return self;
        }
        let spec_is_list = is_list(spec);
        for (k, v) in pairs(spec) {
            let key = if spec_is_list { to_php_string(&v) } else { k };
            if !CONFIG_KEYS.contains(&key.as_str()) {
                doing_it_wrong("not a documented view configuration key");
                continue;
            }
            if spec_is_list {
                let d = self.defaults.get(&key).cloned().unwrap_or_else(|| json!([]));
                self.config.insert(key, d);
            } else if let Some(cur) = self.config.get(&key).cloned() {
                self.config.insert(key, remove_properties(cur, &v));
            }
        }
        self
    }

    fn apply(&mut self, patch: &Value, version: i64, mode: &str) -> &mut Self {
        if version <= 0 || version > LATEST_VERSION {
            doing_it_wrong("A view configuration patch must declare a supported schema version.");
            return self;
        }
        for (key, value) in pairs(patch) {
            if !CONFIG_KEYS.contains(&key.as_str()) {
                doing_it_wrong("not a documented view configuration key");
                continue;
            }
            let new = if value.is_null() {
                self.defaults.get(&key).cloned().unwrap_or_else(|| json!([]))
            } else if mode == "set" {
                strip_nulls(&value)
            } else {
                let cur = self.config.get(&key).cloned().unwrap_or_else(|| json!([]));
                merge_properties(cur, &value, mode == "replace")
            };
            self.config.insert(key, new);
        }
        self
    }
}

fn strip_nulls(v: &Value) -> Value {
    if !is_arr(v) {
        return v.clone();
    }
    let kept: Vec<(String, Value)> = pairs(v).into_iter().filter(|(_, x)| !x.is_null()).map(|(k, x)| (k, strip_nulls(&x))).collect();
    if is_list(v) { Value::Array(kept.into_iter().map(|(_, x)| x).collect()) } else { assoc(kept.into_iter().collect()) }
}

fn merge_properties(current: Value, incoming: &Value, replace_lists: bool) -> Value {
    if !is_arr(incoming) {
        return incoming.clone();
    }
    if is_list(incoming) {
        if !is_empty_arr(incoming) && is_arr(&current) && !is_list(&current) && !is_empty_arr(&current) {
            doing_it_wrong("A view configuration patch value must match the shape of the value it patches.");
            return current;
        }
        if replace_lists {
            return strip_nulls(incoming);
        }
        if is_empty_arr(incoming) {
            return current;
        }
        let cur = if is_arr(&current) && is_list(&current) { values(&current) } else { Vec::new() };
        return Value::Array(merge_list_by_identity(cur, incoming));
    }
    if is_arr(&current) && is_list(&current) && !is_empty_arr(&current) {
        doing_it_wrong("A view configuration patch value must match the shape of the value it patches.");
        return current;
    }
    let mut result: Map<String, Value> = if is_arr(&current) && !is_list(&current) { pairs(&current).into_iter().collect() } else { Map::new() };
    for (k, v) in pairs(incoming) {
        if v.is_null() {
            result.shift_remove(&k);
            continue;
        }
        let cur = result.get(&k).cloned().unwrap_or_else(|| json!([]));
        result.insert(k, merge_properties(cur, &v, replace_lists));
    }
    assoc(result)
}

fn remove_properties(current: Value, spec: &Value) -> Value {
    if !is_arr(&current) || !is_arr(spec) {
        return current;
    }
    let current_is_list = is_list(&current);
    let mut list = if current_is_list { values(&current) } else { Vec::new() };
    let mut map: Map<String, Value> = if current_is_list { Map::new() } else { pairs(&current).into_iter().collect() };
    if is_list(spec) {
        for name in values(spec) {
            if current_is_list {
                let n = to_php_string(&name);
                if let Some(i) = list.iter().position(|m| list_item_identity(m).as_deref() == Some(n.as_str())) {
                    list.remove(i);
                }
            } else {
                map.shift_remove(&to_php_string(&name));
            }
        }
    } else {
        for (name, subspec) in pairs(spec) {
            if current_is_list {
                if let Some(i) = list.iter().position(|m| list_item_identity(m).as_deref() == Some(name.as_str())) {
                    list[i] = remove_properties(list[i].clone(), &subspec);
                }
            } else if let Some(cur) = map.get(&name).cloned() {
                map.insert(name, remove_properties(cur, &subspec));
            }
        }
    }
    if current_is_list { Value::Array(list) } else { assoc(map) }
}

fn merge_list_by_identity(current: Vec<Value>, incoming: &Value) -> Vec<Value> {
    let mut result = current;
    for item in values(incoming) {
        if item.is_null() {
            continue;
        }
        let identity = list_item_identity(&item);
        let index = identity.as_ref().and_then(|id| result.iter().position(|e| list_item_identity(e).as_ref() == Some(id)));
        match index {
            None => result.push(strip_nulls(&item)),
            Some(i) => result[i] = merge_properties(result[i].clone(), &item, false),
        }
    }
    result
}

fn is_scalar(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_))
}

fn list_item_identity(item: &Value) -> Option<String> {
    if is_scalar(item) {
        return Some(to_php_string(item));
    }
    if is_arr(item) && !is_list(item) {
        for key in ["id", "slug", "field"] {
            if let Some(v) = item.get(key).filter(|v| is_scalar(v)) {
                return Some(to_php_string(v));
            }
        }
    }
    None
}

// --- view-config.php ----------------------------------------------------------------------

/// `_wp_get_default_posttype_form()`.
fn default_posttype_form(ctx: &Ctx) -> Value {
    let regular_none = json!({"type": "regular", "labelPosition": "none"});
    json!({
        "layout": {"type": "panel"},
        "fields": [
            {"id": "featured_media", "layout": regular_none},
            {"id": "post-content-info", "layout": regular_none},
            {"id": "excerpt", "layout": {"type": "panel", "labelPosition": "top"}},
            {"id": "status", "label": t(ctx, "Status"), "children": [{"id": "status", "layout": regular_none}, "scheduled_date", "password", "sticky"]},
            "date", "slug", "author", "template",
            {"id": "discussion", "label": t(ctx, "Discussion"), "children": [{"id": "comment_status", "layout": regular_none}, "ping_status"]},
            "parent", "format", "revisions"
        ]
    })
}

/// `wp_get_entity_view_config( $kind, $name )`.
pub fn wp_get_entity_view_config(ctx: &Ctx, kind: &str, name: &str) -> Map<String, Value> {
    let mut all_items_title = t(ctx, "All items");
    if kind == "postType"
        && let Some(pt) = rf_models::post_types::get_post_type_object(ctx, name)
        && let Some(l) = pt.labels.get("all_items").filter(|l| !l.is_empty() && l.as_str() != "0")
    {
        all_items_title = l.clone();
    }
    let config = obj(json!({
        "default_view": {
            "type": "table",
            "filters": [],
            "sort": {"field": "title", "direction": "asc"},
            "perPage": 20,
            "fields": ["author", "status"],
            "titleField": "title",
        },
        "default_layouts": {"table": [], "grid": [], "list": []},
        "view_list": [{"title": all_items_title, "slug": "all"}],
        "form": if kind == "postType" { default_posttype_form(ctx) } else { json!([]) },
    }));
    ViewConfigData::new(config).apply_filters(ctx, kind, name)
}

fn status_view(title: String, slug: &str, value: &str) -> Value {
    json!({"title": title, "slug": slug, "view": {"filters": [{"field": "status", "operator": "isAny", "value": value, "isLocked": true}]}})
}

/// `_wp_get_entity_view_config_posttype_page( $data )`.
fn posttype_page(ctx: &Ctx, data: &mut ViewConfigData) {
    let table_layout = json!({"styles": {"author": {"align": "start"}}});
    let default_layouts = json!({"table": {"layout": table_layout}, "grid": [], "list": []});
    let default_view = json!({
        "type": "list",
        "filters": [],
        "perPage": 20,
        "sort": {"field": "title", "direction": "asc"},
        "showLevels": true,
        "titleField": "title",
        "mediaField": "featured_media",
        "fields": ["author", "status"],
    });
    let view_list = json!([
        status_view(t(ctx, "Published"), "published", "publish"),
        status_view(t(ctx, "Scheduled"), "future", "future"),
        status_view(t(ctx, "Drafts"), "drafts", "draft"),
        status_view(t(ctx, "Pending"), "pending", "pending"),
        status_view(t(ctx, "Private"), "private", "private"),
        {"title": t(ctx, "Trash"), "slug": "trash", "view": {"type": "table", "layout": table_layout, "filters": [{"field": "status", "operator": "isAny", "value": "trash", "isLocked": true}]}},
    ]);
    data.set(&json!({"default_view": default_view, "default_layouts": default_layouts}), 1);
    data.merge(&json!({"view_list": view_list}), 1);
}

/// `_wp_get_entity_view_config_posttype_wp_block( $data )`.
fn posttype_wp_block(ctx: &Ctx, data: &mut ViewConfigData) {
    let default_layouts = json!({
        "table": {"layout": {"styles": {"author": {"width": "1%"}}}},
        "grid": {"layout": {"badgeFields": ["sync-status"]}},
    });
    let default_view = json!({
        "type": "grid",
        "perPage": 20,
        "titleField": "title",
        "mediaField": "preview",
        "fields": ["sync-status"],
        "filters": [],
        "layout": default_layouts["grid"]["layout"],
    });
    let mut view_list = vec![json!({"title": t(ctx, "All patterns"), "slug": "all-patterns"}), json!({"title": t(ctx, "My patterns"), "slug": "my-patterns"})];
    let mut categories: Vec<(String, String)> = Vec::new();
    let mut put = |k: String, v: String, overwrite: bool| match categories.iter_mut().find(|(n, _)| *n == k) {
        Some(e) if overwrite => e.1 = v,
        Some(_) => {}
        None => categories.push((k, v)),
    };
    for c in rf_theme::patterns::get_all_registered_block_pattern_categories(ctx) {
        put(c.get("name").map(to_php_string).unwrap_or_default(), c.get("label").map(to_php_string).unwrap_or_default(), true);
    }
    put("uncategorized".into(), t(ctx, "Uncategorized"), false);
    if let Ok(Ok(rf_models::terms::TermsResult::Terms(terms))) = rf_models::terms::get_terms(ctx, &json!({"taxonomy": "wp_pattern_category", "hide_empty": false})) {
        for term in terms {
            put(term.slug, term.name, true);
        }
    }
    // asort( $categories, SORT_NATURAL | SORT_FLAG_CASE ) (stable).
    categories.sort_by(|a, b| rf_theme::util::strnatcasecmp(&a.1, &b.1));
    for (name, label) in categories {
        view_list.push(json!({"title": label, "slug": name}));
    }
    let form = json!({
        "layout": {"type": "panel"},
        "fields": [
            {"id": "excerpt", "layout": {"type": "panel", "labelPosition": "top"}},
            {"id": "post-content-info", "layout": {"type": "regular", "labelPosition": "none"}},
            "sync-status",
            "revisions",
        ],
    });
    data.set(&json!({"default_view": default_view, "default_layouts": default_layouts, "view_list": view_list, "form": form}), 1);
}

/// `_wp_get_entity_view_config_posttype_wp_template_part( $data )`.
fn posttype_wp_template_part(ctx: &Ctx, data: &mut ViewConfigData) {
    let default_layouts = json!({"table": {"layout": {"styles": {"author": {"width": "1%"}}}}, "grid": {"layout": []}});
    let default_view = json!({
        "type": "grid",
        "perPage": 20,
        "titleField": "title",
        "mediaField": "preview",
        "fields": ["author"],
        "filters": [],
        "layout": [],
    });
    let mut view_list = vec![json!({"title": t(ctx, "All template parts"), "slug": "all-parts"})];
    let preferred = ["header", "footer", "sidebar", "navigation-overlay", "uncategorized"];
    let mut ordered: Vec<(usize, Value)> = Vec::new();
    let mut remaining = Vec::new();
    for area in rf_theme::block_templates::get_allowed_block_template_part_areas(ctx) {
        let a = area.get("area").map(to_php_string).unwrap_or_default();
        match preferred.iter().position(|p| *p == a) {
            Some(pos) => match ordered.iter_mut().find(|(p, _)| *p == pos) {
                Some(e) => e.1 = area,
                None => ordered.push((pos, area)),
            },
            None => remaining.push(area),
        }
    }
    ordered.sort_by_key(|(p, _)| *p);
    for area in ordered.into_iter().map(|(_, a)| a).chain(remaining) {
        let a = area.get("area").cloned().unwrap_or(Value::Null);
        view_list.push(json!({
            "title": area.get("label").cloned().unwrap_or(Value::Null),
            "slug": a,
            "view": {"filters": [{"field": "area", "operator": "is", "value": a, "isLocked": true}]},
        }));
    }
    let form = json!({
        "layout": {"type": "panel"},
        "fields": [{"id": "last_edited_date", "layout": {"type": "panel", "labelPosition": "none"}}, "revisions"],
    });
    data.set(&json!({"default_view": default_view, "default_layouts": default_layouts, "view_list": view_list, "form": form}), 1);
}

/// `_wp_get_entity_view_config_posttype_wp_template( $data )`.
fn posttype_wp_template(ctx: &Ctx, data: &mut ViewConfigData) {
    let default_view = json!({
        "type": "grid",
        "perPage": 20,
        "sort": {"field": "title", "direction": "asc"},
        "titleField": "title",
        "descriptionField": "description",
        "mediaField": "preview",
        "fields": ["author", "active", "slug", "theme"],
        "filters": [],
        "showMedia": true,
    });
    let default_layouts = json!({"table": {"showMedia": false}, "grid": {"showMedia": true}, "list": {"showMedia": false}});
    let mut view_list = vec![json!({"title": t(ctx, "All templates"), "slug": "all"})];
    let templates = rf_theme::block_templates::get_block_templates(ctx, &Default::default(), "wp_template");
    let mut seen: Vec<String> = Vec::new();
    let (mut registered, mut users) = (Vec::new(), Vec::new());
    for template in &templates {
        let source = crate::templates::TemplatesController::original_source(template);
        let author_text = crate::templates::TemplatesController::author_text(ctx, template);
        if truthy(&json!(author_text)) && !seen.contains(&author_text) {
            seen.push(author_text.clone());
            let entry = json!({
                "title": author_text,
                "slug": author_text,
                "view": {"filters": [{"field": "author", "operator": "is", "value": author_text, "isLocked": true}]},
            });
            if source == "user" {
                users.push(entry);
            } else {
                registered.push(entry);
            }
        }
    }
    view_list.extend(registered);
    view_list.extend(users);
    let panel = |id: &str, pos: &str| json!({"id": id, "layout": {"type": "panel", "labelPosition": pos}});
    let form = json!({
        "layout": {"type": "panel"},
        "fields": [
            panel("description", "top"),
            {"id": "description_readonly", "layout": {"type": "regular", "labelPosition": "none"}},
            panel("last_edited_date", "none"),
            "revisions",
            "posts_page_title",
            "posts_per_page",
            "default_comment_status",
        ],
    });
    data.set(&json!({"default_view": default_view, "default_layouts": default_layouts, "view_list": view_list, "form": form}), 1);
}

/// default-filters.php: the core `get_entity_view_config_posttype_*` callbacks (priority 5).
pub fn register_hooks(hooks: &mut rf_core::hooks::Hooks) {
    let core: [(&str, fn(&Ctx, &mut ViewConfigData)); 4] =
        [("page", posttype_page), ("wp_block", posttype_wp_block), ("wp_template_part", posttype_wp_template_part), ("wp_template", posttype_wp_template)];
    for (post_type, f) in core {
        hooks.add_filter(&format!("get_entity_view_config_posttype_{post_type}"), &format!("_wp_get_entity_view_config_posttype_{post_type}"), 5, move |ctx, v, _| {
            let Some(mut data) = ViewConfigData::from_value(&v) else { return v };
            f(ctx, &mut data);
            data.to_value()
        });
    }
}

// --- REST -----------------------------------------------------------------------------------

/// `WP_REST_View_Config_Controller::cast_empty_objects()`.
fn cast_empty_objects(value: Value, schema: &Value) -> Value {
    if !is_arr(&value) || !is_arr(schema) {
        return value;
    }
    if let Some(branches) = schema.get("oneOf").or_else(|| schema.get("anyOf")) {
        if is_empty_arr(&value) {
            for branch in values(branches) {
                if is_arr(&branch) && types(&branch).iter().any(|t| t == "object") {
                    return Value::Object(Map::new());
                }
            }
        }
        return value;
    }
    let types = types(schema);
    if types.iter().any(|t| t == "array")
        && let Some(items) = schema.get("items")
    {
        return match value {
            Value::Array(a) => Value::Array(a.into_iter().map(|x| cast_empty_objects(x, items)).collect()),
            Value::Object(m) => Value::Object(m.into_iter().map(|(k, x)| (k, cast_empty_objects(x, items))).collect()),
            other => other,
        };
    }
    if types.iter().any(|t| t == "object") {
        let mut value = value;
        let props = schema.get("properties").filter(|p| is_arr(p));
        if let (Some(props), Value::Object(m)) = (props, &mut value) {
            for (p, ps) in pairs(props) {
                if let Some(x) = m.get(&p).cloned() {
                    m.insert(p, cast_empty_objects(x, &ps));
                }
            }
        }
        if let (Some(ap), Value::Object(m)) = (schema.get("additionalProperties").filter(|a| is_arr(a)), &mut value) {
            for (k, x) in m.clone() {
                if props.is_some_and(|p| p.get(&k).is_some()) {
                    continue;
                }
                m.insert(k, cast_empty_objects(x, ap));
            }
        }
        if is_empty_arr(&value) {
            return Value::Object(Map::new());
        }
        return value;
    }
    value
}

/// `(array) ( $schema['type'] ?? array() )`.
fn types(schema: &Value) -> Vec<String> {
    match schema.get("type") {
        Some(Value::Array(a)) => a.iter().map(to_php_string).collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(v) => vec![to_php_string(v)],
    }
}

/// `WP_REST_View_Config_Controller::get_items()` (`schema`: the item schema).
pub fn get_items(ctx: &Ctx, request: &RestRequest, schema: &Value) -> RfResult<RestResponse> {
    let (kind, name) = (request.get_param("kind"), request.get_param("name"));
    let config = wp_get_entity_view_config(ctx, &to_php_string(&kind), &to_php_string(&name));
    let prop = |k: &str| cast_empty_objects(config.get(k).cloned().unwrap_or(Value::Null), &schema["properties"][k]);
    let data = json!({
        "kind": kind,
        "name": name,
        "version": LATEST_VERSION,
        "default_view": prop("default_view"),
        "default_layouts": prop("default_layouts"),
        "view_list": prop("view_list"),
        "form": prop("form"),
    });
    Ok(response(data, 200))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> ViewConfigData {
        ViewConfigData::new(obj(json!({"view_list": [{"slug": "all", "title": "All"}], "form": [], "default_layouts": {"table": []}})))
    }

    #[test]
    fn merge_by_identity_and_remove() {
        let mut d = data();
        d.merge(&json!({"view_list": [{"slug": "all", "title": "Everything"}, {"slug": "x", "title": "X", "n": null}]}), 1);
        assert_eq!(d.config["view_list"], json!([{"slug": "all", "title": "Everything"}, {"slug": "x", "title": "X"}]));
        d.remove(&json!({"view_list": ["x"]}), 1);
        assert_eq!(d.config["view_list"], json!([{"slug": "all", "title": "Everything"}]));
        d.remove(&json!(["view_list"]), 1);
        assert_eq!(d.config["view_list"], json!([{"slug": "all", "title": "All"}]));
        d.replace(&json!({"default_layouts": {"grid": {"a": 1}}}), 1);
        assert_eq!(d.config["default_layouts"], json!({"table": [], "grid": {"a": 1}}));
        d.set(&json!({"bogus": 1, "form": {"layout": null, "fields": ["a"]}}), 1);
        assert_eq!(d.config["form"], json!({"fields": ["a"]}));
        d.set(&json!({"form": {"x": 1}}), 2);
        assert_eq!(d.config["form"], json!({"fields": ["a"]}));
        // A list patch over an associative value is refused.
        d.merge(&json!({"default_layouts": [1]}), 1);
        assert_eq!(d.config["default_layouts"], json!({"table": [], "grid": {"a": 1}}));
    }

    #[test]
    fn casts_empty_objects_by_schema() {
        let schema = json!({"type": "object", "properties": {"table": {"type": "object"}, "l": {"type": "array", "items": {"type": "object"}}}, "additionalProperties": {"type": "object"}});
        let v = cast_empty_objects(json!({"table": [], "l": [[], {"a": 1}], "x": []}), &schema);
        assert_eq!(serde_json::to_string(&v).unwrap(), r#"{"table":{},"l":[{},{"a":1}],"x":{}}"#);
        assert_eq!(cast_empty_objects(json!([]), &json!({"oneOf": [{"type": "string"}, {"type": ["object", "null"]}]})), json!({}));
    }
}
