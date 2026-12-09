//! `wp-admin/site-editor.php`: the site editor (redirects of the old URLs, editor settings,
//! REST preloads, block definitions and the enqueued editor assets).
//!
//! The preloaded REST responses come from whatever routes are registered: the
//! templates / template parts / global styles / navigation / pattern-category routes belong to
//! rf-rest-site, so without it those preload entries hold that request's error response.

use crate::block_editor::{BlockEditorContext, block_editor_rest_api_preload, get_block_editor_server_block_settings, get_block_editor_settings, get_block_editor_theme_styles, json_hex_tag};
use crate::util::*;
use rf_admin::template::{NoticeArgs, wp_admin_notice};
use rf_core::hooks::{add_filter, apply_filters, do_action};
use rf_core::util::{add_query_arg, remove_query_arg};
use rf_core::{Ctx, Map, Response, RfResult, Value};
use serde_json::json;

/// `$_REQUEST[ $key ]` as a string (`None` when unset).
fn request(ctx: &Ctx, key: &str) -> Option<String> {
    req(ctx, key)
}

fn empty(v: &Option<String>) -> bool {
    v.as_deref().is_none_or(|s| s.is_empty() || s == "0")
}

/// `_wp_get_site_editor_redirection_url()`: `None` for PHP's `false`.
pub fn wp_get_site_editor_redirection_url(ctx: &Ctx) -> Option<String> {
    let query = ctx.req.query_string.clone();
    if request(ctx, "p").is_some() || query.is_empty() {
        return None;
    }
    let uri = ctx.request_uri();
    let here = |args: &[(&str, &str)]| add_query_arg(&args.iter().map(|(k, v)| (*k, Some(*v))).collect::<Vec<_>>(), &uri);
    let without = |keys: &[&str], args: &[(&str, &str)]| {
        add_query_arg(&args.iter().map(|(k, v)| (*k, Some(*v))).collect::<Vec<_>>(), &remove_query_arg(keys, &uri))
    };
    let post_type = request(ctx, "postType");
    let post_id = request(ctx, "postId");
    let canvas = request(ctx, "canvas");
    let path = request(ctx, "path");
    let pt = post_type.as_deref();
    let id = post_id.clone().unwrap_or_default();
    if pt == Some("wp_navigation") && !empty(&post_id) {
        return Some(without(&["postType", "postId"], &[("p", &format!("/wp_navigation/{id}"))]));
    }
    if pt == Some("wp_navigation") && empty(&post_id) {
        return Some(without(&["postType"], &[("p", "/navigation")]));
    }
    if path.as_deref() == Some("/wp_global_styles") {
        return Some(without(&["path"], &[("p", "/styles")]));
    }
    if pt == Some("page") && (empty(&canvas) || empty(&post_id)) {
        return Some(without(&["postType"], &[("p", "/page")]));
    }
    if pt == Some("page") && !empty(&post_id) {
        return Some(without(&["postType", "postId"], &[("p", &format!("/page/{id}"))]));
    }
    if pt == Some("wp_template") && (empty(&canvas) || empty(&post_id)) {
        return Some(without(&["postType"], &[("p", "/template")]));
    }
    if pt == Some("wp_template") && !empty(&post_id) {
        return Some(without(&["postType", "postId"], &[("p", &format!("/wp_template/{id}"))]));
    }
    if pt == Some("wp_block") && (empty(&canvas) || empty(&post_id)) {
        return Some(without(&["postType"], &[("p", "/pattern")]));
    }
    if pt == Some("wp_block") && !empty(&post_id) {
        return Some(without(&["postType", "postId"], &[("p", &format!("/wp_block/{id}"))]));
    }
    if pt == Some("wp_template_part") && (empty(&canvas) || empty(&post_id)) {
        return Some(here(&[("p", "/pattern")]));
    }
    if pt == Some("wp_template_part") && !empty(&post_id) {
        return Some(without(&["postType", "postId"], &[("p", &format!("/wp_template_part/{id}"))]));
    }
    match path.as_deref() {
        Some("/wp_template_part/all") => return Some(without(&["path"], &[("p", "/pattern"), ("postType", "wp_template_part")])),
        Some("/page") => return Some(without(&["path"], &[("p", "/page")])),
        Some("/wp_template") => return Some(without(&["path"], &[("p", "/template")])),
        Some("/patterns") => return Some(without(&["path"], &[("p", "/pattern")])),
        Some("/navigation") => return Some(without(&["path"], &[("p", "/navigation")])),
        _ => {}
    }
    Some(here(&[("p", "/")]))
}

