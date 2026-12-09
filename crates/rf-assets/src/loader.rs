//! The printing/enqueueing half of script-loader.php: head/footer printing, concatenation
//! settings, block asset enqueueing, `wp_maybe_inline_styles()`, stored styles, global
//! styles, the command palette, emoji, and the `load-scripts.php` / `load-styles.php`
//! responses.

use crate::env;
use crate::esc;
use crate::output::echo;
use crate::scripts::{self, ScriptArgs, with_scripts};
use crate::style_engine::{self, StyleEngineOptions};
use crate::styles::{self, with_styles};
use crate::tags::{self, attrs};
use rf_core::hooks::{
    self, apply_filters, apply_filters_bool, did_action, do_action, doing_filter, has_filter,
};
use rf_core::{Ctx, Value, json};

// =========================================================================================
// Concatenation settings.

/// `$concatenate_scripts`, `$compress_scripts`, `$compress_css` (computed once per request).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ConcatSettings {
    pub concatenate_scripts: bool,
    pub compress_scripts: bool,
    pub compress_css: bool,
}

#[derive(Default)]
struct ConcatGlobals {
    concatenate_scripts: Option<bool>,
    compress_scripts: Option<bool>,
    compress_css: Option<bool>,
}

/// Set `$concatenate_scripts` (e.g. `false` on screens that disable concatenation).
pub fn set_concatenate_scripts(ctx: &Ctx, value: bool) {
    ctx.st::<ConcatGlobals>().borrow_mut().concatenate_scripts = Some(value);
}

/// `script_concat_settings()`.
pub fn script_concat_settings(ctx: &Ctx) -> ConcatSettings {
    let g = ctx.st::<ConcatGlobals>();
    let (need_cs, need_zip, need_css) = {
        let g = g.borrow();
        (
            g.concatenate_scripts.is_none(),
            g.compress_scripts.is_none(),
            g.compress_css.is_none(),
        )
    };
    let compressed_output = false;
    let can_compress = || {
        !env::wp_installing(ctx)
            && (ctx.app.has_db()
                || has_filter(ctx, "pre_site_option_can_compress_scripts")
                || has_filter(ctx, "pre_option_can_compress_scripts"))
            && rf_core::php::truthy(&rf_core::options::get_site_option(
                ctx,
                "can_compress_scripts",
                Value::Bool(false),
            ))
    };
    if need_cs {
        let mut v = ctx
            .cfg()
            .constant("CONCATENATE_SCRIPTS")
            .map(|c| !c.is_empty() && c != "0")
            .unwrap_or(true);
        if (!env::is_admin(ctx) && did_action(ctx, "login_init") == 0) || env::script_debug(ctx) {
            v = false;
        }
        g.borrow_mut().concatenate_scripts = Some(v);
    }
    if need_zip || need_css {
        let can = can_compress();
        if need_zip {
            let mut v = ctx
                .cfg()
                .constant("COMPRESS_SCRIPTS")
                .map(|c| !c.is_empty() && c != "0")
                .unwrap_or(true);
            if v && (!can || compressed_output) {
                v = false;
            }
            g.borrow_mut().compress_scripts = Some(v);
        }
        if need_css {
            let mut v = ctx
                .cfg()
                .constant("COMPRESS_CSS")
                .map(|c| !c.is_empty() && c != "0")
                .unwrap_or(true);
            if v && (!can || compressed_output) {
                v = false;
            }
            g.borrow_mut().compress_css = Some(v);
        }
    }
    let g = g.borrow();
    ConcatSettings {
        concatenate_scripts: g.concatenate_scripts.unwrap_or(false),
        compress_scripts: g.compress_scripts.unwrap_or(false),
        compress_css: g.compress_css.unwrap_or(false),
    }
}

// =========================================================================================
// Printing.

/// `print_head_scripts()`.
pub fn print_head_scripts(ctx: &Ctx) -> Vec<String> {
    if did_action(ctx, "wp_print_scripts") == 0 {
        do_action(ctx, "wp_print_scripts", &[]);
    }
    let concat = script_concat_settings(ctx).concatenate_scripts;
    with_scripts(ctx, (), |s| {
        s.do_concat = concat;
        s.do_head_items(ctx);
    });
    if apply_filters_bool(ctx, "print_head_scripts", true, &[]) {
        with_scripts(ctx, (), |s| s.print_concatenated(ctx));
    }
    with_scripts(ctx, Vec::new(), |s| {
        s.reset();
        s.deps.done.clone()
    })
}

/// `print_footer_scripts()`.
pub fn print_footer_scripts(ctx: &Ctx) -> Vec<String> {
    if !scripts::wp_scripts_instantiated(ctx) {
        return Vec::new();
    }
    let concat = script_concat_settings(ctx).concatenate_scripts;
    with_scripts(ctx, (), |s| {
        s.do_concat = concat;
        s.do_footer_items(ctx);
    });
    if apply_filters_bool(ctx, "print_footer_scripts", true, &[]) {
        with_scripts(ctx, (), |s| s.print_concatenated(ctx));
    }
    with_scripts(ctx, Vec::new(), |s| {
        s.reset();
        s.deps.done.clone()
    })
}

/// `_print_scripts()`.
pub fn _print_scripts(ctx: &Ctx) {
    if scripts::wp_scripts_instantiated(ctx) {
        with_scripts(ctx, (), |s| s.print_concatenated(ctx));
    }
}

