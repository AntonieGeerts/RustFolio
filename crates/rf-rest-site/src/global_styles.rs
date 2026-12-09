//! `WP_REST_Global_Styles_Controller` and `WP_REST_Global_Styles_Revisions_Controller`.
//!
//! The global styles controller extends the posts controller in PHP; only the inherited
//! pieces it actually uses (`check_update_permission()`, `update_item()`) are reproduced
//! here, on top of rf-rest's native `PostsController` / `RevisionsController`.

use crate::base::*;
use rf_core::hooks::do_action;
use rf_core::php::truthy;
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_models::Post;
use rf_rest::controller::{RestController, SchemaCache};
use rf_rest::controllers::posts::PostsController;
use rf_rest::controllers::revisions::{ParentController, RevisionsController};
use rf_rest::request::RestRequest;
use rf_rest::response::RestResponse;
use rf_rest::server::{EDITABLE, READABLE, RestArg, RouteArgs};
use rf_themejson::ThemeJson;
use rf_themejson::resolver;
use std::rc::Rc;

fn no_batch() -> Value {
    json!({"v1": false})
}

/// `json_decode( $post->post_content, true )` when it is a user global styles config.
fn user_config(content: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(content).ok()?;
    (v.get("isGlobalStylesUserThemeJSON") == Some(&Value::Bool(true))).then_some(v)
}

/// `! empty( $config[ $key ] ) ? $config[ $key ] : new stdClass()`.
fn non_empty_or_obj(config: &Value, key: &str) -> Value {
    match config.get(key) {
        Some(v) if truthy(v) => v.clone(),
        _ => json!({}),
    }
}

/// `WP_REST_Global_Styles_Controller`.
pub struct GlobalStylesController {
    pub post_type: String,
    pub rest_base: String,
    pub namespace: String,
    posts: Rc<PostsController>,
    schema: SchemaCache,
}

impl RestController for GlobalStylesController {
    fn namespace(&self) -> String {
        self.namespace.clone()
    }
    fn rest_base(&self) -> String {
        self.rest_base.clone()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut s = jschema(ctx, include_str!("schemas/global_styles.json"));
        s["title"] = json!(self.post_type);
        s
    }
    fn get_collection_params(&self, _ctx: &Ctx) -> Map<String, Value> {
        Map::new()
    }
}

