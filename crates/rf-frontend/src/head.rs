//! Front-end `wp_head` / `wp_footer` / `init` / `shutdown` callbacks of default-filters.php
//! that no earlier crate installs, and their functions: `rsd_link()`, `wp_generator()`
//! (`the_generator()`, `get_the_generator()`), `wp_preload_resources()`,
//! `wp_post_preview_js()`, `_show_post_preview()`, speculative-loading.php
//! (`wp_get_speculation_rules_configuration()`, `wp_get_speculation_rules()`,
//! `wp_print_speculation_rules()`), `wp_ob_end_flush_all()`.

use rf_core::hooks::{apply_filters, apply_filters_str, current_filter, do_action};
use rf_core::php::{to_php_string, truthy};
use rf_core::util::{JsonFlags, php_json_encode};
use rf_core::{AppBuilder, Ctx, Map, Value, json};

/// Registers (default-filters.php):
///
/// | hook | callback | priority |
/// |---|---|---|
/// | `wp_head` | `wp_preload_resources` | 1 |
/// | `wp_head` | `wp_robots` | 1 |
/// | `wp_head` | `wp_post_preview_js` | 1 |
/// | `wp_head` | `rsd_link` | 10 |
/// | `wp_head` | `wp_generator` | 10 |
/// | `wp_head` | `wp_site_icon` | 99 |
/// | `embed_head` | `wp_robots` | 10 |
/// | `wp_footer` | `wp_print_speculation_rules` | 10 |
/// | `init` | `_show_post_preview` | 10 |
/// | `shutdown` | `wp_ob_end_flush_all` | 1 |
///
/// The final order within each priority is fixed by [`crate::order::sort_front_hooks`].
pub fn register_hooks(b: &mut AppBuilder) {
    let h = &mut b.hooks;
    h.add_action("wp_head", "wp_preload_resources", 1, |ctx, _| {
        wp_preload_resources(ctx)
    });
    h.add_action("wp_head", "wp_robots", 1, |ctx, _| {
        rf_login::robots::wp_robots(ctx)
    });
    h.add_action("wp_head", "wp_post_preview_js", 1, |ctx, _| {
        wp_post_preview_js(ctx)
    });
    h.add_action("wp_head", "rsd_link", 10, |ctx, _| rsd_link(ctx));
    h.add_action("wp_head", "wp_generator", 10, |ctx, _| wp_generator(ctx));
    h.add_action("embed_head", "wp_robots", 10, |ctx, _| {
        rf_login::robots::wp_robots(ctx)
    });
    h.add_action("wp_head", "wp_site_icon", 99, |ctx, _| {
        rf_login::site_icon::wp_site_icon(ctx)
    });
    h.add_action("wp_footer", "wp_print_speculation_rules", 10, |ctx, _| {
        wp_print_speculation_rules(ctx)
    });
    h.add_action("init", "_show_post_preview", 10, |ctx, _| {
        if let Err(e) = _show_post_preview(ctx) {
            match e {
                rf_core::RfError::Halt(r) => ctx.exit(Some(*r)),
                e => tracing::warn!("_show_post_preview: {e}"),
            }
        }
    });
    h.add_action("shutdown", "wp_ob_end_flush_all", 1, |ctx, _| {
        wp_ob_end_flush_all(ctx)
    });
}

/// `rsd_link()`.
pub fn rsd_link(ctx: &Ctx) {
    let url = rf_core::links::site_url_scheme(ctx, "xmlrpc.php?rsd", Some("rpc"));
    ctx.echo(&format!(
        "<link rel=\"EditURI\" type=\"application/rsd+xml\" title=\"RSD\" href=\"{}\" />\n",
        rf_formatting::esc_url(ctx, &url)
    ));
}

/// `wp_generator()`.
pub fn wp_generator(ctx: &Ctx) {
    let ty = apply_filters_str(ctx, "wp_generator_type", "xhtml", &[]);
    the_generator(ctx, &ty);
}

/// `the_generator( $type )`.
pub fn the_generator(ctx: &Ctx, ty: &str) {
    let generator = get_the_generator(ctx, ty);
    let v = apply_filters(
        ctx,
        "the_generator",
        generator.map(Value::String).unwrap_or(Value::Null),
        &[json!(ty)],
    );
    ctx.echo(&format!("{}\n", to_php_string(&v)));
}