/// `wp_print_head_scripts()`.
pub fn wp_print_head_scripts(ctx: &Ctx) -> Vec<String> {
    if did_action(ctx, "wp_print_scripts") == 0 {
        do_action(ctx, "wp_print_scripts", &[]);
    }
    if !scripts::wp_scripts_instantiated(ctx) {
        return Vec::new();
    }
    print_head_scripts(ctx)
}

/// `_wp_footer_scripts()`.
pub fn _wp_footer_scripts(ctx: &Ctx) {
    print_late_styles(ctx);
    print_footer_scripts(ctx);
}

/// `wp_print_footer_scripts()`.
pub fn wp_print_footer_scripts(ctx: &Ctx) {
    do_action(ctx, "wp_print_footer_scripts", &[]);
}

/// `wp_enqueue_scripts()`.
pub fn wp_enqueue_scripts(ctx: &Ctx) {
    do_action(ctx, "wp_enqueue_scripts", &[]);
}

/// `print_admin_styles()`.
pub fn print_admin_styles(ctx: &Ctx) -> Vec<String> {
    let concat = script_concat_settings(ctx).concatenate_scripts;
    with_styles(ctx, (), |s| {
        s.do_concat = concat;
        s.do_items(ctx, None, None);
    });
    if apply_filters_bool(ctx, "print_admin_styles", true, &[]) {
        _print_styles(ctx);
    }
    with_styles(ctx, Vec::new(), |s| {
        s.reset();
        s.deps.done.clone()
    })
}

/// `print_late_styles()`.
pub fn print_late_styles(ctx: &Ctx) -> Option<Vec<String>> {
    if !styles::wp_styles_instantiated(ctx) {
        return None;
    }
    let concat = script_concat_settings(ctx).concatenate_scripts;
    with_styles(ctx, (), |s| {
        s.do_concat = concat;
        s.do_footer_items(ctx);
    });
    if apply_filters_bool(ctx, "print_late_styles", true, &[]) {
        _print_styles(ctx);
    }
    Some(with_styles(ctx, Vec::new(), |s| {
        s.reset();
        s.deps.done.clone()
    }))
}

/// `_print_styles()`.
pub fn _print_styles(ctx: &Ctx) {
    with_styles(ctx, (), |s| s.print_concatenated(ctx));
}

/// `wp_prototype_before_jquery( $js_array )` (the `print_scripts_array` filter).
pub fn wp_prototype_before_jquery(mut js: Vec<String>) -> Vec<String> {
    let Some(prototype) = js.iter().position(|h| h == "prototype") else {
        return js;
    };
    let Some(jquery) = js.iter().position(|h| h == "jquery") else {
        return js;
    };
    if prototype < jquery {
        return js;
    }
    js.remove(prototype);
    js.insert(jquery, "prototype".into());
    js
}

// =========================================================================================
// Block assets.

/// `wp_should_load_block_editor_scripts_and_styles()`.
pub fn wp_should_load_block_editor_scripts_and_styles(ctx: &Ctx) -> bool {
    let screen = env::is_block_editor_screen(ctx);
    apply_filters_bool(
        ctx,
        "should_load_block_editor_scripts_and_styles",
        screen,
        &[],
    )
}

/// `wp_should_load_separate_core_block_assets()`.
pub fn wp_should_load_separate_core_block_assets(ctx: &Ctx) -> bool {
    if env::is_admin(ctx) || env::is_feed(ctx) || env::wp_is_rest_endpoint(ctx) {
        return false;
    }
    apply_filters_bool(ctx, "should_load_separate_core_block_assets", false, &[])
}

/// `wp_should_load_block_assets_on_demand()`.
pub fn wp_should_load_block_assets_on_demand(ctx: &Ctx) -> bool {
    if env::is_admin(ctx) || env::is_feed(ctx) || env::wp_is_rest_endpoint(ctx) {
        return false;
    }
    let v = wp_should_load_separate_core_block_assets(ctx);
    apply_filters_bool(ctx, "should_load_block_assets_on_demand", v, &[])
}

/// `wp_common_block_scripts_and_styles()`.
pub fn wp_common_block_scripts_and_styles(ctx: &Ctx) {
    if env::is_admin(ctx) && !wp_should_load_block_editor_scripts_and_styles(ctx) {
        return;
    }
    styles::wp_enqueue_style_handle(ctx, "wp-block-library");
    if env::current_theme_supports(ctx, "wp-block-styles")
        && !wp_should_load_separate_core_block_assets(ctx)
    {
        styles::wp_enqueue_style_handle(ctx, "wp-block-library-theme");
    }
    do_action(ctx, "enqueue_block_assets", &[]);
}

/// `wp_filter_out_block_nodes( $nodes )`.
pub fn wp_filter_out_block_nodes(nodes: Value) -> Value {
    let keep = |n: &Value| {
        !n.get("path")
            .and_then(|p| p.as_array())
            .is_some_and(|p| p.iter().any(|s| s == "blocks"))
    };
    match nodes {
        Value::Array(a) => Value::Array(a.into_iter().filter(keep).collect()),
        Value::Object(m) => Value::Object(m.into_iter().filter(|(_, v)| keep(v)).collect()),
        other => other,
    }
}

fn global_stylesheet(ctx: &Ctx, types: &[&str]) -> String {
    env::providers(ctx)
        .global_stylesheet
        .as_ref()
        .map(|f| f(ctx, types))
        .unwrap_or_default()
}