impl GlobalStylesController {
    /// `new WP_REST_Global_Styles_Controller( $post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> GlobalStylesController {
        let pto = rf_models::post_types::get_post_type_object(ctx, post_type);
        GlobalStylesController {
            post_type: post_type.to_string(),
            rest_base: pto.filter(|p| !p.rest_base.is_empty()).map(|p| p.rest_base.clone()).unwrap_or_else(|| post_type.to_string()),
            namespace: pto.filter(|p| !p.rest_namespace.is_empty()).map(|p| p.rest_namespace.clone()).unwrap_or_else(|| "wp/v2".into()),
            posts: Rc::new(PostsController::new(ctx, post_type)),
            schema: SchemaCache::default(),
        }
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let (ns, base) = (self.namespace.clone(), self.rest_base.clone());
        let ss = || json!({"description": t(ctx, "The theme identifier"), "type": "string"});
        let e = ep(self, READABLE, Self::get_theme_items, Self::get_theme_item_permissions_check).args(args(json!({"stylesheet": ss()}))).allow_batch(no_batch());
        route(ctx, &ns, &format!("/{base}/themes/(?P<stylesheet>[\\/\\s%\\w\\.\\(\\)\\[\\]\\@_\\-]+)/variations"), RouteArgs::new(vec![e]));
        let mut a = args(json!({"stylesheet": ss()}));
        if let Some(x) = a.shift_remove("stylesheet") {
            a.insert("stylesheet".into(), x.sanitize_with(|_: &Ctx, v: &Value, _: &RestRequest, _: &str| Ok(json!(rf_core::util::urldecode(&rf_core::php::to_php_string(v))))));
        }
        let e = ep(self, READABLE, Self::get_theme_item, Self::get_theme_item_permissions_check).args(a).allow_batch(no_batch());
        route(ctx, &ns, &format!("/{base}/themes/(?P<stylesheet>{})", crate::themes::PATTERN), RouteArgs::new(vec![e]));
        let eps = vec![
            ep(self, READABLE, Self::get_item, Self::get_item_permissions_check).args(args(json!({"id": {"description": t(ctx, "ID of global styles config."), "type": "integer"}}))),
            ep(self, EDITABLE, Self::update_item, Self::update_item_permissions_check).args(args(Value::Object(self.get_endpoint_args_for_item_schema(ctx, EDITABLE)))),
        ];
        route(ctx, &ns, &format!("/{base}/(?P<id>[\\/\\d+]+)"), RouteArgs::new(eps).schema_rc(public_schema_cb(self)).allow_batch(no_batch()));
    }

    /// `get_post( $id )`.
    pub fn get_post(&self, ctx: &Ctx, id: &Value) -> RfResult<Post> {
        let id = rf_rest::util::int(id);
        let e = || err("rest_global_styles_not_found", t(ctx, "No global styles config exists with that ID."), 404);
        if id <= 0 {
            return e();
        }
        match rf_models::posts::get_post(ctx, id as u64)? {
            Some(p) if p.id != 0 && p.post_type == self.post_type => Ok(p),
            _ => e(),
        }
    }

    /// `get_item_permissions_check( $request )`.
    pub fn get_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let post = self.get_post(ctx, &request.get_param("id"))?;
        if param(request, "context") == "edit" && !self.posts.check_update_permission(ctx, &post) {
            return err("rest_forbidden_context", t(ctx, "Sorry, you are not allowed to edit this global style."), auth_code(ctx));
        }
        if !can_id(ctx, "read_post", post.id) {
            return err("rest_cannot_view", t(ctx, "Sorry, you are not allowed to view this global style."), auth_code(ctx));
        }
        Ok(true)
    }

    /// `update_item_permissions_check( $request )`.
    pub fn update_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        let post = self.get_post(ctx, &request.get_param("id"))?;
        if !self.posts.check_update_permission(ctx, &post) {
            return err("rest_cannot_edit", t(ctx, "Sorry, you are not allowed to edit this global style."), auth_code(ctx));
        }
        Ok(true)
    }

    /// `get_item( $request )` (posts controller).
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let post = self.get_post(ctx, &request.get_param("id"))?;
        self.prepare_item_for_response(ctx, &post, request)
    }

    /// `update_item( $request )` (posts controller).
    pub fn update_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        self.get_post(ctx, &request.get_param("id"))?;
        let post_before = rf_models::posts::get_post(ctx, rf_rest::util::absint(&request.get_param("id")))?;
        let changes = match self.prepare_item_for_database(ctx, request)? {
            Ok(c) => c,
            Err(e) => return wp_err(e),
        };
        let slashed = crate::templates::slash_value(&Value::Object(changes));
        let post_id = match rf_models::posts::insert::wp_update_post(ctx, &slashed, false)? {
            Ok(id) => id,
            Err(mut e) => {
                let status = if e.get_error_code() == "db_update_error" { 500 } else { 400 };
                e.add_data(json!({"status": status}), None);
                return wp_err(e);
            }
        };
        let post = rf_models::posts::get_post(ctx, post_id)?;
        let pv = post.as_ref().map(rf_rest::util::post_hook_value).unwrap_or(Value::Null);
        do_action(ctx, &format!("rest_insert_{}", self.post_type), &[pv.clone(), request.summary_value(), json!(false)]);
        let Some(post) = rf_models::posts::get_post(ctx, post_id)? else {
            return self.get_post(ctx, &json!(post_id)).map(|_| RestResponse::new(Value::Null));
        };
        if let Err(e) = self.update_additional_fields_for_object(ctx, &rf_rest::util::post_hook_value(&post), request)? {
            return wp_err(e);
        }
        request.set_param("context", json!("edit"));
        do_action(ctx, &format!("rest_after_insert_{}", self.post_type), &[rf_rest::util::post_hook_value(&post), request.summary_value(), json!(false)]);
        rf_models::posts::insert::wp_after_insert_post(ctx, post.id, true, post_before.as_ref())?;
        self.prepare_item_for_response(ctx, &post, request)
    }

    /// `prepare_item_for_database( $request )`.
    pub fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Result<Map<String, Value>, WpError>> {
        let mut changes = Map::new();
        changes.insert("ID".into(), request.get_param("id"));
        let post = rf_models::posts::get_post(ctx, rf_rest::util::absint(&request.get_param("id")))?;
        let existing = post.as_ref().and_then(|p| {
            let v: Value = serde_json::from_str(&p.post_content).ok()?;
            v.get("isGlobalStylesUserThemeJSON").filter(|x| truthy(x))?;
            Some(v)
        });
        let existing = existing.unwrap_or(Value::Null);
        let styles = request.get_param("styles");
        let settings = request.get_param("settings");
        if !styles.is_null() || !settings.is_null() {
            let mut config = Map::new();
            if !styles.is_null() {
                if let Some(css) = styles.get("css").filter(|c| !c.is_null())
                    && let Err(e) = validate_custom_css(ctx, css)
                {
                    return Ok(Err(e));
                }
                config.insert("styles".into(), styles);
            } else if let Some(s) = existing.get("styles").filter(|v| !v.is_null()) {
                config.insert("styles".into(), s.clone());
            }
            let variations = resolver::get_style_variations(ctx, "block");
            resolver::wp_register_block_style_variations_from_theme_json_partials(ctx, &variations);
            if !settings.is_null() {
                config.insert("settings".into(), settings);
            } else if let Some(s) = existing.get("settings").filter(|v| !v.is_null()) {
                config.insert("settings".into(), s.clone());
            }
            config.insert("isGlobalStylesUserThemeJSON".into(), json!(true));
            config.insert("version".into(), json!(rf_themejson::theme_json::consts::LATEST_SCHEMA));
            let flags = rf_core::util::JsonFlags { unescaped_slashes: true, hex_tag: true, hex_amp: true, ..Default::default() };
            changes.insert("post_content".into(), json!(rf_core::util::php_json_encode(&Value::Object(config), flags)));
        }
        let title = request.get_param("title");
        if !title.is_null() {
            if let Value::String(s) = &title {
                changes.insert("post_title".into(), json!(s));
            } else if let Some(raw) = title.get("raw").filter(|r| truthy(r)) {
                changes.insert("post_title".into(), raw.clone());
            }
        }
        Ok(Ok(changes))
    }

    /// `prepare_item_for_response( $post, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, post: &Post, request: &RestRequest) -> RfResult<RestResponse> {
        let raw = user_config(&post.post_content);
        let theme_json = raw.as_ref().map(|r| ThemeJson::new(ctx, r, "custom"));
        let config = theme_json.as_ref().map(|t| t.get_raw_data().clone()).unwrap_or(Value::Null);
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        if inc(&fields, "id") {
            data.insert("id".into(), json!(post.id));
        }
        if inc(&fields, "title") {
            data.insert("title".into(), json!([]));
        }
        if inc(&fields, "title.raw") {
            set2(&mut data, "title", "raw", json!(post.post_title));
        }
        if inc(&fields, "title.rendered") {
            set2(&mut data, "title", "rendered", json!(rendered_title(ctx, post)));
        }
        if inc(&fields, "settings") {
            data.insert("settings".into(), non_empty_or_obj(&config, "settings"));
        }
        if inc(&fields, "styles") {
            data.insert("styles".into(), non_empty_or_obj(&config, "styles"));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let mut links = self.prepare_links(ctx, post.id)?;
            if let Some(tj) = &theme_json {
                let uris = resolver::get_resolved_theme_uris(ctx, tj);
                if !uris.is_empty() {
                    links.insert("https://api.w.org/theme-file".into(), Value::Array(uris));
                }
            }
            response.add_links(&links);
            if let Some(href) = links.get("self").and_then(|s| s.get("href")).and_then(Value::as_str).filter(|h| !h.is_empty()) {
                for rel in self.get_available_actions(ctx) {
                    response.add_link(&rel, href, Map::new());
                }
            }
        }
        Ok(response)
    }

    /// `prepare_links( $id )`.
    pub fn prepare_links(&self, ctx: &Ctx, id: u64) -> RfResult<Map<String, Value>> {
        let base = format!("{}/{}", self.namespace, self.rest_base);
        let mut links = Map::new();
        links.insert("self".into(), link(rest_url(ctx, &format!("{base}/{id}"))));
        links.insert("about".into(), link(rest_url(ctx, &format!("wp/v2/types/{}", self.post_type))));
        if rf_models::post_types::post_type_supports(ctx, &self.post_type, "revisions") {
            let count = rf_models::revisions::wp_get_latest_revision_id_and_total_count(ctx, id)?.map(|(_, c)| c).unwrap_or(0);
            links.insert("version-history".into(), json!({"href": rest_url(ctx, &format!("/{base}/{id}/revisions")), "count": count}));
        }
        Ok(links)
    }

    /// `get_available_actions( $post, $request )`.
    pub fn get_available_actions(&self, ctx: &Ctx) -> Vec<String> {
        let mut rels = Vec::new();
        if let Some(pt) = rf_models::post_types::get_post_type_object(ctx, &self.post_type)
            && can(ctx, pt.cap_of("publish_posts"))
        {
            rels.push("https://api.w.org/action-publish".to_string());
        }
        if can(ctx, "edit_css") {
            rels.push("https://api.w.org/action-edit-css".to_string());
        }
        rels
    }

    /// `get_theme_item_permissions_check( $request )`.
    pub fn get_theme_item_permissions_check(&self, ctx: &Ctx, _request: &RestRequest) -> RfResult<bool> {
        if can(ctx, "edit_posts") || can_edit_any_rest_post_type(ctx) || can(ctx, "edit_theme_options") {
            return Ok(true);
        }
        err("rest_cannot_read_global_styles", t(ctx, "Sorry, you are not allowed to access the global styles on this site."), auth_code(ctx))
    }

    fn check_theme(ctx: &Ctx, request: &RestRequest) -> RfResult<()> {
        if request.get_param("stylesheet") != json!(rf_theme::get_stylesheet(ctx)) {
            return err("rest_theme_not_found", t(ctx, "Theme not found."), 404);
        }
        Ok(())
    }

    /// `get_theme_item( $request )`.
    pub fn get_theme_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        Self::check_theme(ctx, request)?;
        let theme = resolver::get_merged_data(ctx, "theme");
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        if inc(&fields, "settings") {
            data.insert("settings".into(), theme.get_settings());
        }
        if inc(&fields, "styles") {
            data.insert("styles".into(), theme.get_raw_data().get("styles").cloned().unwrap_or_else(empty_list));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        if inc(&fields, "_links") || inc(&fields, "_embedded") {
            let mut links = Map::new();
            links.insert("self".into(), link(rest_url(ctx, &format!("{}/{}/themes/{}", self.namespace, self.rest_base, param(request, "stylesheet")))));
            let uris = resolver::get_resolved_theme_uris(ctx, &theme);
            if !uris.is_empty() {
                links.insert("https://api.w.org/theme-file".into(), Value::Array(uris));
            }
            response.add_links(&links);
        }
        Ok(response)
    }

    /// `get_theme_items( $request )`.
    pub fn get_theme_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        Self::check_theme(ctx, request)?;
        let partials = resolver::get_style_variations(ctx, "block");
        resolver::wp_register_block_style_variations_from_theme_json_partials(ctx, &partials);
        let mut out = Vec::new();
        for variation in resolver::get_style_variations(ctx, "theme") {
            let tj = ThemeJson::new(ctx, &variation, "theme");
            let uris = resolver::get_resolved_theme_uris(ctx, &tj);
            let mut data = RestResponse::new(variation);
            if !uris.is_empty() {
                let mut links = Map::new();
                links.insert("https://api.w.org/theme-file".into(), Value::Array(uris));
                data.add_links(&links);
            }
            out.push(rf_rest::controller::prepare_response_for_collection(ctx, &data)?);
        }
        Ok(RestResponse::new(Value::Array(out)))
    }
}

