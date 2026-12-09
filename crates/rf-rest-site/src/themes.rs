//! `WP_REST_Themes_Controller` (class-wp-rest-themes-controller.php).

use crate::base::*;
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{READABLE, RestArg, RouteArgs};
use rf_theme::theme::WpTheme;
use std::rc::Rc;

/// `WP_REST_Themes_Controller::PATTERN`.
pub const PATTERN: &str = "[^\\/:<>\\*\\?\"\\|]+(?:\\/[^\\/:<>\\*\\?\"\\|]+)?";

/// `WP_REST_Themes_Controller`.
#[derive(Default)]
pub struct ThemesController {
    schema: SchemaCache,
}

impl RestController for ThemesController {
    fn namespace(&self) -> String {
        "wp/v2".into()
    }
    fn rest_base(&self) -> String {
        "themes".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let t = |s: &str| tr(ctx, s);
        let rich = |d: &str, raw: &str, rendered: &str, uri: bool| {
            let mut r = json!({"description": t(raw), "type": "string"});
            let mut x = json!({"description": t(rendered), "type": "string"});
            if uri {
                r["format"] = json!("uri");
                x["format"] = json!("uri");
            }
            json!({"description": t(d), "type": "object", "readonly": true, "properties": {"raw": r, "rendered": x}})
        };
        let mut schema = json!({
            "$schema": "http://json-schema.org/draft-04/schema#",
            "title": "theme",
            "type": "object",
            "properties": {
                "stylesheet": {"description": t("The theme's stylesheet. This uniquely identifies the theme."), "type": "string", "readonly": true},
                "stylesheet_uri": {"description": t("The uri for the theme's stylesheet directory."), "type": "string", "format": "uri", "readonly": true},
                "template": {"description": t("The theme's template. If this is a child theme, this refers to the parent theme, otherwise this is the same as the theme's stylesheet."), "type": "string", "readonly": true},
                "template_uri": {"description": t("The uri for the theme's template directory. If this is a child theme, this refers to the parent theme, otherwise this is the same as the theme's stylesheet directory."), "type": "string", "format": "uri", "readonly": true},
                "author": rich("The theme author.", "The theme author's name, as found in the theme header.", "HTML for the theme author, transformed for display.", false),
                "author_uri": rich("The website of the theme author.", "The website of the theme author, as found in the theme header.", "The website of the theme author, transformed for display.", true),
                "description": rich("A description of the theme.", "The theme description, as found in the theme header.", "The theme description, transformed for display.", false),
                "is_block_theme": {"description": t("Whether the theme is a block-based theme."), "type": "boolean", "readonly": true},
                "name": rich("The name of the theme.", "The theme name, as found in the theme header.", "The theme name, transformed for display.", false),
                "requires_php": {"description": t("The minimum PHP version required for the theme to work."), "type": "string", "readonly": true},
                "requires_wp": {"description": t("The minimum WordPress version required for the theme to work."), "type": "string", "readonly": true},
                "screenshot": {"description": t("The theme's screenshot URL."), "type": "string", "format": "uri", "readonly": true},
                "tags": {"description": t("Tags indicating styles and features of the theme."), "type": "object", "readonly": true, "properties": {
                    "raw": {"description": t("The theme tags, as found in the theme header."), "type": "array", "items": {"type": "string"}},
                    "rendered": {"description": t("The theme tags, transformed for display."), "type": "string"}
                }},
                "textdomain": {"description": t("The theme's text domain."), "type": "string", "readonly": true},
                "theme_supports": {"description": t("Features supported by this theme."), "type": "object", "readonly": true, "properties": []},
                "theme_uri": rich("The URI of the theme's webpage.", "The URI of the theme's webpage, as found in the theme header.", "The URI of the theme's webpage, transformed for display.", true),
                "version": {"description": t("The theme's current version."), "type": "string", "readonly": true},
                "status": {"description": t("A named status for the theme."), "type": "string", "enum": ["inactive", "active"]},
                "default_template_types": {"description": t("A list of default template types."), "type": "array", "readonly": true, "items": {"type": "object", "properties": {
                    "slug": {"type": "string"}, "title": {"type": "string"}, "description": {"type": "string"}
                }}},
                "default_template_part_areas": {"description": t("A list of allowed area values for template parts."), "type": "array", "readonly": true, "items": {"type": "object", "properties": {
                    "area": {"type": "string"}, "label": {"type": "string"}, "description": {"type": "string"}, "icon": {"type": "string"}, "area_tag": {"type": "string"}
                }}}
            }
        });
        let mut props = Map::new();
        for (_, config) in rf_theme::supports::get_registered_theme_features(ctx) {
            let sir = config.get("show_in_rest").cloned().unwrap_or(Value::Null);
            if !sir.is_object() {
                continue;
            }
            let name = to_php_string(sir.get("name").unwrap_or(&Value::Null));
            props.insert(name, sir.get("schema").cloned().unwrap_or(Value::Null));
        }
        if !props.is_empty() {
            schema["properties"]["theme_supports"]["properties"] = Value::Object(props);
        }
        schema
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let params = json!({
            "status": {
                "description": tr(ctx, "Limit result set to themes assigned one or more statuses."),
                "type": "array",
                "items": {"enum": ["active", "inactive"], "type": "string"}
            }
        });
        rf_rest::util::to_map(&rf_core::hooks::apply_filters(ctx, "rest_themes_collection_params", params, &[]))
    }
}

