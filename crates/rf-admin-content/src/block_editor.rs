//! The block editor server API (wp-includes/block-editor.php and the block editor helpers of
//! wp-admin/includes/post.php): block categories, `get_block_editor_settings()`,
//! `_wp_get_iframed_editor_assets()`, `block_editor_rest_api_preload()`,
//! `get_block_editor_server_block_settings()`, plus `wp_enqueue_editor()`
//! (`_WP_Editors::enqueue_default_editor()`).

use crate::util::*;
use rf_core::hooks::{add_action, add_filter, apply_filters, did_action, do_action, has_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::types::Post;

/// `WP_Block_Editor_Context`.
#[derive(Clone, Debug)]
pub struct BlockEditorContext {
    /// `$name` (default `core/edit-post`).
    pub name: String,
    /// `$post`.
    pub post: Option<Post>,
}

impl BlockEditorContext {
    /// `new WP_Block_Editor_Context( array( 'post' => $post ) )`.
    pub fn for_post(post: &Post) -> Self {
        BlockEditorContext { name: "core/edit-post".into(), post: Some(post.clone()) }
    }

    /// The object as a hook argument.
    pub fn to_value(&self) -> Value {
        json!({"name": self.name, "post": self.post.as_ref().map(Post::to_value).unwrap_or(Value::Null)})
    }
}

/// `wp_json_encode( $v, JSON_HEX_TAG | JSON_UNESCAPED_SLASHES )` (PHP array shapes).
pub fn json_hex_tag(v: &Value) -> String {
    use rf_blocks::php_json::{PhpJsonFlags, php_json_encode, php_shape};
    php_json_encode(&php_shape(v), PhpJsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() })
}

/// `get_default_block_categories()`.
pub fn get_default_block_categories(ctx: &Ctx) -> Value {
    let cats = [
        ("text", "Text"),
        ("media", "Media"),
        ("design", "Design"),
        ("widgets", "Widgets"),
        ("theme", "Theme"),
        ("embed", "Embeds"),
        ("reusable", "Patterns"),
    ];
    Value::Array(
        cats.iter()
            .map(|(slug, t)| json!({"slug": slug, "title": rf_l10n::_x(ctx, t, "block category", "default"), "icon": null}))
            .collect(),
    )
}

/// `get_block_categories( $block_editor_context )`.
pub fn get_block_categories(ctx: &Ctx, ectx: &BlockEditorContext) -> Value {
    let cats = get_default_block_categories(ctx);
    let mut cats = apply_filters(ctx, "block_categories_all", cats, &[ectx.to_value()]);
    if let Some(p) = &ectx.post {
        cats = apply_filters(ctx, "block_categories", cats, &[p.to_value()]);
    }
    cats
}

/// `get_allowed_block_types( $block_editor_context )`.
pub fn get_allowed_block_types(ctx: &Ctx, ectx: &BlockEditorContext) -> Value {
    let mut v = apply_filters(ctx, "allowed_block_types_all", json!(true), &[ectx.to_value()]);
    if let Some(p) = &ectx.post {
        v = apply_filters(ctx, "allowed_block_types", v, &[p.to_value()]);
    }
    v
}