/// `get_the_title()` with the protected / private title formats reduced to `%s`.
fn rendered_title(ctx: &Ctx, post: &Post) -> String {
    rf_core::hooks::apply_filters_str(ctx, "the_title", post.post_title.clone(), &[json!(post.id)])
}

/// `validate_custom_css( $css )`.
pub fn validate_custom_css(ctx: &Ctx, css: &Value) -> Result<(), WpError> {
    let Value::String(css) = css else {
        return Err(wp_error("rest_custom_css_invalid_type", t(ctx, "CSS must be a string."), 400));
    };
    let b = css.as_bytes();
    let len = b.len();
    let mut at = 0;
    while at < len {
        if b[at] != b'<' {
            at += 1;
            continue;
        }
        let remaining = len - at;
        let n = remaining.min(7);
        if b[at..at + n].eq_ignore_ascii_case(&b"</style"[..n]) {
            if remaining < 8 {
                let s = String::from_utf8_lossy(&b[at..]).into_owned();
                return Err(wp_error("rest_custom_css_illegal_markup", t(ctx, "The CSS must not end in \"%s\".").replacen("%s", &rf_formatting::escape::esc_html(ctx, &s), 1), 400));
            }
            if b" \t\x0c\r\n/>".contains(&b[at + 7]) {
                let s = String::from_utf8_lossy(&b[at..at + 8]).into_owned();
                return Err(wp_error("rest_custom_css_illegal_markup", t(ctx, "The CSS must not contain \"%s\".").replacen("%s", &rf_formatting::escape::esc_html(ctx, &s), 1), 400));
            }
        }
        at += 1;
    }
    Ok(())
}