/// `wp_enqueue_global_styles()`.
pub fn wp_enqueue_global_styles(ctx: &Ctx) {
    let on_demand = wp_should_load_block_assets_on_demand(ctx);
    let is_block_theme = env::wp_is_block_theme(ctx);
    let is_classic = !is_block_theme;
    if doing_filter(ctx, Some("wp_footer")) && (is_block_theme || (is_classic && !on_demand)) {
        return;
    }
    if is_classic && doing_filter(ctx, Some("wp_enqueue_scripts")) && on_demand {
        if ctx
            .hooks
            .borrow()
            .has_filter(
                "wp_template_enhancement_output_buffer_started",
                Some("wp_hoist_late_printed_styles"),
            )
            .is_some()
        {
            styles::wp_register_style(
                ctx,
                "wp-global-styles-placeholder",
                "",
                &[],
                Value::Bool(false),
                "all",
            );
            styles::wp_add_inline_style(
                ctx,
                "wp-global-styles-placeholder",
                ":root { --wp-internal-comment: \"Placeholder for wp_hoist_late_printed_styles() to replace with the global-styles printed at wp_footer.\" }",
            );
            styles::wp_enqueue_style_handle(ctx, "wp-global-styles-placeholder");
        }
        return;
    }
    hooks::add_filter(
        ctx,
        "wp_theme_json_get_style_nodes",
        "wp_filter_out_block_nodes",
        10,
        |_, v, _| wp_filter_out_block_nodes(v),
    );
    let mut stylesheet = global_stylesheet(ctx, &[]);
    if is_block_theme {
        hooks::remove_filter(ctx, "wp_head", "wp_custom_css_cb", Some(101));
        let p = env::providers(ctx);
        let mut custom_css = p
            .custom_css
            .as_ref()
            .map(|f| f(ctx))
            .unwrap_or_default()
            .trim()
            .to_string();
        let preview = p.is_customize_preview.as_ref().is_some_and(|f| f(ctx));
        if !custom_css.is_empty() || preview {
            if preview {
                let before = "/*BEGIN_CUSTOMIZER_CUSTOM_CSS*/";
                let after = "/*END_CUSTOMIZER_CUSTOM_CSS*/";
                custom_css = custom_css.replace(before, "").replace(after, "");
                custom_css = format!("{before}\n{custom_css}\n{after}");
            }
            custom_css = format!("\n{custom_css}");
        }
        stylesheet.push_str(&custom_css);
        stylesheet.push_str(&global_stylesheet(ctx, &["custom-css"]));
    }
    if stylesheet.is_empty() {
        return;
    }
    styles::wp_register_style(ctx, "global-styles", "", &[], Value::Bool(false), "all");
    styles::wp_add_inline_style(ctx, "global-styles", &stylesheet);
    styles::wp_enqueue_style_handle(ctx, "global-styles");
    if let Some(f) = &env::providers(ctx).add_global_styles_for_blocks {
        f(ctx);
    }
}

/// `wp_enqueue_registered_block_scripts_and_styles()`.
pub fn wp_enqueue_registered_block_scripts_and_styles(ctx: &Ctx) {
    if wp_should_load_block_assets_on_demand(ctx) {
        if !env::wp_is_block_theme(ctx)
            && ctx
                .hooks
                .borrow()
                .has_filter(
                    "wp_template_enhancement_output_buffer_started",
                    Some("wp_hoist_late_printed_styles"),
                )
                .is_some()
        {
            styles::wp_register_style(
                ctx,
                "wp-block-styles-placeholder",
                "",
                &[],
                Value::Bool(false),
                "all",
            );
            styles::wp_add_inline_style(
                ctx,
                "wp-block-styles-placeholder",
                ":root { --wp-internal-comment: \"Placeholder for wp_hoist_late_printed_styles() to replace with the block styles printed at wp_footer.\" }",
            );
            styles::wp_enqueue_style_handle(ctx, "wp-block-styles-placeholder");
        }
        return;
    }
    let load_editor = env::is_admin(ctx) && wp_should_load_block_editor_scripts_and_styles(ctx);
    let blocks = env::block_types(ctx);
    for b in blocks {
        for h in &b.style_handles {
            styles::wp_enqueue_style_handle(ctx, h);
        }
        for h in &b.script_handles {
            scripts::wp_enqueue_script_handle(ctx, h);
        }
        if load_editor {
            for h in &b.editor_style_handles {
                styles::wp_enqueue_style_handle(ctx, h);
            }
            for h in &b.editor_script_handles {
                scripts::wp_enqueue_script_handle(ctx, h);
            }
        }
    }
}

/// `generate_block_asset_handle( $block_name, 'style' )` for core and other blocks.
pub fn generate_block_style_handle(block_name: &str) -> String {
    if let Some(name) = block_name.strip_prefix("core/") {
        return format!("wp-block-{name}");
    }
    format!("{}-style", block_name.replace('/', "-"))
}

/// `enqueue_block_styles_assets()`.
pub fn enqueue_block_styles_assets(ctx: &Ctx) {
    let block_styles = env::block_styles(ctx);
    for (block_name, list) in block_styles {
        for props in list {
            if let Some(handle) = &props.style_handle {
                if wp_should_load_block_assets_on_demand(ctx) {
                    let bn = block_name.clone();
                    let h = handle.clone();
                    hooks::add_filter(
                        ctx,
                        "render_block",
                        &format!("enqueue_block_styles_assets:{bn}:{h}"),
                        10,
                        move |ctx, html, args| {
                            if args
                                .first()
                                .and_then(|b| b.get("blockName"))
                                .and_then(|v| v.as_str())
                                == Some(bn.as_str())
                            {
                                styles::wp_enqueue_style_handle(ctx, &h);
                            }
                            html
                        },
                    );
                } else {
                    styles::wp_enqueue_style_handle(ctx, handle);
                }
            }
            if let Some(inline) = &props.inline_style {
                let mut handle = "wp-block-library".to_string();
                if wp_should_load_block_assets_on_demand(ctx) {
                    let bh = generate_block_style_handle(&block_name);
                    if with_styles(ctx, false, |s| s.deps.is_registered(&bh)) {
                        handle = bh;
                    }
                }
                styles::wp_add_inline_style(ctx, &handle, inline);
            }
        }
    }
}