/// `get_default_block_editor_settings()`.
pub fn get_default_block_editor_settings(ctx: &Ctx) -> Map<String, Value> {
    let mut max_upload_size = 0;
    if can(ctx, "upload_files") {
        max_upload_size = rf_media::upload::wp_max_upload_size(ctx).max(0);
    }
    let names = json!({
        "thumbnail": __(ctx, "Thumbnail"),
        "medium": __(ctx, "Medium"),
        "large": __(ctx, "Large"),
        "full": __(ctx, "Full Size"),
    });
    let names = apply_filters(ctx, "image_size_names_choose", names, &[]);
    let names: Vec<(String, Value)> = match names {
        Value::Object(m) => m.into_iter().collect(),
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
        _ => Vec::new(),
    };
    let sizes: Vec<Value> = names.iter().map(|(k, v)| json!({"slug": k, "name": v})).collect();
    let default_size = to_php_string(&rf_core::options::get_option(ctx, "image_default_size"));
    let default_size = if default_size.is_empty() { "large".to_string() } else { default_size };
    let image_default_size = if names.iter().any(|(k, _)| *k == default_size) { default_size } else { "large".into() };
    let all_sizes = rf_models::attachments::wp_get_registered_image_subsizes(ctx);
    let mut dims = Map::new();
    for (k, _) in &names {
        if let Some(v) = all_sizes.get(k) {
            dims.insert(k.clone(), v.clone());
        }
    }
    let file = ctx.cfg().web_root.join("wp-includes/css/dist/block-editor/default-editor-styles.css");
    let default_styles = match std::fs::read_to_string(file) {
        Ok(c) if !c.is_empty() => json!([{"css": c}]),
        _ => json!([]),
    };
    let mimes: Map<String, Value> = rf_formatting::sanitize::get_allowed_mime_types(ctx).into_iter().map(|(k, v)| (k, json!(v))).collect();
    let mut s = Map::new();
    s.insert("alignWide".into(), rf_theme::supports::get_theme_support(ctx, "align-wide"));
    s.insert("allowedBlockTypes".into(), json!(true));
    s.insert("allowedMimeTypes".into(), Value::Object(mimes));
    s.insert("defaultEditorStyles".into(), default_styles);
    s.insert("blockCategories".into(), get_default_block_categories(ctx));
    s.insert("isRTL".into(), json!(rf_l10n::is_rtl(ctx)));
    s.insert("imageDefaultSize".into(), json!(image_default_size));
    s.insert("imageDimensions".into(), Value::Object(dims));
    s.insert("imageEditing".into(), json!(true));
    s.insert("imageSizes".into(), Value::Array(sizes));
    s.insert("maxUploadFileSize".into(), json!(max_upload_size));
    s.insert("__experimentalDashboardLink".into(), json!(admin_url(ctx, "/")));
    s.insert("__unstableGalleryWithImageBlocks".into(), json!(true));
    if let Value::Object(t) = rf_themejson::theme_env::get_classic_theme_supports_block_editor_settings(ctx) {
        for (k, v) in t {
            s.insert(k, v);
        }
    }
    s
}

/// `get_block_editor_theme_styles()` (remote editor styles are not fetched).
pub fn get_block_editor_theme_styles(ctx: &Ctx) -> Vec<Value> {
    let mut styles = Vec::new();
    let editor_styles = rf_theme::mods::editor_styles(ctx);
    if editor_styles.is_empty() || !rf_theme::supports::current_theme_supports(ctx, "editor-styles", &[]) {
        return styles;
    }
    let re = regex::Regex::new(r"^(https?:)?//").expect("regex");
    for style in editor_styles {
        if re.is_match(&style) {
            continue;
        }
        let file = rf_theme::dirs::get_theme_file_path(ctx, &style);
        if std::path::Path::new(&file).is_file() {
            styles.push(json!({
                "css": std::fs::read_to_string(&file).unwrap_or_default(),
                "baseURL": rf_theme::dirs::get_theme_file_uri(ctx, &style),
                "__unstableType": "theme",
                "isGlobalStyles": false,
            }));
        }
    }
    styles
}

fn reset_deps(d: &mut rf_assets::dependencies::Dependencies) {
    d.queue.clear();
    d.to_do.clear();
    d.done.clear();
    d.args.clear();
    d.groups.clear();
    d.group = 0;
}

/// Snapshot of `$wp_scripts` / `$wp_styles` (for the PHP `clone` / swap idioms).
pub struct AssetsBackup {
    scripts: rf_assets::scripts::WpScripts,
    styles: rf_assets::styles::WpStyles,
}

/// Clone `$wp_scripts` and `$wp_styles`.
pub fn backup_assets(ctx: &Ctx) -> AssetsBackup {
    AssetsBackup {
        scripts: rf_assets::scripts::wp_scripts(ctx).borrow().clone(),
        styles: rf_assets::styles::wp_styles(ctx).borrow().clone(),
    }
}

/// Put back a snapshot taken by [`backup_assets`]. The registered dependencies are PHP
/// objects shared between the instances, so changes made meanwhile to handles that were
/// already registered (inline data, translations…) are kept.
pub fn restore_assets(ctx: &Ctx, mut b: AssetsBackup) {
    {
        let cur = rf_assets::scripts::wp_scripts(ctx);
        let cur = cur.borrow();
        for (h, d) in b.scripts.deps.registered.iter_mut() {
            if let Some(n) = cur.deps.registered.get(h) {
                *d = n.clone();
            }
        }
    }
    {
        let cur = rf_assets::styles::wp_styles(ctx);
        let cur = cur.borrow();
        for (h, d) in b.styles.deps.registered.iter_mut() {
            if let Some(n) = cur.deps.registered.get(h) {
                *d = n.clone();
            }
        }
    }
    *rf_assets::scripts::wp_scripts(ctx).borrow_mut() = b.scripts;
    *rf_assets::styles::wp_styles(ctx).borrow_mut() = b.styles;
}