fn is_same_theme(a: &WpTheme, b: &WpTheme) -> bool {
    a.get_stylesheet() == b.get_stylesheet()
}

fn current_theme(ctx: &Ctx) -> Rc<WpTheme> {
    rf_theme::themes::wp_get_theme(ctx, "", "")
}

impl ThemesController {
    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx))));
        route(ctx, "wp/v2", "/themes", RouteArgs::new(vec![e]).schema_rc(item_schema_cb(self)));
        let e = ep(self, READABLE, Self::get_item, Self::get_item_permissions_check);
        let mut ra = RouteArgs::new(vec![e]).schema_rc(public_schema_cb(self));
        ra.args.insert(
            "stylesheet".into(),
            RestArg::new(json!({"description": tr(ctx, "The theme's stylesheet. This uniquely identifies the theme."), "type": "string"}))
                .sanitize_with(|_, v, _, _| Ok(json!(rf_core::util::urldecode(&to_php_string(v))))),
        );
        route(ctx, "wp/v2", &format!("/themes/(?P<stylesheet>{PATTERN})"), ra);
    }

    /// `get_items_permissions_check()`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if can(ctx, "switch_themes") || can(ctx, "manage_network_themes") {
            return Ok(true);
        }
        let registered = self.get_collection_params(ctx);
        let status = request.get_param("status");
        if registered.contains_key("status") && !status.is_null() && status == json!(["active"]) {
            return self.check_read_active_theme_permission(ctx);
        }
        err("rest_cannot_view_themes", tr(ctx, "Sorry, you are not allowed to view themes."), auth_code(ctx))
    }

    /// `get_item_permissions_check()`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        if can(ctx, "switch_themes") || can(ctx, "manage_network_themes") {
            return Ok(true);
        }
        let theme = rf_theme::themes::wp_get_theme(ctx, &param(request, "stylesheet"), "");
        if is_same_theme(&theme, &current_theme(ctx)) {
            return self.check_read_active_theme_permission(ctx);
        }
        err("rest_cannot_view_themes", tr(ctx, "Sorry, you are not allowed to view themes."), auth_code(ctx))
    }

    fn check_read_active_theme_permission(&self, ctx: &Ctx) -> RfResult<bool> {
        if can(ctx, "edit_posts") || can_edit_any_rest_post_type(ctx) {
            return Ok(true);
        }
        err("rest_cannot_view_active_theme", tr(ctx, "Sorry, you are not allowed to view the active theme."), auth_code(ctx))
    }

    /// `get_item()`.
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let theme = rf_theme::themes::wp_get_theme(ctx, &param(request, "stylesheet"), "");
        if !theme.exists() {
            return err("rest_theme_not_found", tr(ctx, "Theme not found."), 404);
        }
        self.prepare_item_for_response(ctx, &theme, request)
    }

    /// `get_items()`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let mut themes = Vec::new();
        let current = current_theme(ctx);
        let status = request.get_param("status");
        if status == json!(["active"]) {
            let r = self.prepare_item_for_response(ctx, &current, request)?;
            themes.push(self.prepare_response_for_collection(ctx, &r)?);
        } else {
            let all = rf_theme::themes::wp_get_themes(ctx, &Default::default());
            for (_, theme) in all {
                let st = if is_same_theme(&theme, &current) { "active" } else { "inactive" };
                if let Value::Array(list) = &status
                    && !list.iter().any(|v| v.as_str() == Some(st))
                {
                    continue;
                }
                let r = self.prepare_item_for_response(ctx, &theme, request)?;
                themes.push(self.prepare_response_for_collection(ctx, &r)?);
            }
        }
        let n = themes.len();
        let mut response = RestResponse::new(Value::Array(themes));
        response.header("X-WP-Total", json!(n), true);
        response.header("X-WP-TotalPages", json!(1), true);
        Ok(response)
    }

    /// `prepare_item_for_response( $theme, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, theme: &Rc<WpTheme>, request: &RestRequest) -> RfResult<RestResponse> {
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        if inc(&fields, "stylesheet") {
            data.insert("stylesheet".into(), json!(theme.get_stylesheet()));
        }
        if inc(&fields, "template") {
            data.insert("template".into(), json!(theme.get_template()));
        }
        for (field, header) in [("requires_php", "RequiresPHP"), ("requires_wp", "RequiresWP"), ("textdomain", "TextDomain"), ("version", "Version")] {
            if inc(&fields, field) {
                data.insert(field.into(), theme.get(ctx, header));
            }
        }
        if inc(&fields, "screenshot") {
            data.insert("screenshot".into(), json!(theme.get_screenshot(ctx, "uri").unwrap_or_default()));
        }
        for (field, header) in [("author", "Author"), ("author_uri", "AuthorURI"), ("description", "Description"), ("name", "Name"), ("tags", "Tags"), ("theme_uri", "ThemeURI")] {
            if inc(&fields, &format!("{field}.raw")) {
                set2(&mut data, field, "raw", theme.display(ctx, header, false, true));
            }
            if inc(&fields, &format!("{field}.rendered")) {
                set2(&mut data, field, "rendered", theme.display(ctx, header, true, true));
            }
        }
        let current = current_theme(ctx);
        let same = is_same_theme(theme, &current);
        if inc(&fields, "status") {
            data.insert("status".into(), json!(if same { "active" } else { "inactive" }));
        }
        if inc(&fields, "theme_supports") && same {
            for (feature, config) in rf_theme::supports::get_registered_theme_features(ctx) {
                let sir = config.get("show_in_rest").cloned().unwrap_or(Value::Null);
                if !sir.is_object() {
                    continue;
                }
                let name = to_php_string(sir.get("name").unwrap_or(&Value::Null));
                if !inc(&fields, &format!("theme_supports.{name}")) {
                    continue;
                }
                if !rf_theme::supports::current_theme_supports(ctx, &feature, &[]) {
                    let d = sir.pointer("/schema/default").cloned().unwrap_or(Value::Null);
                    set2(&mut data, "theme_supports", &name, d);
                    continue;
                }
                let support = rf_theme::supports::get_theme_support(ctx, &feature);
                let prepared = match rf_theme::supports::get_registered_theme_feature_prepare_callback(ctx, &feature) {
                    Some(f) => Ok(f(&support)),
                    None => prepare_theme_support(ctx, &support, &config),
                };
                if let Ok(p) = prepared {
                    set2(&mut data, "theme_supports", &name, p);
                }
            }
        }
        if inc(&fields, "is_block_theme") {
            data.insert("is_block_theme".into(), json!(theme.is_block_theme(ctx)));
        }
        if inc(&fields, "stylesheet_uri") {
            let v = if same { rf_theme::dirs::get_stylesheet_directory_uri(ctx) } else { theme.get_stylesheet_directory_uri(ctx) };
            data.insert("stylesheet_uri".into(), json!(v));
        }
        if inc(&fields, "template_uri") {
            let v = if same { rf_theme::dirs::get_template_directory_uri(ctx) } else { theme.get_template_directory_uri(ctx) };
            data.insert("template_uri".into(), json!(v));
        }
        if inc(&fields, "default_template_types") && same {
            let mut list = Vec::new();
            for (slug, tt) in rf_theme::block_templates::get_default_block_template_types(ctx) {
                let mut m = rf_rest::util::to_map(&tt);
                m.insert("slug".into(), json!(slug));
                list.push(Value::Object(m));
            }
            data.insert("default_template_types".into(), Value::Array(list));
        }
        if inc(&fields, "default_template_part_areas") && same {
            data.insert("default_template_part_areas".into(), Value::Array(rf_theme::block_templates::get_allowed_block_template_part_areas(ctx)));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            response.add_links(&self.prepare_links(ctx, theme));
        }
        Ok(filter_response(ctx, "rest_prepare_theme", response, json!(theme.get_stylesheet()), request))
    }

    fn prepare_links(&self, ctx: &Ctx, theme: &Rc<WpTheme>) -> Map<String, Value> {
        let mut links = Map::new();
        links.insert("self".into(), link(rest_url(ctx, &format!("wp/v2/themes/{}", theme.get_stylesheet()))));
        links.insert("collection".into(), link(rest_url(ctx, "wp/v2/themes")));
        let current = current_theme(ctx);
        let same = is_same_theme(theme, &current);
        let id = if same {
            rf_themejson::resolver::get_user_global_styles_post_id(ctx)
        } else {
            rf_themejson::resolver::get_user_data_from_wp_global_styles(ctx, theme.get_stylesheet(), false, &[]).map(|p| p.id)
        };
        if let Some(id) = id.filter(|i| *i > 0) {
            links.insert("https://api.w.org/user-global-styles".into(), link(rest_url(ctx, &format!("wp/v2/global-styles/{id}"))));
        }
        if theme.is_block_theme(ctx) && same {
            let allow = if can(ctx, "export") { json!(["GET"]) } else { json!([]) };
            links.insert("https://api.w.org/export-theme".into(), json!({"href": rest_url(ctx, "wp-block-editor/v1/export"), "targetHints": {"allow": allow}}));
        }
        links
    }
}

/// `prepare_theme_support( $support, $args, $feature, $request )`.
fn prepare_theme_support(ctx: &Ctx, support: &Value, args: &Value) -> Result<Value, rf_core::WpError> {
    let schema = args.pointer("/show_in_rest/schema").cloned().unwrap_or(Value::Null);
    if schema.get("type").and_then(|v| v.as_str()) == Some("boolean") {
        return Ok(Value::Bool(true));
    }
    let mut support = support.clone();
    let variadic = args.get("variadic").is_some_and(truthy);
    if (support.is_array() || support.is_object()) && !variadic {
        support = rf_rest::util::array_values(&support).into_iter().next().unwrap_or(Value::Null);
    }
    rf_rest::schema::rest_sanitize_value_from_schema(ctx, &support, &schema, "")
}