/// The global styles controller as the parent of its revisions controller.
pub struct GlobalStylesParent(pub Rc<GlobalStylesController>);

impl ParentController for GlobalStylesParent {
    fn get_item_schema(&self, ctx: &Ctx) -> Value {
        self.0.get_item_schema(ctx)
    }
    fn get_endpoint_args_for_item_schema(&self, ctx: &Ctx, method: &str) -> indexmap::IndexMap<String, RestArg> {
        args(Value::Object(self.0.get_endpoint_args_for_item_schema(ctx, method)))
    }
    fn update_item_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.0.update_item_permissions_check(ctx, request)
    }
    fn prepare_item_for_database(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<Result<Map<String, Value>, WpError>> {
        self.0.prepare_item_for_database(ctx, request)
    }
}

/// `WP_REST_Global_Styles_Revisions_Controller`.
pub struct GlobalStylesRevisionsController {
    native: Rc<RevisionsController>,
    schema: SchemaCache,
}

impl RestController for GlobalStylesRevisionsController {
    fn namespace(&self) -> String {
        self.native.namespace.clone()
    }
    fn rest_base(&self) -> String {
        "revisions".into()
    }
    fn schema_cache(&self) -> &SchemaCache {
        &self.schema
    }
    fn build_item_schema(&self, ctx: &Ctx) -> Value {
        let mut s = jschema(ctx, include_str!("schemas/global_styles_revision.json"));
        s["title"] = json!(format!("{}-revision", self.native.parent_post_type));
        s
    }
    fn get_collection_params(&self, ctx: &Ctx) -> Map<String, Value> {
        let mut q = self.native.get_collection_params(ctx);
        for k in ["exclude", "include", "search", "order", "orderby"] {
            q.shift_remove(k);
        }
        q
    }
}