/// `enqueue_editor_block_styles_assets()`.
pub fn enqueue_editor_block_styles_assets(ctx: &Ctx) {
    let block_styles = env::block_styles(ctx);
    let mut lines = vec!["( function() {".to_string()];
    for (block_name, list) in block_styles {
        for props in list {
            let mut bs = rf_core::Map::new();
            bs.insert("name".into(), json!(props.name));
            bs.insert("label".into(), json!(props.label));
            if let Some(d) = props.is_default {
                bs.insert("isDefault".into(), json!(d));
            }
            lines.push(format!(
                "\twp.blocks.registerBlockStyle( '{block_name}', {} );",
                env::json_hex_tag_unescaped_slashes(&Value::Object(bs))
            ));
        }
    }
    lines.push("} )();".into());
    scripts::wp_register_script(
        ctx,
        "wp-block-styles",
        "",
        &["wp-blocks"],
        Value::Bool(true),
        ScriptArgs::footer(),
    );
    scripts::wp_add_inline_script(ctx, "wp-block-styles", &lines.join("\n"), "after");
    scripts::wp_enqueue_script_handle(ctx, "wp-block-styles");
}

/// `wp_enqueue_editor_block_directory_assets()`.
pub fn wp_enqueue_editor_block_directory_assets(ctx: &Ctx) {
    scripts::wp_enqueue_script_handle(ctx, "wp-block-directory");
    styles::wp_enqueue_style_handle(ctx, "wp-block-directory");
}

/// `wp_enqueue_editor_format_library_assets()`.
pub fn wp_enqueue_editor_format_library_assets(ctx: &Ctx) {
    scripts::wp_enqueue_script_handle(ctx, "wp-format-library");
    styles::wp_enqueue_style_handle(ctx, "wp-format-library");
}

// =========================================================================================
// Inline styles.

/// `wp_filesize( $path )`.
fn wp_filesize(ctx: &Ctx, path: &str) -> i64 {
    if has_filter(ctx, "pre_wp_filesize") {
        let v = apply_filters(ctx, "pre_wp_filesize", Value::Null, &[json!(path)]);
        let n = match &v {
            Value::Number(n) => n.as_i64(),
            Value::String(s) if rf_core::php::is_numeric(s) => Some(rf_core::php::intval(s)),
            _ => None,
        };
        if let Some(n) = n.filter(|n| *n >= 0) {
            return n;
        }
    }
    let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    if has_filter(ctx, "wp_filesize") {
        return rf_core::php::value_intval(&apply_filters(
            ctx,
            "wp_filesize",
            json!(size),
            &[json!(path)],
        ));
    }
    size
}

/// `wp_maybe_inline_styles()`.
pub fn wp_maybe_inline_styles(ctx: &Ctx) {
    if !styles::wp_styles_instantiated(ctx) {
        return;
    }
    let limit = rf_core::hooks::apply_filters_i64(ctx, "styles_inline_size_limit", 40000, &[]);
    struct Item {
        handle: String,
        src: String,
        path: String,
        size: i64,
    }
    let mut items: Vec<Item> = Vec::new();
    with_styles(ctx, (), |s| {
        for handle in s.deps.queue.clone() {
            let Some(obj) = s.registered(&handle) else {
                continue;
            };
            let src = obj.src.clone();
            let path = s.get_data(&handle, "path").cloned().unwrap_or(Value::Null);
            if rf_core::php::truthy(&path) && rf_core::php::truthy(&src) {
                let path = rf_core::php::to_php_string(&path);
                let size = wp_filesize(ctx, &path);
                if size == 0 && !std::path::Path::new(&path).exists() {
                    tracing::debug!(
                        "_doing_it_wrong: wp_maybe_inline_styles: Unable to read the \"path\" key with value \"{path}\" for stylesheet \"{handle}\"."
                    );
                    continue;
                }
                items.push(Item {
                    handle,
                    src: rf_core::php::to_php_string(&src),
                    path,
                    size,
                });
            }
        }
    });
    if items.is_empty() {
        return;
    }
    items.sort_by_key(|i| i.size);
    let mut total = 0i64;
    for item in items {
        if total + item.size > limit {
            break;
        }
        let Ok(css) = std::fs::read_to_string(&item.path) else {
            tracing::debug!(
                "_doing_it_wrong: wp_maybe_inline_styles: Unable to read the \"path\" key with value \"{}\" for stylesheet \"{}\".",
                item.path,
                item.handle
            );
            continue;
        };
        let css = _wp_normalize_relative_css_links(&css, &item.src);
        with_styles(ctx, (), |s| {
            s.add_data(&item.handle, "inlined_src", json!(item.src));
            if let Some(d) = s.deps.get_mut(&item.handle) {
                d.src = Value::Bool(false);
                let after = d
                    .extra
                    .entry("after".to_string())
                    .or_insert_with(|| json!([]));
                if !rf_core::php::truthy(after) || !after.is_array() {
                    *after = json!([]);
                }
                if let Value::Array(a) = after {
                    a.insert(0, json!(css));
                }
            }
        });
        total += item.size;
    }
}