/// `get_bloginfo_rss( 'version' )`.
fn bloginfo_rss_version(ctx: &Ctx) -> String {
    let v = rf_core::bloginfo::get_bloginfo(ctx, "version", "display");
    let v = rf_formatting::text::wp_strip_all_tags(&v, false);
    let v = rf_formatting::texturize::convert_chars(&v);
    apply_filters_str(ctx, "get_bloginfo_rss", v, &[json!("version")])
}

/// `get_the_generator( $type )`.
pub fn get_the_generator(ctx: &Ctx, ty: &str) -> Option<String> {
    let mut ty = ty.to_string();
    if ty.is_empty() {
        let current = current_filter(ctx)?;
        ty = match current.as_str() {
            "rss2_head" | "commentsrss2_head" => "rss2",
            "rss_head" | "opml_head" => "comment",
            "rdf_header" => "rdf",
            "atom_head" | "comments_atom_head" | "app_head" => "atom",
            _ => "",
        }
        .to_string();
    }
    let version = || {
        rf_formatting::esc_attr(
            ctx,
            &rf_core::bloginfo::get_bloginfo(ctx, "version", "display"),
        )
    };
    let generator = match ty.as_str() {
        "html" => format!(
            "<meta name=\"generator\" content=\"WordPress {}\">",
            version()
        ),
        "xhtml" => format!(
            "<meta name=\"generator\" content=\"WordPress {}\" />",
            version()
        ),
        "atom" => format!(
            "<generator uri=\"https://wordpress.org/\" version=\"{}\">WordPress</generator>",
            rf_formatting::esc_attr(ctx, &bloginfo_rss_version(ctx))
        ),
        "rss2" => format!(
            "<generator>{}</generator>",
            rf_formatting::sanitize_url(
                ctx,
                &format!("https://wordpress.org/?v={}", bloginfo_rss_version(ctx)),
                None
            )
        ),
        "rdf" => format!(
            "<admin:generatorAgent rdf:resource=\"{}\" />",
            rf_formatting::sanitize_url(
                ctx,
                &format!("https://wordpress.org/?v={}", bloginfo_rss_version(ctx)),
                None
            )
        ),
        "comment" => format!("<!-- generator=\"WordPress/{}\" -->", version()),
        "export" => format!(
            "<!-- generator=\"WordPress/{}\" created=\"{}\" -->",
            rf_formatting::esc_attr(ctx, &bloginfo_rss_version(ctx)),
            rf_l10n::date::current_time(ctx, "Y-m-d H:i", true)
        ),
        _ => String::new(),
    };
    Some(apply_filters_str(
        ctx,
        &format!("get_the_generator_{ty}"),
        generator,
        &[json!(ty)],
    ))
}

/// `wp_preload_resources()`.
pub fn wp_preload_resources(ctx: &Ctx) {
    let preload = apply_filters(ctx, "wp_preload_resources", Value::Array(Vec::new()), &[]);
    let list: Vec<Value> = match preload {
        Value::Array(a) => a,
        Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        _ => return,
    };
    let mut unique: indexmap::IndexMap<String, Map<String, Value>> = indexmap::IndexMap::new();
    for resource in list {
        let Value::Object(attributes) = resource else {
            continue;
        };
        if let Some(href) = attributes.get("href") {
            let href = to_php_string(href);
            if unique.contains_key(&href) {
                continue;
            }
            unique.insert(href, attributes);
        } else if attributes.get("as").is_some_and(|a| a == "image")
            && (attributes.contains_key("imagesrcset") || attributes.contains_key("imagesizes"))
        {
            let key = attributes
                .get("imagesrcset")
                .map(to_php_string)
                .unwrap_or_default();
            if unique.contains_key(&key) {
                continue;
            }
            unique.insert(key, attributes);
        }
    }
    const SUPPORTED: [&str; 8] = [
        "as",
        "crossorigin",
        "href",
        "imagesrcset",
        "imagesizes",
        "type",
        "media",
        "fetchpriority",
    ];
    for res in unique.values() {
        let mut html = String::new();
        for (key, value) in res {
            if !matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
                continue;
            }
            let numeric_key = rf_core::php::is_numeric(key);
            if !SUPPORTED.contains(&key.as_str()) && !numeric_key {
                continue;
            }
            let is_image = res.get("as").is_some_and(|a| a == "image");
            if key == "imagesrcset" && !is_image {
                continue;
            }
            if key == "imagesizes" && (!is_image || !res.contains_key("imagesrcset")) {
                continue;
            }
            let value = if key == "href" {
                rf_formatting::esc_url(ctx, &to_php_string(value))
            } else {
                rf_formatting::esc_attr(ctx, &to_php_string(value))
            };
            if !numeric_key {
                html.push_str(&format!("{key}=\"{value}\" "));
            } else {
                html.push_str(&format!("{value} "));
            }
        }
        let html = html.trim();
        ctx.echo(&format!("<link rel=\"preload\" {html} />\n"));
    }
}