/// `is_numeric()` for a query value (PHP 8: leading and trailing whitespace allowed).
fn is_numeric(s: &str) -> bool {
    let t = s.trim_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let t = t.strip_prefix(['+', '-']).unwrap_or(t);
    let (mant, exp) = match t.find(['e', 'E']) {
        Some(i) => (&t[..i], Some(&t[i + 1..])),
        None => (t, None),
    };
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    let (a, b) = match mant.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (mant, None),
    };
    let mant_ok = digits(a) && b.is_none_or(digits) && !(a.is_empty() && b.is_none_or(str::is_empty));
    let exp_ok = exp.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && digits(e)
    });
    mant_ok && exp_ok
}

/// `wp-admin/site-editor.php`.
pub fn site_editor_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "edit_theme_options") {
        let m = format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), __(ctx, "Sorry, you are not allowed to edit theme options on this site."));
        return Err(die_status(ctx, &m, 403));
    }
    if let Some(to) = wp_get_site_editor_redirection_url(ctx) {
        return Err(safe_redirect_exit(ctx, &to));
    }
    rf_admin::state::set_title(ctx, &_x(ctx, "Editor", "site editor title tag"));
    rf_admin::state::set_parent_file(ctx, "themes.php");
    if let Some(s) = rf_admin::screen::get_current_screen(ctx) {
        s.borrow_mut().set_block_editor(true);
    }
    add_filter(ctx, "admin_body_class", "site-editor::is-fullscreen-mode", 10, |_, v, _| json!(format!("{} is-fullscreen-mode", vs(&v))));
    let mut template_types = Vec::new();
    for (slug, mut t) in rf_theme::block_templates::get_default_block_template_types(ctx) {
        t["slug"] = json!(slug);
        template_types.push(t);
    }
    let mut ectx = BlockEditorContext { name: "core/edit-site".into(), post: None };
    let post_id = get(ctx, "postId");
    if let Some(id) = post_id.as_deref().filter(|v| !v.is_empty() && *v != "0" && is_numeric(v)) {
        let id = rf_core::php::intval(id).max(0) as u64;
        ectx.post = rf_models::posts::get_post(ctx, id)?;
    } else if let Some(p) = get(ctx, "p")
        && let Some(c) = regex::Regex::new(r"^/page/(\d+)$").expect("regex").captures(&p)
    {
        let id = rf_core::php::intval(&c[1]).max(0) as u64;
        ectx.post = rf_models::posts::get_post(ctx, id)?;
    }
    let mut custom = Map::new();
    custom.insert("siteUrl".into(), json!(rf_core::links::site_url(ctx, "")));
    custom.insert("postsPerPage".into(), rf_core::options::get_option(ctx, "posts_per_page"));
    custom.insert("styles".into(), Value::Array(get_block_editor_theme_styles(ctx)));
    custom.insert("defaultTemplateTypes".into(), Value::Array(template_types));
    custom.insert("defaultTemplatePartAreas".into(), Value::Array(rf_theme::block_templates::get_allowed_block_template_part_areas(ctx)));
    custom.insert("supportsLayout".into(), json!(rf_themejson::theme_env::wp_theme_has_theme_json(ctx)));
    custom.insert(
        "supportsTemplatePartsMode".into(),
        json!(!rf_theme::wp_is_block_theme(ctx) && rf_theme::supports::current_theme_supports(ctx, "block-template-parts", &[])),
    );
    let patterns: Vec<Value> = rf_blocks::patterns::get_all_registered_block_patterns(ctx, true).into_iter().map(Value::Object).collect();
    let cats: Vec<Value> = rf_blocks::patterns::get_all_registered_block_pattern_categories(ctx, true).into_iter().map(Value::Object).collect();
    custom.insert("__experimentalAdditionalBlockPatterns".into(), Value::Array(patterns));
    custom.insert("__experimentalAdditionalBlockPatternCategories".into(), Value::Array(cats));
    let settings = get_block_editor_settings(ctx, custom, &ectx);
    if let Some(pt) = get(ctx, "postType")
        && post_id.is_none()
        && rf_models::post_types::get_post_type_object(ctx, &pt).is_none()
    {
        return Err(die(ctx, &__(ctx, "Invalid post type.")));
    }
    let gs_id = rf_themejson::resolver::get_user_global_styles_post_id(ctx).map(|i| i.to_string()).unwrap_or_default();
    let theme = rf_theme::dirs::get_stylesheet(ctx);
    let items = |pt: &str| rf_rest::api::rest_get_route_for_post_type_items(ctx, pt);
    let nav = items("wp_navigation");
    let mut paths = vec![
        json!([items("attachment"), "OPTIONS"]),
        json!([items("page"), "OPTIONS"]),
        json!("/wp/v2/types?context=view"),
        json!("/wp/v2/types/wp_template?context=edit"),
        json!("/wp/v2/types/wp_template_part?context=edit"),
        json!("/wp/v2/templates?context=edit&per_page=-1"),
        json!("/wp/v2/template-parts?context=edit&per_page=-1"),
        json!("/wp/v2/themes?context=edit&status=active"),
        json!(format!("/wp/v2/global-styles/{gs_id}?context=edit")),
        json!([format!("/wp/v2/global-styles/{gs_id}"), "OPTIONS"]),
        json!(format!("/wp/v2/global-styles/themes/{theme}?context=view")),
        json!(format!("/wp/v2/global-styles/themes/{theme}/variations?context=view")),
        json!([nav.clone(), "OPTIONS"]),
        json!([
            add_query_arg(
                &[
                    ("context", Some("edit")),
                    ("per_page", Some("100")),
                    ("order", Some("desc")),
                    ("orderby", Some("date")),
                    ("status[0]", Some("publish")),
                    ("status[1]", Some("draft")),
                ],
                &nav
            ),
            "GET"
        ]),
        json!("/wp/v2/settings"),
        json!(["/wp/v2/settings", "OPTIONS"]),
        json!("/wp/v2/block-patterns/categories"),
        json!("/?_fields=description,gmt_offset,home,image_max_bit_depth,image_sizes,image_size_threshold,image_strip_meta,name,site_icon,site_icon_url,site_logo,timezone_string,url,page_for_posts,page_on_front,show_on_front"),
    ];
    if let Some(post) = &ectx.post {
        let route = rf_rest::api::rest_get_route_for_post_obj(ctx, post);
        if !route.is_empty() {
            paths.push(json!(add_query_arg(&[("context", Some("edit"))], &route)));
            if post.post_type == "page" {
                let slug = if post.post_name.is_empty() { "page".to_string() } else { format!("page-{}", post.post_name) };
                paths.push(json!(add_query_arg(&[("slug", Some(&slug))], "/wp/v2/templates/lookup")));
            }
        }
    } else {
        paths.push(json!("/wp/v2/templates/lookup?slug=front-page"));
        paths.push(json!("/wp/v2/templates/lookup?slug=home"));
    }
    block_editor_rest_api_preload(ctx, paths, &ectx)?;
    let inline = |handle: &str, data: &str| rf_assets::scripts::wp_add_inline_script(ctx, handle, data, "after");
    inline(
        "wp-edit-site",
        &format!(
            "wp.domReady( function() {{\n\t\t\twp.editSite.initializeEditor( \"site-editor\", {} );\n\t\t}} );",
            json_hex_tag(&Value::Object(settings.clone()))
        ),
    );
    inline("wp-blocks", &format!("wp.blocks.unstable__bootstrapServerSideBlockDefinitions({});", json_hex_tag(&get_block_editor_server_block_settings(ctx))));
    let sources = rf_blocks::bindings::get_all_registered_block_bindings_sources(ctx);
    if !sources.is_empty() {
        let list: Vec<Value> = sources
            .iter()
            .map(|s| json!({"name": s.name, "label": s.label, "usesContext": s.uses_context.clone().map(|u| json!(u)).unwrap_or(Value::Null)}))
            .collect();
        inline("wp-blocks", &format!("for ( const source of {} ) {{ wp.blocks.registerBlockBindingsSource( source ); }}", json_hex_tag(&Value::Array(list))));
    }
    inline("wp-blocks", &format!("wp.blocks.setCategories( {} );", json_hex_tag(settings.get("blockCategories").unwrap_or(&json!([])))));
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-edit-site");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-format-library");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-edit-site");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-format-library");
    rf_media::js::wp_enqueue_media(ctx, None)?;
    if rf_theme::supports::current_theme_supports(ctx, "wp-block-styles", &[]) && rf_theme::mods::editor_styles(ctx).is_empty() {
        rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-block-library-theme");
    }
    do_action(ctx, "enqueue_block_editor_assets", &[]);
    admin_header(ctx)?;
    e(ctx, "\n<div class=\"edit-site\" id=\"site-editor\">\n\t\t<div class=\"wrap hide-if-js site-editor-no-js\">\n\t\t<h1 class=\"wp-heading-inline\">");
    e(ctx, &__(ctx, "Edit Site"));
    e(ctx, "</h1>\n\t\t");
    let message = vs(&apply_filters(
        ctx,
        "site_editor_no_javascript_message",
        json!(__(ctx, "The site editor requires JavaScript. Please enable JavaScript in your browser settings.")),
        &[rf_query::state::global_post(ctx).map(|p| p.to_value()).unwrap_or(Value::Null)],
    ));
    wp_admin_notice(ctx, &message, &NoticeArgs { kind: "error".into(), additional_classes: vec!["hide-if-js".into()], ..Default::default() });
    e(ctx, "\t</div>\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}