/// `_wp_normalize_relative_css_links( $css, $stylesheet_url )`.
pub fn _wp_normalize_relative_css_links(css: &str, stylesheet_url: &str) -> String {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| {
        regex::Regex::new(r#"(url\s*\(\s*['"]?\s*)([^'"\)]+)"#).unwrap()
    });
    RE.replace_all(css, |c: &regex::Captures| {
        let prefix = &c[1];
        let url = &c[2];
        if url.starts_with("http:")
            || url.starts_with("https:")
            || url.starts_with('/')
            || url.starts_with('#')
            || url.starts_with("data:")
        {
            return c[0].to_string();
        }
        let dir = php_dirname(stylesheet_url);
        let abs = format!("{dir}/{url}").replace("/./", "/");
        format!("{prefix}{}", esc::wp_make_link_relative(&abs))
    })
    .into_owned()
}

/// PHP `dirname()` for URL-ish strings.
fn php_dirname(p: &str) -> String {
    let t = p.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => t[..i].to_string(),
        None => ".".into(),
    }
}

/// `wp_enqueue_global_styles_css_custom_properties()`.
pub fn wp_enqueue_global_styles_css_custom_properties(ctx: &Ctx) {
    styles::wp_register_style(
        ctx,
        "global-styles-css-custom-properties",
        "",
        &[],
        Value::Bool(false),
        "all",
    );
    styles::wp_add_inline_style(
        ctx,
        "global-styles-css-custom-properties",
        &global_stylesheet(ctx, &["variables"]),
    );
    styles::wp_enqueue_style_handle(ctx, "global-styles-css-custom-properties");
}

/// `wp_enqueue_block_support_styles( $style, $priority )`.
pub fn wp_enqueue_block_support_styles(ctx: &Ctx, style: &str, priority: i32) {
    let hook = if env::wp_is_block_theme(ctx) {
        "wp_head"
    } else {
        "wp_footer"
    };
    let style = style.to_string();
    // Every call adds a new closure in WordPress (a duplicate style is printed again), so
    // each call gets its own callback id.
    let n = {
        let st = ctx.st::<BlockSupportStylesCount>();
        let mut c = st.borrow_mut();
        c.0 += 1;
        c.0
    };
    let id = format!("wp_enqueue_block_support_styles:{n}");
    hooks::add_action(ctx, hook, &id, priority, move |ctx, _| {
        echo(ctx, &format!("{}\n", tags::style_tag(None, &style)));
    });
}

/// Number of `wp_enqueue_block_support_styles()` calls in the request.
#[derive(Default)]
struct BlockSupportStylesCount(u64);

/// `wp_enqueue_stored_styles( $options )` (`prettify` = `$options['prettify']`).
pub fn wp_enqueue_stored_styles(ctx: &Ctx, prettify: Option<bool>) {
    let is_block_theme = env::wp_is_block_theme(ctx);
    if (is_block_theme && doing_filter(ctx, Some("wp_footer")))
        || (!is_block_theme && doing_filter(ctx, Some("wp_enqueue_scripts")))
    {
        return;
    }
    let core_keys = ["block-supports"];
    let should_prettify = prettify.unwrap_or_else(|| env::script_debug(ctx));
    let options = StyleEngineOptions {
        prettify: prettify.or(Some(should_prettify)),
        ..Default::default()
    };
    let mut compiled = String::new();
    let mut tag_id = "core".to_string();
    for key in core_keys {
        if should_prettify {
            compiled.push_str(&format!("/**\n * Core styles: {key}\n */\n"));
        }
        tag_id.push('-');
        tag_id.push_str(key);
        compiled.push_str(&style_engine::wp_style_engine_get_stylesheet_from_context(
            ctx, key, &options,
        ));
    }
    if !compiled.is_empty() {
        styles::wp_register_style(ctx, &tag_id, "", &[], Value::Bool(false), "all");
        styles::wp_add_inline_style(ctx, &tag_id, &compiled);
        styles::wp_enqueue_style_handle(ctx, &tag_id);
    }
    for store in style_engine::get_store_names(ctx) {
        if core_keys.contains(&store.as_str()) {
            continue;
        }
        let css = style_engine::wp_style_engine_get_stylesheet_from_context(ctx, &store, &options);
        if !css.is_empty() {
            let key = format!("wp-style-engine-{store}");
            styles::wp_register_style(ctx, &key, "", &[], Value::Bool(false), "all");
            styles::wp_add_inline_style(ctx, &key, &css);
            styles::wp_enqueue_style_handle(ctx, &key);
        }
    }
}

/// Arguments of `wp_enqueue_block_style()`.
#[derive(Debug, Clone, Default)]
pub struct BlockStyleArgs {
    pub handle: String,
    pub src: String,
    pub deps: Vec<String>,
    /// `false` by default.
    pub ver: Value,
    /// `all` by default.
    pub media: String,
    pub path: Option<String>,
}