/// `wp_post_preview_js()`.
pub fn wp_post_preview_js(ctx: &Ctx) {
    if !rf_query::conditionals::is_preview(ctx) {
        return;
    }
    let Some(post) = rf_query::global_post(ctx) else {
        return;
    };
    // Has to match the window name used in post_submit_meta_box().
    let name = format!("wp-preview-{}", post.id);
    let script = format!(
        "\t<script>\n\t( function() {{\n\t\tvar query = document.location.search;\n\n\t\tif ( query && query.indexOf( 'preview=true' ) !== -1 ) {{\n\t\t\twindow.name = '{name}';\n\t\t}}\n\n\t\tif ( window.addEventListener ) {{\n\t\t\twindow.addEventListener( 'pagehide', function() {{ window.name = ''; }} );\n\t\t}}\n\t}}());\n\t//# sourceURL=wp_post_preview_js\t</script>\n\t"
    );
    rf_assets::tags::wp_print_inline_script_tag(
        ctx,
        &rf_assets::tags::wp_remove_surrounding_empty_script_tags(&script),
        Map::new(),
    );
}

/// `_show_post_preview()` (on `init`): checks the preview nonce of `?preview_id=` requests
/// and adds `_set_preview` on `the_preview`.
pub fn _show_post_preview(ctx: &Ctx) -> rf_core::RfResult<()> {
    let (Some(id), Some(nonce)) = (ctx.req.query("preview_id"), ctx.req.query("preview_nonce"))
    else {
        return Ok(());
    };
    let id = rf_core::php::intval(id);
    if rf_auth::wp_verify_nonce(ctx, nonce, &format!("post_preview_{id}")).is_none() {
        let msg = rf_l10n::__(
            ctx,
            "Sorry, you are not allowed to preview drafts.",
            "default",
        );
        return Err(rf_auth::wp_die(ctx, msg, "", rf_auth::DieArgs::status(403)));
    }
    rf_core::hooks::add_filter(ctx, "the_preview", "_set_preview", 10, |ctx, v, _| {
        _set_preview(ctx, v)
    });
    Ok(())
}

/// `_set_preview( $post )`: the post with the title, content and excerpt of its latest
/// autosave (by any user), plus the preview filters on `get_the_terms` / `get_post_metadata`.
pub fn _set_preview(ctx: &Ctx, post: Value) -> Value {
    let Some(p) = rf_models::posts::post_from_value(&post) else {
        return post;
    };
    let autosave = rf_models::revisions::wp_get_post_autosave(ctx, p.id, 0)
        .ok()
        .flatten();
    let post = match (autosave, post) {
        (Some(preview), Value::Object(mut m)) => {
            // `$preview = sanitize_post( $preview )` + copy the three fields.
            m.insert("post_content".into(), json!(preview.post_content));
            m.insert("post_title".into(), json!(preview.post_title));
            m.insert("post_excerpt".into(), json!(preview.post_excerpt));
            Value::Object(m)
        }
        (_, post) => post,
    };
    rf_core::hooks::add_filter(
        ctx,
        "get_the_terms",
        "_wp_preview_terms_filter",
        10,
        |ctx, v, a| {
            _wp_preview_terms_filter(
                ctx,
                v,
                a.first().map(rf_core::php::value_intval).unwrap_or(0),
                &arg_str(a, 1),
            )
        },
    );
    rf_core::hooks::add_filter(
        ctx,
        "get_post_metadata",
        "_wp_preview_post_thumbnail_filter",
        10,
        |ctx, v, a| {
            _wp_preview_post_thumbnail_filter(
                ctx,
                v,
                a.first().map(rf_core::php::value_intval).unwrap_or(0),
                &arg_str(a, 1),
            )
        },
    );
    rf_core::hooks::add_filter(
        ctx,
        "get_post_metadata",
        "_wp_preview_meta_filter",
        10,
        |ctx, v, a| {
            let single = a.get(2).is_some_and(truthy);
            _wp_preview_meta_filter(
                ctx,
                v,
                a.first().map(rf_core::php::value_intval).unwrap_or(0),
                &arg_str(a, 1),
                single,
            )
        },
    );
    post
}