impl GlobalStylesRevisionsController {
    /// `new WP_REST_Global_Styles_Revisions_Controller( $parent_post_type )`.
    pub fn new(ctx: &Ctx, post_type: &str) -> GlobalStylesRevisionsController {
        GlobalStylesRevisionsController { native: Rc::new(RevisionsController::new(ctx, post_type)), schema: SchemaCache::default() }
    }

    /// `register_routes()`.
    pub fn register_routes(self: &Rc<Self>, ctx: &Ctx) {
        let ns = self.namespace();
        let base = self.native.parent_base.clone();
        let e = ep(self, READABLE, Self::get_items, Self::get_items_permissions_check).args(args(Value::Object(self.get_collection_params(ctx))));
        let ra = route_args(vec![e], json!({"parent": {"description": t(ctx, "The ID for the parent of the revision."), "type": "integer"}}), Some(public_schema_cb(self)));
        route(ctx, &ns, &format!("/{base}/(?P<parent>[\\d]+)/revisions"), ra);
        let e = ep(self, READABLE, Self::get_item, Self::get_items_permissions_check).args(args(json!({"context": self.get_context_param(ctx, json!({"default": "view"}))})));
        let ra = route_args(
            vec![e],
            json!({
                "parent": {"description": t(ctx, "The ID for the parent of the global styles revision."), "type": "integer"},
                "id": {"description": t(ctx, "Unique identifier for the global styles revision."), "type": "integer"}
            }),
            Some(public_schema_cb(self)),
        );
        route(ctx, &ns, &format!("/{base}/(?P<parent>[\\d]+)/revisions/(?P<id>[\\d]+)"), ra);
    }