/// `wp_enqueue_block_style( $block_name, $args )`.
pub fn wp_enqueue_block_style(ctx: &Ctx, block_name: &str, args: BlockStyleArgs) {
    let mut args = args;
    if args.ver.is_null() {
        args.ver = Value::Bool(false);
    }
    if args.media.is_empty() {
        args.media = "all".into();
    }
    let callback = std::sync::Arc::new(move |ctx: &Ctx| {
        if !args.src.is_empty() {
            let deps: Vec<&str> = args.deps.iter().map(String::as_str).collect();
            styles::wp_register_style(
                ctx,
                &args.handle,
                &args.src,
                &deps,
                args.ver.clone(),
                &args.media,
            );
        }
        if let Some(path) = &args.path {
            styles::wp_style_add_data(ctx, &args.handle, "path", json!(path));
            let rtl_path = path.replace(".css", "-rtl.css");
            if std::path::Path::new(&rtl_path).exists() {
                styles::wp_style_add_data(ctx, &args.handle, "rtl", json!("replace"));
                if env::is_rtl(ctx) {
                    styles::wp_style_add_data(ctx, &args.handle, "path", json!(rtl_path));
                }
            }
        }
        styles::wp_enqueue_style_handle(ctx, &args.handle);
    });
    let id = format!(
        "wp_enqueue_block_style:{block_name}:{}",
        rf_core::util::md5_hex(format!("{:p}", callback.as_ref()).as_bytes())
    );
    if wp_should_load_block_assets_on_demand(ctx) {
        let bn = block_name.to_string();
        let cb = callback.clone();
        hooks::add_filter(ctx, "render_block", &id, 10, move |ctx, content, a| {
            if a.first()
                .and_then(|b| b.get("blockName"))
                .and_then(|v| v.as_str())
                .is_some_and(|n| !n.is_empty() && n == bn)
            {
                cb(ctx);
            }
            content
        });
        return;
    }
    let hook = if did_action(ctx, "wp_enqueue_scripts") > 0 {
        "wp_footer"
    } else {
        "wp_enqueue_scripts"
    };
    let cb = callback.clone();
    hooks::add_filter(ctx, hook, &id, 10, move |ctx, content, _| {
        cb(ctx);
        content
    });
    let cb = callback;
    hooks::add_filter(
        ctx,
        "enqueue_block_assets",
        &id,
        10,
        move |ctx, content, _| {
            cb(ctx);
            content
        },
    );
}

/// `wp_enqueue_classic_theme_styles()`.
pub fn wp_enqueue_classic_theme_styles(ctx: &Ctx) {
    if !env::wp_theme_has_theme_json(ctx) {
        styles::wp_enqueue_style_handle(ctx, "classic-theme-styles");
    }
}

/// `wp_enqueue_command_palette_assets()` (menu commands come from the
/// `admin_menu_commands` provider).
pub fn wp_enqueue_command_palette_assets(ctx: &Ctx) {
    let mut settings = rf_core::Map::new();
    settings.insert("is_network_admin".into(), json!(env::is_network_admin(ctx)));
    if let Some(cmds) = env::providers(ctx).admin_menu_commands.as_ref().and_then(|f| f(ctx)) {
        settings.insert("menu_commands".into(), Value::Array(cmds));
    }
    scripts::wp_enqueue_script_handle(ctx, "wp-commands");
    styles::wp_enqueue_style_handle(ctx, "wp-commands");
    scripts::wp_enqueue_script_handle(ctx, "wp-core-commands");
    scripts::wp_add_inline_script(
        ctx,
        "wp-core-commands",
        &format!(
            "wp.coreCommands.initializeCommandPalette( {} );",
            env::json_hex_tag_unescaped_slashes(&Value::Object(settings))
        ),
        "after",
    );
}

/// `wp_enqueue_view_transitions_admin_css()`.
pub fn wp_enqueue_view_transitions_admin_css(ctx: &Ctx) {
    styles::wp_enqueue_style_handle(ctx, "wp-view-transitions-admin");
}

/// `wp_get_view_transitions_admin_css()`.
pub fn wp_get_view_transitions_admin_css(ctx: &Ctx) -> String {
    crate::registry::core_data(ctx)
        .view_transitions_admin_css
        .clone()
}

/// `wp_load_classic_theme_block_styles_on_demand()` (runs on `wp_default_styles` at 0).
///
/// The crate that owns the template output buffer fires
/// `wp_template_enhancement_output_buffer_started` and applies the
/// `wp_template_enhancement_output_buffer` filter; [`crate::hoist`] does the rest.
pub fn wp_load_classic_theme_block_styles_on_demand(ctx: &Ctx) {
    if env::wp_is_block_theme(ctx) {
        return;
    }
    hooks::add_filter(
        ctx,
        "wp_should_output_buffer_template_for_enhancement",
        "__return_true",
        0,
        |_, _, _| json!(true),
    );
    let default = has_filter(ctx, "wp_template_enhancement_output_buffer")
        || has_filter(ctx, "wp_finalized_template_enhancement_output_buffer");
    if !apply_filters_bool(
        ctx,
        "wp_should_output_buffer_template_for_enhancement",
        default,
        &[],
    ) {
        return;
    }
    hooks::add_filter(
        ctx,
        "should_load_separate_core_block_assets",
        "__return_true",
        0,
        |_, _, _| json!(true),
    );
    if !wp_should_load_separate_core_block_assets(ctx) {
        return;
    }
    hooks::add_filter(
        ctx,
        "should_load_block_assets_on_demand",
        "__return_true",
        0,
        |_, _, _| json!(true),
    );
    if !wp_should_load_block_assets_on_demand(ctx) {
        return;
    }
    let custom = ctx.reg::<HoistLatePrintedStyles>().cloned();
    hooks::add_action(
        ctx,
        "wp_template_enhancement_output_buffer_started",
        "wp_hoist_late_printed_styles",
        10,
        move |ctx, _| match &custom {
            Some(f) => (f.0)(ctx),
            None => crate::hoist::wp_hoist_late_printed_styles(ctx),
        },
    );
}