fn arg_str(args: &[Value], i: usize) -> String {
    args.get(i).map(to_php_string).unwrap_or_default()
}

/// `$_REQUEST[ $key ]` as a string (`''` when missing).
fn request_str(ctx: &Ctx, key: &str) -> String {
    ctx.req
        .param_value(key)
        .map(to_php_string)
        .unwrap_or_default()
}

/// `_wp_preview_terms_filter( $terms, $post_id, $taxonomy )`: the post format of a preview
/// (`$_REQUEST['post_format']`).
pub fn _wp_preview_terms_filter(ctx: &Ctx, terms: Value, post_id: i64, taxonomy: &str) -> Value {
    let Some(post) = rf_query::global_post(ctx) else {
        return terms;
    };
    let format = request_str(ctx, "post_format");
    if !truthy(&json!(format))
        || post.id as i64 != post_id
        || taxonomy != "post_format"
        || post.post_type == "revision"
    {
        return terms;
    }
    if format == "standard" {
        return Value::Array(Vec::new());
    }
    let slug = format!(
        "post-format-{}",
        rf_formatting::sanitize::sanitize_key(ctx, &format)
    );
    match rf_models::terms::get_term_by(ctx, "slug", &json!(slug), "post_format") {
        Ok(Some(term)) => json!([rf_models::terms::term_to_value(&term)]),
        _ => terms,
    }
}

/// `_wp_preview_post_thumbnail_filter( $value, $post_id, $meta_key )`: the featured image of
/// a preview (`$_REQUEST['_thumbnail_id']`).
pub fn _wp_preview_post_thumbnail_filter(
    ctx: &Ctx,
    value: Value,
    post_id: i64,
    meta_key: &str,
) -> Value {
    let Some(post) = rf_query::global_post(ctx) else {
        return value;
    };
    let thumbnail = request_str(ctx, "_thumbnail_id");
    let preview_id = request_str(ctx, "preview_id");
    if !truthy(&json!(thumbnail))
        || !truthy(&json!(preview_id))
        || post.id as i64 != post_id
        || post_id != rf_core::php::intval(&preview_id)
        || meta_key != "_thumbnail_id"
        || post.post_type == "revision"
    {
        return value;
    }
    let thumbnail_id = rf_core::php::intval(&thumbnail);
    if thumbnail_id <= 0 {
        return json!("");
    }
    json!(thumbnail_id.to_string())
}

/// `_wp_preview_meta_filter( $value, $object_id, $meta_key, $single )`: the revisioned meta of
/// the post's autosave.
pub fn _wp_preview_meta_filter(
    ctx: &Ctx,
    value: Value,
    object_id: i64,
    meta_key: &str,
    single: bool,
) -> Value {
    let Some(post) = rf_query::global_post(ctx) else {
        return value;
    };
    if post.id as i64 != object_id
        || !rf_models::revisions::wp_post_revision_meta_keys(ctx, &post.post_type)
            .iter()
            .any(|k| k == meta_key)
        || post.post_type == "revision"
    {
        return value;
    }
    let Some(preview) = rf_models::revisions::wp_get_post_autosave(ctx, post.id, 0)
        .ok()
        .flatten()
    else {
        return value;
    };
    rf_models::meta::get_post_meta(ctx, preview.id, meta_key, single).unwrap_or(Value::Bool(false))
}

/// `wp_ob_end_flush_all()` (on `shutdown` @1): flushes every open output buffer.
pub fn wp_ob_end_flush_all(ctx: &Ctx) {
    while ctx.ob_level() > 1 {
        ctx.ob_end_flush();
    }
}

// ---------------------------------------------------------------------------------------
// speculative-loading.php

const MODES: [&str; 2] = ["prefetch", "prerender"];
const EAGERNESS: [&str; 4] = ["immediate", "eager", "moderate", "conservative"];