    /// `get_items_permissions_check( $request )`.
    pub fn get_items_permissions_check(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<bool> {
        self.native.get_items_permissions_check(ctx, request)
    }

    fn not_found<T>(ctx: &Ctx) -> RfResult<T> {
        err("rest_global_styles_not_found", t(ctx, "Cannot find user global styles revisions."), 404)
    }

    /// `get_items( $request )`.
    pub fn get_items(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let parent = self.native.get_parent(ctx, &request.get_param("parent"))?;
        if user_config(&parent.post_content).is_none() {
            return Self::not_found(ctx);
        }
        let is_head = request.is_method("HEAD");
        let int = rf_rest::util::int;
        let (revisions, total, max_pages, page): (Vec<Post>, u64, u64, i64);
        if rf_models::revisions::wp_revisions_enabled(ctx, &parent) {
            let registered = self.get_collection_params(ctx);
            let mut q = Map::new();
            q.insert("post_parent".into(), json!(parent.id));
            q.insert("post_type".into(), json!("revision"));
            q.insert("post_status".into(), json!("inherit"));
            q.insert("posts_per_page".into(), json!(-1));
            q.insert("orderby".into(), json!("date ID"));
            q.insert("order".into(), json!("DESC"));
            for (api, wp) in [("offset", "offset"), ("page", "paged"), ("per_page", "posts_per_page")] {
                if registered.contains_key(api) && request.isset(api) {
                    q.insert(wp.into(), request.get_param(api));
                }
            }
            if is_head {
                q.insert("fields".into(), json!("ids"));
                q.insert("update_post_term_cache".into(), json!(false));
                q.insert("update_post_meta_cache".into(), json!(false));
            }
            let qr = rf_rest::controllers::posts_query::query(ctx, &q)?;
            let offset = q.get("offset").map(int).unwrap_or(0);
            page = q.get("paged").map(int).unwrap_or(0);
            let mut total_revisions = qr.found_posts;
            if total_revisions < 1 {
                q.shift_remove("paged");
                q.shift_remove("offset");
                q.insert("fields".into(), json!("ids"));
                q.insert("posts_per_page".into(), json!(1));
                q.insert("update_post_meta_cache".into(), json!(false));
                q.insert("update_post_term_cache".into(), json!(false));
                total_revisions = rf_rest::controllers::posts_query::query(ctx, &q)?.found_posts;
            }
            let mp = if qr.posts_per_page > 0 {
                total_revisions.div_ceil(qr.posts_per_page as u64)
            } else if total_revisions > 0 {
                1
            } else {
                0
            };
            if total_revisions > 0 {
                if offset >= total_revisions as i64 {
                    return err("rest_revision_invalid_offset_number", t(ctx, "The offset number requested is larger than or equal to the number of available revisions."), 400);
                } else if offset == 0 && page > mp as i64 {
                    return err("rest_revision_invalid_page_number", t(ctx, "The page number requested is larger than the number of pages available."), 400);
                }
            }
            revisions = if is_head { Vec::new() } else { qr.posts };
            total = total_revisions;
            max_pages = mp;
        } else {
            revisions = Vec::new();
            total = 0;
            max_pages = 0;
            page = int(&request.get_param("page"));
        }
        let mut response = if is_head {
            RestResponse::new(json!([]))
        } else {
            let mut out = Vec::new();
            for r in &revisions {
                let item = self.prepare_item_for_response(ctx, r, request)?;
                out.push(self.prepare_response_for_collection(ctx, &item)?);
            }
            RestResponse::new(Value::Array(out))
        };
        response.header("X-WP-Total", json!(total), true);
        response.header("X-WP-TotalPages", json!(max_pages), true);
        let base_path = rest_url(ctx, &format!("{}/{}/{}/revisions", self.native.namespace, self.native.parent_base, int(&request.get_param("parent"))));
        let params = request.get_query_params();
        let base = rf_rest::util::add_query_args(&rf_rest::util::to_map(&rf_rest::util::urlencode_deep(&Value::Object(params))), &base_path);
        if page > 1 {
            let prev = (page - 1).min(max_pages as i64);
            response.link_header("prev", &rf_rest::util::add_query_arg("page", &prev.to_string(), &base), &[]);
        }
        if (max_pages as i64) > page {
            response.link_header("next", &rf_rest::util::add_query_arg("page", &(page + 1).to_string(), &base), &[]);
        }
        Ok(response)
    }

    /// `get_item( $request )` (revisions controller).
    pub fn get_item(&self, ctx: &Ctx, request: &RestRequest) -> RfResult<RestResponse> {
        let parent = self.native.get_parent(ctx, &request.get_param("parent"))?;
        let revision = self.native.get_revision(ctx, &request.get_param("id"))?;
        if parent.id != revision.post_parent {
            return err(
                "rest_revision_parent_id_mismatch",
                t(ctx, "The revision does not belong to the specified parent with id of \"%d\"").replacen("%d", &parent.id.to_string(), 1),
                404,
            );
        }
        self.prepare_item_for_response(ctx, &revision, request)
    }

    /// `prepare_item_for_response( $post, $request )`.
    pub fn prepare_item_for_response(&self, ctx: &Ctx, post: &Post, request: &RestRequest) -> RfResult<RestResponse> {
        if request.is_method("HEAD") {
            return Ok(RestResponse::new(json!([])));
        }
        let parent = self.native.get_parent(ctx, &request.get_param("parent")).ok();
        let Some(config) = user_config(&post.post_content) else { return Self::not_found(ctx) };
        let fields = self.get_fields_for_response(ctx, request);
        let mut data = Map::new();
        let mut theme_json = None;
        if truthy(config.get("styles").unwrap_or(&Value::Null)) || truthy(config.get("settings").unwrap_or(&Value::Null)) {
            if config.pointer("/styles/blocks").is_some_and(truthy) {
                let variations = resolver::get_style_variations(ctx, "block");
                resolver::wp_register_block_style_variations_from_theme_json_partials(ctx, &variations);
            }
            let tj = ThemeJson::new(ctx, &config, "custom");
            let raw = tj.get_raw_data().clone();
            if inc(&fields, "settings") {
                data.insert("settings".into(), non_empty_or_obj(&raw, "settings"));
            }
            if inc(&fields, "styles") {
                data.insert("styles".into(), non_empty_or_obj(&raw, "styles"));
            }
            theme_json = Some(tj);
        }
        let date = RevisionsController::prepare_date_response;
        if inc(&fields, "author") {
            data.insert("author".into(), json!(post.post_author));
        }
        if inc(&fields, "date") {
            data.insert("date".into(), date(ctx, &post.post_date_gmt, Some(&post.post_date)));
        }
        if inc(&fields, "date_gmt") {
            data.insert("date_gmt".into(), date(ctx, &post.post_date_gmt, None));
        }
        if inc(&fields, "id") {
            data.insert("id".into(), json!(post.id));
        }
        if inc(&fields, "modified") {
            data.insert("modified".into(), date(ctx, &post.post_modified_gmt, Some(&post.post_modified)));
        }
        if inc(&fields, "modified_gmt") {
            data.insert("modified_gmt".into(), date(ctx, &post.post_modified_gmt, None));
        }
        if inc(&fields, "parent") {
            data.insert("parent".into(), json!(parent.as_ref().map(|p| p.id).unwrap_or(0)));
        }
        let data = self.add_additional_fields_to_object(ctx, Value::Object(data), request)?;
        let data = self.filter_response_by_context(ctx, data, &context_of(request));
        let mut response = RestResponse::new(data);
        // `get_resolved_theme_uris( null )` gives no URIs.
        if let Some(tj) = &theme_json {
            let uris = resolver::get_resolved_theme_uris(ctx, tj);
            if !uris.is_empty() {
                let mut links = Map::new();
                links.insert("https://api.w.org/theme-file".into(), Value::Array(uris));
                response.add_links(&links);
            }
        }
        Ok(response)
    }
}