/// Optional replacement for the built-in [`crate::hoist::wp_hoist_late_printed_styles`]
/// (`b.registry::<HoistLatePrintedStyles>()`).
#[derive(Clone)]
pub struct HoistLatePrintedStyles(pub std::sync::Arc<dyn Fn(&Ctx) + Send + Sync>);

impl Default for HoistLatePrintedStyles {
    fn default() -> Self {
        HoistLatePrintedStyles(std::sync::Arc::new(|_| {}))
    }
}

// =========================================================================================
// Emoji.

#[derive(Default)]
struct EmojiState {
    printed: bool,
    styles_printed: bool,
}

/// `wp_enqueue_emoji_styles()`.
pub fn wp_enqueue_emoji_styles(ctx: &Ctx) {
    let action = if env::is_admin(ctx) {
        "admin_print_styles"
    } else {
        "wp_print_styles"
    };
    if ctx
        .hooks
        .borrow()
        .has_filter(action, Some("print_emoji_styles"))
        .is_none()
    {
        return;
    }
    hooks::remove_filter(ctx, action, "print_emoji_styles", None);
    let css = "\n\timg.wp-smiley, img.emoji {\n\t\tdisplay: inline !important;\n\t\tborder: none !important;\n\t\tbox-shadow: none !important;\n\t\theight: 1em !important;\n\t\twidth: 1em !important;\n\t\tmargin: 0 0.07em !important;\n\t\tvertical-align: -0.1em !important;\n\t\tbackground: none !important;\n\t\tpadding: 0 !important;\n\t}";
    styles::wp_register_style(ctx, "wp-emoji-styles", "", &[], Value::Bool(false), "all");
    styles::wp_add_inline_style(ctx, "wp-emoji-styles", css);
    styles::wp_enqueue_style_handle(ctx, "wp-emoji-styles");
}

/// `print_emoji_styles()` (deprecated; normally unhooked by `wp_enqueue_emoji_styles()`).
pub fn print_emoji_styles(ctx: &Ctx) {
    let st = ctx.st::<EmojiState>();
    if st.borrow().styles_printed {
        return;
    }
    st.borrow_mut().styles_printed = true;
    echo(
        ctx,
        "\t<style>\n\timg.wp-smiley,\n\timg.emoji {\n\t\tdisplay: inline !important;\n\t\tborder: none !important;\n\t\tbox-shadow: none !important;\n\t\theight: 1em !important;\n\t\twidth: 1em !important;\n\t\tmargin: 0 0.07em !important;\n\t\tvertical-align: -0.1em !important;\n\t\tbackground: none !important;\n\t\tpadding: 0 !important;\n\t}\n\t</style>\n\t",
    );
}

/// `print_emoji_detection_script()`.
pub fn print_emoji_detection_script(ctx: &Ctx) {
    let st = ctx.st::<EmojiState>();
    if st.borrow().printed {
        return;
    }
    st.borrow_mut().printed = true;
    let hook = if env::is_admin(ctx) {
        "admin_print_footer_scripts"
    } else {
        "wp_print_footer_scripts"
    };
    if did_action(ctx, hook) > 0 {
        _print_emoji_detection_script(ctx);
    } else {
        hooks::add_action(ctx, hook, "_print_emoji_detection_script", 10, |ctx, _| {
            _print_emoji_detection_script(ctx)
        });
    }
}

/// `_print_emoji_detection_script()`.
pub fn _print_emoji_detection_script(ctx: &Ctx) {
    let f = |tag: &str, v: &str| rf_core::hooks::apply_filters_str(ctx, tag, v, &[]);
    let mut settings = rf_core::Map::new();
    settings.insert(
        "baseUrl".into(),
        json!(f(
            "emoji_url",
            "https://s.w.org/images/core/emoji/17.0.2/72x72/"
        )),
    );
    settings.insert("ext".into(), json!(f("emoji_ext", ".png")));
    settings.insert(
        "svgUrl".into(),
        json!(f(
            "emoji_svg_url",
            "https://s.w.org/images/core/emoji/17.0.2/svg/"
        )),
    );
    settings.insert("svgExt".into(), json!(f("emoji_svg_ext", ".svg")));
    let version = format!("ver={}", env::wp_version());
    let src = |file: &str, handle: &str| {
        let u =
            crate::default_scripts::includes_url_scheme(ctx, &format!("js/{file}?{version}"), None);
        apply_filters(ctx, "script_loader_src", json!(u), &[json!(handle)])
    };
    let mut source = rf_core::Map::new();
    if env::script_debug(ctx) {
        source.insert("wpemoji".into(), src("wp-emoji.js", "wpemoji"));
        source.insert("twemoji".into(), src("twemoji.js", "twemoji"));
    } else {
        source.insert(
            "concatemoji".into(),
            src("wp-emoji-release.min.js", "concatemoji"),
        );
    }
    settings.insert("source".into(), Value::Object(source));
    tags::wp_print_inline_script_tag(
        ctx,
        &env::json_hex_tag_unescaped_slashes(&Value::Object(settings)),
        attrs(&[
            ("id", json!("wp-emoji-settings")),
            ("type", json!("application/json")),
        ]),
    );
    let path = format!(
        "/js/wp-emoji-loader{}.js",
        env::wp_scripts_get_suffix(ctx, "")
    );
    let loader = crate::registry::core_data(ctx).emoji_loader.clone();
    let loader = if loader.is_empty() {
        std::fs::read_to_string(ctx.cfg().includes_dir().join(path.trim_start_matches('/')))
            .unwrap_or_default()
    } else {
        loader
    };
    let code = format!(
        "{}\n//# sourceURL={}",
        loader.trim_end_matches([' ', '\t', '\n', '\r', '\0', '\x0b']),
        esc::esc_url_raw(
            ctx,
            &crate::default_scripts::includes_url_scheme(ctx, &path, None)
        )
    );
    tags::wp_print_inline_script_tag(ctx, &code, attrs(&[("type", json!("module"))]));
}