fn is_valid_mode(v: &Value) -> bool {
    v.as_str().is_some_and(|s| MODES.contains(&s))
}

fn is_valid_eagerness(v: &Value) -> bool {
    v.as_str().is_some_and(|s| EAGERNESS.contains(&s))
}

/// `wp_get_speculative_loading_override( $name )` (environment variable or constant).
fn wp_get_speculative_loading_override(ctx: &Ctx, name: &str) -> Option<String> {
    let mut value = std::env::var(name).ok();
    if let Some(s) = ctx.cfg().constant(name) {
        value = Some(s.to_string());
    }
    value
}

/// `wp_get_speculation_rules_default_configuration()`.
pub fn wp_get_speculation_rules_default_configuration(ctx: &Ctx) -> (String, String) {
    let mut mode = "prefetch".to_string();
    if let Some(m) = wp_get_speculative_loading_override(ctx, "WP_SPECULATIVE_LOADING_DEFAULT_MODE")
        && MODES.contains(&m.as_str())
    {
        mode = m;
    }
    let mut eagerness = "conservative".to_string();
    if let Some(e) =
        wp_get_speculative_loading_override(ctx, "WP_SPECULATIVE_LOADING_DEFAULT_EAGERNESS")
        && EAGERNESS.contains(&e.as_str())
        && e != "immediate"
    {
        eagerness = e;
    }
    (mode, eagerness)
}

/// `wp_get_speculation_rules_configuration()`: `(mode, eagerness)` or `None`.
pub fn wp_get_speculation_rules_configuration(ctx: &Ctx) -> Option<(String, String)> {
    let config = if !ctx.is_user_logged_in()
        && truthy(&rf_core::options::get_option(ctx, "permalink_structure"))
    {
        json!({"mode": "auto", "eagerness": "auto"})
    } else {
        Value::Null
    };
    let config = apply_filters(ctx, "wp_speculation_rules_configuration", config, &[]);
    if config.is_null() {
        return None;
    }
    let (default_mode, default_eagerness) = wp_get_speculation_rules_default_configuration(ctx);
    let Value::Object(c) = config else {
        return Some((default_mode, default_eagerness));
    };
    let mode = match c.get("mode") {
        Some(m) if m != "auto" && is_valid_mode(m) => to_php_string(m),
        _ => default_mode,
    };
    let eagerness = match c.get("eagerness") {
        Some(e) if e != "auto" && is_valid_eagerness(e) && e != "immediate" => to_php_string(e),
        _ => default_eagerness,
    };
    Some((mode, eagerness))
}

/// The path of a URL (`wp_parse_url( $url, PHP_URL_PATH )`, `''` when none).
fn url_path(url: &str) -> String {
    let rest = match url.find("://") {
        Some(i) => {
            let after = &url[i + 3..];
            match after.find('/') {
                Some(j) => &after[j..],
                None => "",
            }
        }
        None => url,
    };
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// `WP_URL_Pattern_Prefixer::escape_pattern_string()` (`addcslashes( $str, '+*?:{}()\\' )`).
fn escape_pattern_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "+*?:{}()\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn trailingslashit(s: &str) -> String {
    format!("{}/", s.trim_end_matches(['/', '\\']))
}

/// `WP_URL_Pattern_Prefixer` with the default contexts.
pub struct UrlPatternPrefixer {
    contexts: indexmap::IndexMap<&'static str, String>,
}

impl UrlPatternPrefixer {
    /// `WP_URL_Pattern_Prefixer::get_default_contexts()`.
    pub fn new(ctx: &Ctx) -> Self {
        let ctxp = |url: String| escape_pattern_string(&trailingslashit(&url_path(&url)));
        let mut contexts = indexmap::IndexMap::new();
        contexts.insert("home", ctxp(rf_core::links::home_url(ctx, "/")));
        contexts.insert("site", ctxp(rf_core::links::site_url(ctx, "/")));
        contexts.insert(
            "uploads",
            ctxp(rf_models::attachments::wp_upload_dir(ctx, None, false).baseurl),
        );
        contexts.insert("content", ctxp(rf_core::links::content_url(ctx, "")));
        contexts.insert("plugins", ctxp(rf_core::links::plugins_url(ctx, "", "")));
        contexts.insert(
            "template",
            ctxp(rf_theme::dirs::get_stylesheet_directory_uri(ctx)),
        );
        contexts.insert(
            "stylesheet",
            ctxp(rf_theme::dirs::get_template_directory_uri(ctx)),
        );
        UrlPatternPrefixer { contexts }
    }