/// `_wp_get_iframed_editor_assets()`.
pub fn wp_get_iframed_editor_assets(ctx: &Ctx) -> Value {
    let saved = backup_assets(ctx);
    {
        let mut f = saved.scripts.clone();
        reset_deps(&mut f.deps);
        f.reset();
        f.in_footer.clear();
        f.do_concat = false;
        *rf_assets::scripts::wp_scripts(ctx).borrow_mut() = f;
        let mut f = saved.styles.clone();
        reset_deps(&mut f.deps);
        f.reset();
        f.do_concat = false;
        if rf_themejson::theme_env::wp_theme_has_theme_json(ctx) {
            f.deps.done = vec!["wp-reset-editor-styles".into()];
        }
        *rf_assets::styles::wp_styles(ctx).borrow_mut() = f;
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-polyfill");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-edit-blocks");
    if rf_theme::supports::current_theme_supports(ctx, "wp-block-styles", &[]) {
        rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-block-library-theme");
    }
    add_filter(ctx, "should_load_block_editor_scripts_and_styles", "__return_false", 10, |_, _, _| json!(false));
    do_action(ctx, "enqueue_block_assets", &[]);
    rf_core::hooks::remove_filter(ctx, "should_load_block_editor_scripts_and_styles", "__return_false", Some(10));
    for bt in rf_blocks::registry::get_all_block_types(ctx) {
        for h in bt.effective_editor_style_handles(ctx) {
            rf_assets::styles::wp_enqueue_style_handle(ctx, &h);
        }
    }
    let emoji = rf_core::hooks::get_callback(ctx, "wp_print_styles", "print_emoji_styles");
    if emoji.is_some() {
        rf_core::hooks::remove_filter(ctx, "wp_print_styles", "print_emoji_styles", None);
    }
    let styles = ctx.capture(|| {
        rf_assets::styles::wp_print_styles(ctx, None);
        ctx.echo(&rf_themejson::fonts::wp_print_font_faces(ctx, None));
        ctx.echo(&rf_themejson::fonts::wp_print_font_faces_from_style_variations(ctx));
    });
    if let Some((prio, cb)) = emoji {
        rf_core::hooks::add_filter_arc(ctx, "wp_print_styles", "print_emoji_styles", prio, cb);
    }
    let scripts = ctx.capture(|| {
        rf_assets::loader::wp_print_head_scripts(ctx);
        rf_assets::loader::wp_print_footer_scripts(ctx);
    });
    restore_assets(ctx, saved);
    json!({"styles": styles, "scripts": scripts})
}

fn wp_get_first_block<'a>(blocks: &'a [rf_blocks::parser::ParsedBlock], name: &str) -> Option<&'a rf_blocks::parser::ParsedBlock> {
    for b in blocks {
        if b.block_name.as_deref() == Some(name) {
            return Some(b);
        }
        if let Some(f) = wp_get_first_block(&b.inner_blocks, name) {
            return Some(f);
        }
    }
    None
}

/// `wp_get_post_content_block_attributes()` (`$post_ID` passed explicitly).
pub fn wp_get_post_content_block_attributes(ctx: &Ctx, post_id: u64) -> Option<Value> {
    if !rf_theme::wp_is_block_theme(ctx) || post_id == 0 {
        return None;
    }
    use rf_theme::block_templates::{TemplateQuery, get_block_templates};
    let mut slug = rf_models::posts::extras::get_page_template_slug(ctx, post_id).ok().flatten().unwrap_or_default();
    if slug.is_empty() {
        let (mut post_slug, mut page_slug) = ("singular", "singular");
        for t in get_block_templates(ctx, &TemplateQuery::default(), "wp_template") {
            match t.slug.as_deref() {
                Some("page") => page_slug = "page",
                Some("single") => post_slug = "single",
                _ => {}
            }
        }
        let pt = rf_models::posts::get_post_type(ctx, post_id).unwrap_or_default();
        slug = if pt.as_deref() == Some("page") { page_slug.into() } else { post_slug.into() };
    }
    let q = TemplateQuery { slug__in: vec![slug], ..Default::default() };
    let current = get_block_templates(ctx, &q, "wp_template");
    let first = current.first()?;
    let blocks = rf_blocks::parser::parse_blocks(&first.content);
    let b = wp_get_first_block(&blocks, "core/post-content")?;
    Some(if b.attrs.is_null() { json!([]) } else { b.attrs.clone() })
}