// =========================================================================================
// load-scripts.php / load-styles.php

/// Parse the `load` query parameter like load-scripts.php (`ksort` + `implode` for arrays,
/// strip invalid characters, `array_unique( explode( ',' ) )`).
pub fn parse_load_param(v: Option<&Value>) -> Vec<String> {
    let raw = match v {
        Some(Value::Object(m)) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            keys.iter()
                .map(|k| rf_core::php::to_php_string(&m[k.as_str()]))
                .collect::<String>()
        }
        Some(Value::Array(a)) => a
            .iter()
            .map(rf_core::php::to_php_string)
            .collect::<String>(),
        Some(other) => rf_core::php::to_php_string(other),
        None => String::new(),
    };
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ',' | '_' | '-'))
        .collect();
    let mut out: Vec<String> = Vec::new();
    for h in clean.split(',') {
        if !out.iter().any(|o| o == h) {
            out.push(h.to_string());
        }
    }
    out
}

fn cache_headers(resp: &mut rf_core::Response, etag: &str, content_type: &str) {
    let expires_offset = 31_536_000i64;
    resp.set_header("Etag", etag);
    resp.set_header("Content-Type", content_type);
    let t = chrono::Utc::now() + chrono::Duration::seconds(expires_offset);
    resp.set_header(
        "Expires",
        &format!("{} GMT", t.format("%a, %d %b %Y %H:%M:%S")),
    );
    resp.set_header(
        "Cache-Control",
        &format!("public, max-age={expires_offset}"),
    );
}

fn get_file(path: &str) -> String {
    match std::fs::canonicalize(path) {
        Ok(p) if p.is_file() => std::fs::read_to_string(p).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The `wp-admin/load-scripts.php` response.
pub fn load_scripts_response(ctx: &Ctx) -> rf_core::Response {
    let load = parse_load_param(ctx.req.get.get("load"));
    // `empty( $load )`: never true in PHP (`explode()` returns at least `['']`, also for a
    // missing `load`, which gives an empty 200 response with the headers).
    if load.is_empty() {
        return rf_core::Response::new(400);
    }
    let reg = ctx.reg::<crate::registry::AssetsRegistry>();
    let s = reg
        .and_then(|r| r.admin_scripts.clone())
        .unwrap_or_default();
    let abspath = crate::registry::core_data(ctx).abspath.clone();
    let etag = s.deps.get_etag(&load);
    if ctx.req.header("if-none-match").map(|h| h.replace('\\', "")) == Some(etag.clone()) {
        return rf_core::Response::new(304);
    }
    let mut out = String::new();
    for h in &load {
        let Some(d) = s.registered(h) else { continue };
        out.push_str(&get_file(&format!("{abspath}{}", d.src_str())));
        out.push('\n');
    }
    let mut resp = rf_core::Response::text(out, "application/javascript; charset=UTF-8");
    cache_headers(&mut resp, &etag, "application/javascript; charset=UTF-8");
    resp
}

/// The `wp-admin/load-styles.php` response.
pub fn load_styles_response(ctx: &Ctx) -> rf_core::Response {
    let load = parse_load_param(ctx.req.get.get("load"));
    // `empty( $load )`: never true in PHP (`explode()` returns at least `['']`, also for a
    // missing `load`, which gives an empty 200 response with the headers).
    if load.is_empty() {
        return rf_core::Response::new(400);
    }
    let rtl = ctx.req.query("dir") == Some("rtl");
    let s = crate::registry::styles_template(ctx);
    let abspath = crate::registry::core_data(ctx).abspath.clone();
    let etag = s.deps.get_etag(&load);
    if ctx.req.header("if-none-match").map(|h| h.replace('\\', "")) == Some(etag.clone()) {
        return rf_core::Response::new(304);
    }
    let mut out = String::new();
    for h in &load {
        let Some(d) = s.registered(h) else { continue };
        if !rf_core::php::truthy(&d.src) {
            continue;
        }
        let src = d.src_str();
        let mut path = format!("{abspath}{src}");
        if rtl && d.extra.get("rtl").is_some_and(rf_core::php::truthy) {
            path = path.replace(".min.css", "-rtl.min.css");
        }
        let content = format!("{}\n", get_file(&path));
        if src.starts_with("/wp-includes/css/") {
            out.push_str(
                &content
                    .replace("../images/", "../wp-includes/images/")
                    .replace("../js/tinymce/", "../wp-includes/js/tinymce/")
                    .replace("../fonts/", "../wp-includes/fonts/"),
            );
        } else {
            out.push_str(&content.replace("../images/", "images/"));
        }
    }
    let mut resp = rf_core::Response::text(out, "text/css; charset=UTF-8");
    cache_headers(&mut resp, &etag, "text/css; charset=UTF-8");
    resp
}