    /// `prefix_path_pattern( $path_pattern, $context )`.
    pub fn prefix_path_pattern(&self, path_pattern: &str, context: &str) -> String {
        let Some(context_path) = self.contexts.get(context) else {
            return path_pattern.to_string();
        };
        let mut escaped = context_path.clone();
        if context_path.contains([':', '?', '#']) {
            escaped = format!("{{{}}}/", &context_path[..context_path.len() - 1]);
        }
        let mut p = path_pattern;
        if let Some(rest) = p.strip_prefix(context_path.as_str()) {
            p = rest;
        }
        format!("{escaped}{}", p.trim_start_matches('/'))
    }
}

/// `wp_get_speculation_rules()`: the rules as their JSON value (`WP_Speculation_Rules`
/// serialized), or `None`. The `wp_load_speculation_rules` action receives that value.
pub fn wp_get_speculation_rules(ctx: &Ctx) -> Option<Value> {
    let (mode, eagerness) = wp_get_speculation_rules_configuration(ctx)?;
    let prefixer = UrlPatternPrefixer::new(ctx);
    let mut base: Vec<String> = vec![
        prefixer.prefix_path_pattern("/wp-*.php", "site"),
        prefixer.prefix_path_pattern("/wp-admin/*", "site"),
        prefixer.prefix_path_pattern("/*", "uploads"),
        prefixer.prefix_path_pattern("/*", "content"),
        prefixer.prefix_path_pattern("/*", "plugins"),
        prefixer.prefix_path_pattern("/*", "template"),
        prefixer.prefix_path_pattern("/*", "stylesheet"),
    ];
    if truthy(&rf_core::options::get_option(ctx, "permalink_structure")) {
        base.push(prefixer.prefix_path_pattern("/*\\?(.+)", "home"));
    } else {
        base.push(prefixer.prefix_path_pattern("/*\\?*(^|&)*nonce*=*", "home"));
    }
    let extra = apply_filters(
        ctx,
        "wp_speculation_rules_href_exclude_paths",
        Value::Array(Vec::new()),
        &[json!(mode)],
    );
    let extra: Vec<String> = match extra {
        Value::Array(a) => a
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Value::Object(m) => m
            .into_iter()
            .filter_map(|(_, v)| v.as_str().map(str::to_string))
            .collect(),
        Value::String(s) => vec![s],
        _ => Vec::new(),
    };
    let mut href_exclude_paths: Vec<String> = Vec::new();
    for p in base.into_iter().chain(
        extra
            .iter()
            .map(|p| prefixer.prefix_path_pattern(p, "home")),
    ) {
        if !href_exclude_paths.contains(&p) {
            href_exclude_paths.push(p);
        }
    }
    let mut conditions = vec![
        json!({"href_matches": prefixer.prefix_path_pattern("/*", "home")}),
        json!({"not": {"href_matches": href_exclude_paths}}),
        json!({"not": {"selector_matches": "a[rel~=\"nofollow\"]"}}),
        json!({"not": {"selector_matches": format!(".no-{mode}, .no-{mode} a")}}),
    ];
    if mode == "prerender" {
        conditions.push(json!({"not": {"selector_matches": ".no-prefetch, .no-prefetch a"}}));
    }
    let mut rules = Map::new();
    rules.insert(
        mode.clone(),
        json!([{"source": "document", "where": {"and": conditions}, "eagerness": eagerness}]),
    );
    let rules = Value::Object(rules);
    do_action(
        ctx,
        "wp_load_speculation_rules",
        std::slice::from_ref(&rules),
    );
    Some(rules)
}

/// `wp_print_speculation_rules()` (on `wp_footer`).
pub fn wp_print_speculation_rules(ctx: &Ctx) {
    let Some(rules) = wp_get_speculation_rules(ctx) else {
        return;
    };
    let json = php_json_encode(
        &rules,
        JsonFlags {
            hex_tag: true,
            unescaped_slashes: true,
            ..Default::default()
        },
    );
    let mut attrs = Map::new();
    attrs.insert("type".into(), json!("speculationrules"));
    rf_assets::tags::wp_print_inline_script_tag(ctx, &json, attrs);
}