fn pick_by_origin(v: &Value) -> Value {
    for k in ["custom", "theme", "default"] {
        if let Some(x) = v.get(k).filter(|x| !x.is_null()) {
            return x.clone();
        }
    }
    Value::Null
}

/// `get_block_editor_settings( $custom_settings, $block_editor_context )`.
pub fn get_block_editor_settings(ctx: &Ctx, custom: Map<String, Value>, ectx: &BlockEditorContext) -> Map<String, Value> {
    let mut s = get_default_block_editor_settings(ctx);
    s.insert("allowedBlockTypes".into(), get_allowed_block_types(ctx, ectx));
    s.insert("blockCategories".into(), get_block_categories(ctx, ectx));
    for (k, v) in custom {
        s.insert(k, v);
    }
    let mut bindings = Map::new();
    for bt in rf_blocks::registry::get_all_block_types(ctx) {
        let a = rf_blocks::bindings::get_block_bindings_supported_attributes(ctx, Some(&bt.name));
        if !a.is_empty() {
            bindings.insert(bt.name.clone(), json!(a));
        }
    }
    s.insert("__experimentalBlockBindingsSupportedAttributes".into(), Value::Object(bindings));
    let mut global_styles = Vec::new();
    for preset in ["variables", "presets"] {
        let css = rf_themejson::global_styles::wp_get_global_stylesheet(ctx, &[preset]);
        if !css.is_empty() {
            global_styles.push(json!({"css": css, "__unstableType": "presets", "isGlobalStyles": true}));
        }
    }
    let css = rf_themejson::global_styles::wp_get_global_stylesheet(ctx, &["styles"]);
    if !css.is_empty() {
        global_styles.push(json!({"css": css, "__unstableType": "theme", "isGlobalStyles": true}));
    }
    global_styles.push(json!({"css": rf_theme::mods::wp_get_custom_css(ctx, ""), "__unstableType": "user", "isGlobalStyles": false}));
    global_styles.push(json!({
        "css": rf_themejson::global_styles::wp_get_global_stylesheet(ctx, &["custom-css"]),
        "__unstableType": "user",
        "isGlobalStyles": true,
    }));
    global_styles.extend(get_block_editor_theme_styles(ctx));
    s.insert("styles".into(), Value::Array(global_styles));
    s.insert("__experimentalFeatures".into(), Value::Null);
    let mut features = rf_themejson::global_styles::wp_get_global_settings(ctx, &[], &Default::default());
    if let Some(p) = features.pointer("/color/palette") {
        s.insert("colors".into(), pick_by_origin(p));
    }
    if let Some(p) = features.pointer("/color/gradients") {
        s.insert("gradients".into(), pick_by_origin(p));
    }
    if let Some(p) = features.pointer("/typography/fontSizes") {
        s.insert("fontSizes".into(), pick_by_origin(p));
    }
    let mut take = |group: &str, key: &str| -> Option<Value> {
        let g = features.get_mut(group)?.as_object_mut()?;
        g.shift_remove(key).filter(|v| !v.is_null())
    };
    if let Some(v) = take("color", "custom") {
        s.insert("disableCustomColors".into(), json!(!truthy(&v)));
    }
    if let Some(v) = take("color", "customGradient") {
        s.insert("disableCustomGradients".into(), json!(!truthy(&v)));
    }
    if let Some(v) = take("typography", "customFontSize") {
        s.insert("disableCustomFontSizes".into(), json!(!truthy(&v)));
    }
    if let Some(v) = take("typography", "lineHeight") {
        s.insert("enableCustomLineHeight".into(), v);
    }
    if let Some(v) = take("spacing", "units") {
        s.insert("enableCustomUnits".into(), v);
    }
    if let Some(v) = take("spacing", "padding") {
        s.insert("enableCustomSpacing".into(), v);
    }
    if let Some(v) = take("spacing", "customSpacingSize") {
        s.insert("disableCustomSpacingSizes".into(), json!(!truthy(&v)));
    }
    let spacing_sizes = features.pointer("/spacing/spacingSizes").map(pick_by_origin);
    s.insert("__experimentalFeatures".into(), features);
    if let Some(v) = spacing_sizes {
        s.insert("spacingSizes".into(), v);
    }
    s.insert("__unstableResolvedAssets".into(), wp_get_iframed_editor_assets(ctx));
    s.insert("__unstableIsBlockBasedTheme".into(), json!(rf_theme::wp_is_block_theme(ctx)));
    s.insert("localAutosaveInterval".into(), json!(15));
    s.insert("disableLayoutStyles".into(), json!(rf_theme::supports::current_theme_supports(ctx, "disable-layout-styles", &[])));
    let o = |k: &str| rf_core::options::get_option(ctx, k);
    let avatar = rf_rewrite::avatar::get_avatar_url(
        ctx,
        &rf_rewrite::avatar::AvatarSubject::Email(String::new()),
        &json!({"size": 96, "force_default": true, "default": o("avatar_default")}),
    );
    s.insert(
        "__experimentalDiscussionSettings".into(),
        json!({
            "commentOrder": o("comment_order"),
            "commentsPerPage": o("comments_per_page"),
            "defaultCommentsPage": o("default_comments_page"),
            "pageComments": o("page_comments"),
            "threadComments": o("thread_comments"),
            "threadCommentsDepth": o("thread_comments_depth"),
            "defaultCommentStatus": o("default_comment_status"),
            "avatarURL": avatar.map(Value::String).unwrap_or(json!(false)),
        }),
    );
    let post_id = ectx.post.as_ref().map(|p| p.id).unwrap_or(0);
    if let Some(a) = wp_get_post_content_block_attributes(ctx, post_id) {
        s.insert("postContentAttributes".into(), a);
    }
    s.insert(
        "canUpdateBlockBindings".into(),
        json!(rf_models::capabilities::current_user_can(ctx, "edit_block_binding", &[ectx.to_value()])),
    );
    let mut v = apply_filters(ctx, "block_editor_settings_all", Value::Object(s), &[ectx.to_value()]);
    if let Some(p) = &ectx.post
        && has_filter(ctx, "block_editor_settings") {
            v = apply_filters(ctx, "block_editor_settings", v, &[p.to_value()]);
        }
    let mut s = match v {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    s.insert("canEditCSS".into(), json!(can(ctx, "edit_css")));
    s
}

/// `block_editor_rest_api_preload( $preload_paths, $block_editor_context )`.
pub fn block_editor_rest_api_preload(ctx: &Ctx, paths: Vec<Value>, ectx: &BlockEditorContext) -> RfResult<()> {
    let mut paths = apply_filters(ctx, "block_editor_rest_api_preload_paths", Value::Array(paths), &[ectx.to_value()]);
    if let Some(p) = &ectx.post
        && has_filter(ctx, "block_editor_preload_paths") {
            paths = apply_filters(ctx, "block_editor_preload_paths", paths, &[p.to_value()]);
        }
    let paths: Vec<Value> = match paths {
        Value::Array(a) => a,
        Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    };
    if paths.is_empty() {
        return Ok(());
    }
    let backup_post = rf_query::state::global_post(ctx);
    let backup = backup_assets(ctx);
    let used_before = ctx.state.try_get::<rf_blocks::BlockAssetsUsed>().map(|u| u.borrow().clone()).unwrap_or_default();
    let mut memo = json!([]);
    for mut path in paths {
        match &mut path {
            Value::String(s) if !s.starts_with('/') => *s = format!("/{s}"),
            Value::Array(a) => {
                if let Some(Value::String(s)) = a.first_mut()
                    && !s.starts_with('/') {
                        *s = format!("/{s}");
                    }
            }
            _ => {}
        }
        memo = rf_rest::api::rest_preload_api_request(ctx, memo, &path)?;
    }
    rf_query::state::set_global_post(ctx, backup_post);
    restore_assets(ctx, backup);
    // Blocks rendered by the preloaded requests enqueue their assets right away in
    // WordPress: the script modules stay enqueued (WP_Script_Modules is not backed up), the
    // scripts and styles go away with the restored `$wp_scripts` / `$wp_styles`. rf-blocks
    // queues them per request instead (merged when printing), so settle that queue here.
    if let Some(used) = ctx.state.try_get::<rf_blocks::BlockAssetsUsed>() {
        let new_modules: Vec<String> = used.borrow().script_modules.iter().filter(|m| !used_before.script_modules.contains(m)).cloned().collect();
        for id in &new_modules {
            rf_assets::script_modules::wp_enqueue_script_module_id(ctx, id);
        }
        let mut u = used.borrow_mut();
        u.styles = used_before.styles;
        u.scripts = used_before.scripts;
    }
    rf_assets::scripts::wp_add_inline_script(
        ctx,
        "wp-api-fetch",
        &format!("wp.apiFetch.use( wp.apiFetch.createPreloadingMiddleware( {} ) );", json_hex_tag(&memo)),
        "after",
    );
    Ok(())
}

/// `get_block_editor_server_block_settings()`.
pub fn get_block_editor_server_block_settings(ctx: &Ctx) -> Value {
    let mut blocks = Map::new();
    for bt in rf_blocks::registry::get_all_block_types(ctx) {
        let props = bt.to_props();
        let mut b = Map::new();
        let fields = [
            ("api_version", "apiVersion"),
            ("title", "title"),
            ("description", "description"),
            ("icon", "icon"),
            ("attributes", "attributes"),
            ("provides_context", "providesContext"),
            ("uses_context", "usesContext"),
            ("block_hooks", "blockHooks"),
            ("selectors", "selectors"),
            ("supports", "supports"),
            ("category", "category"),
            ("styles", "styles"),
            ("textdomain", "textdomain"),
            ("parent", "parent"),
            ("ancestor", "ancestor"),
            ("keywords", "keywords"),
            ("example", "example"),
            ("variations", "variations"),
            ("allowed_blocks", "allowedBlocks"),
        ];
        for (field, key) in fields {
            let v = match field {
                "uses_context" => json!(bt.get_uses_context(ctx)),
                "variations" => Value::Array(bt.get_variations(ctx)),
                _ => props.get(field).cloned().unwrap_or(Value::Null),
            };
            if v.is_null() {
                continue;
            }
            b.insert(key.into(), v);
        }
        blocks.insert(bt.name.clone(), Value::Object(b));
    }
    Value::Object(blocks)
}

/// `wp_enqueue_editor()` → `_WP_Editors::enqueue_default_editor()`. The default editor
/// scripts are printed on `admin_print_footer_scripts` (45); TinyMCE settings are only
/// emitted as `{}` (rich editing is not ported, see rf-admin's editor module).
pub fn wp_enqueue_editor(ctx: &Ctx) {
    if did_action(ctx, "wp_enqueue_editor") > 0 {
        return;
    }
    for h in ["editor", "quicktags", "wplink", "jquery-ui-autocomplete", "media-upload"] {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, h);
    }
    rf_assets::styles::wp_enqueue_style_handle(ctx, "buttons");
    do_action(ctx, "wp_enqueue_editor", &[json!({"tinymce": true, "quicktags": true})]);
    rf_assets::styles::wp_enqueue_style_handle(ctx, "editor-buttons");
    let tag = if ctx.is_admin() { "admin_print_footer_scripts" } else { "wp_print_footer_scripts" };
    add_action(ctx, tag, "_WP_Editors::print_default_editor_scripts", 45, |ctx, _| print_default_editor_scripts(ctx));
}

/// `_WP_Editors::print_default_editor_scripts()` (the `user_can_richedit() === false` path;
/// with rich editing the TinyMCE settings are printed as `{}` as well).
pub fn print_default_editor_scripts(ctx: &Ctx) {
    ctx.echo(
        "\t\t<script>\n\t\twindow.wp = window.wp || {};\n\t\twindow.wp.editor = window.wp.editor || {};\n\t\twindow.wp.editor.getDefaultSettings = function() {\n\t\t\treturn {\n\t\t\t\ttinymce: {},\n\t\t\t\tquicktags: {\n\t\t\t\t\tbuttons: 'strong,em,link,ul,ol,li,code'\n\t\t\t\t}\n\t\t\t};\n\t\t};\n\n\t\t\t\t</script>\n\t\t",
    );
    do_action(ctx, "print_default_editor_scripts", &[]);
    rf_admin::editor::wp_link_dialog(ctx);
}
