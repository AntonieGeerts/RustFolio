//! Port of `WP_Theme_JSON_Resolver` (wp-includes/class-wp-theme-json-resolver.php) and
//! `WP_Theme_JSON_Data` (wp-includes/class-wp-theme-json-data.php).
//!
//! Resolver state (the PHP static properties) lives in per-request state; parsed JSON files
//! are cached process-wide (keyed by path and modification time).

use crate::arr::{
    aget, array_replace_recursive, is_arr, isset, keys, php_empty, php_key_cmp, to_str, values,
    wp_array_get_ref, wp_array_set,
};
use crate::blocks::{block_styles_registry, block_types, register_block_style};
use crate::theme_env::{
    current_theme_supports, get_classic_theme_supports_block_editor_settings, get_theme_file_uri,
    theme_env, wp_theme_has_theme_json,
};
use crate::theme_json::ThemeJson;
use crate::theme_json::consts::LATEST_SCHEMA;
use once_cell::sync::Lazy;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::{Ctx, Map, Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::SystemTime;

/// `WP_Theme_JSON_Data`: the object passed through the `wp_theme_json_data_{origin}`
/// filters.
///
/// In RustFolio the filters receive a PHP-array-like value
/// `{"__class": "WP_Theme_JSON_Data", "origin": ..., "data": <raw theme.json>, "updates": []}`.
/// Callbacks call [`ThemeJsonData::update_with_value`] (or push partial theme.json arrays to
/// `updates` themselves), exactly like `$theme_json->update_with( $new_data )` in PHP.
#[derive(Debug, Clone)]
pub struct ThemeJsonData {
    origin: String,
    theme_json: ThemeJson,
}

impl ThemeJsonData {
    /// `new WP_Theme_JSON_Data( $data, $origin )`.
    pub fn new(ctx: &Ctx, data: &Value, origin: &str) -> Self {
        ThemeJsonData {
            origin: origin.to_string(),
            theme_json: ThemeJson::new(ctx, data, origin),
        }
    }

    /// `WP_Theme_JSON_Data::update_with( $new_data )`.
    pub fn update_with(&mut self, ctx: &Ctx, new_data: &Value) -> &mut Self {
        let incoming = ThemeJson::new(ctx, new_data, &self.origin);
        self.theme_json.merge(&incoming);
        self
    }

    /// `WP_Theme_JSON_Data::get_data()`.
    pub fn get_data(&self) -> &Value {
        self.theme_json.get_raw_data()
    }

    /// `WP_Theme_JSON_Data::get_theme_json()`.
    pub fn get_theme_json(&self) -> &ThemeJson {
        &self.theme_json
    }

    /// The value handed to filter callbacks.
    pub fn to_filter_value(&self) -> Value {
        json!({"__class": "WP_Theme_JSON_Data", "origin": self.origin, "data": self.get_data(), "updates": []})
    }

    /// Records an `update_with()` call on a filter value (for use inside filter callbacks).
    pub fn update_with_value(filter_value: &mut Value, new_data: Value) {
        let mut updates = aget(filter_value, "updates")
            .cloned()
            .unwrap_or(Value::Array(vec![]));
        crate::arr::apush(&mut updates, new_data);
        crate::arr::aset(filter_value, "updates", updates);
    }
}

/// Runs `apply_filters( "wp_theme_json_data_{$origin}", new WP_Theme_JSON_Data( ... ) )` and
/// returns the resulting `WP_Theme_JSON`.
fn filter_theme_json_data(ctx: &Ctx, hook: &str, data: &Value, origin: &str) -> ThemeJson {
    let mut d = ThemeJsonData::new(ctx, data, origin);
    if !has_filter(ctx, hook) {
        return d.theme_json;
    }
    let before = d.to_filter_value();
    let after = apply_filters(ctx, hook, before.clone(), &[]);
    if aget(&after, "__class").and_then(Value::as_str) == Some("WP_Theme_JSON_Data") {
        let updates = aget(&after, "updates").cloned().unwrap_or(Value::Null);
        if !php_empty(&updates) {
            for u in values(&updates) {
                d.update_with(ctx, u);
            }
            return d.theme_json;
        }
        if aget(&after, "data") != aget(&before, "data") {
            return ThemeJson::from_raw(aget(&after, "data").cloned().unwrap_or(Value::Null));
        }
        return d.theme_json;
    }
    // Something else was returned: `new WP_Theme_JSON( $theme_json->get_data(), $origin )`.
    let config = aget(&after, "data").cloned().unwrap_or(after);
    let origin = if origin == "theme" { "theme" } else { origin };
    ThemeJson::new(ctx, &config, origin)
}

// ---------------------------------------------------------------------------------------
// JSON files
// ---------------------------------------------------------------------------------------

type FileCache = HashMap<PathBuf, (Option<SystemTime>, Value)>;
static FILE_CACHE: Lazy<Mutex<FileCache>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// `WP_Theme_JSON_Resolver::read_json_file( $file_path )` (`array()` on failure).
pub fn read_json_file(path: &Path) -> Value {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    {
        let cache = FILE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((t, v)) = cache.get(path)
            && *t == mtime
        {
            return v.clone();
        }
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Value::Array(vec![]);
    };
    let v: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("Error when decoding {}: {e}", path.display());
            return Value::Array(vec![]);
        }
    };
    if !is_arr(&v) {
        return Value::Array(vec![]);
    }
    FILE_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf(), (mtime, v.clone()));
    v
}

/// PHP `is_readable()` (files and directories; a directory then fails to decode).
fn is_readable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok()
}

/// `WP_Theme_JSON_Resolver::translate()` without a request context: the identity (what
/// WordPress returns for `en_US` without translation filters). Prefer [`translate_theme_json`].
pub fn translate(theme_json: Value, _domain: &str) -> Value {
    theme_json
}

/// Signature of an installed gettext lookup: `(ctx, text, context, domain) -> translation`
/// (the `$translations->translate( $text, $context )` step of `translate_with_gettext_context()`).
pub type GettextWithContextFn =
    std::sync::Arc<dyn Fn(&Ctx, &str, &str, &str) -> String + Send + Sync>;

/// Translation hook for theme.json strings (gettext lives in rf-l10n, a later crate).
#[derive(Default)]
pub struct ThemeJsonTranslatorHook {
    pub f: Option<GettextWithContextFn>,
}

/// Installs the gettext lookup used to translate theme.json strings.
pub fn set_theme_json_translator(
    b: &mut rf_core::AppBuilder,
    f: impl Fn(&Ctx, &str, &str, &str) -> String + Send + Sync + 'static,
) {
    b.registry::<ThemeJsonTranslatorHook>().f = Some(std::sync::Arc::new(f));
}

static I18N_SCHEMA: once_cell::sync::OnceCell<Value> = once_cell::sync::OnceCell::new();

/// `translate_with_gettext_context( $text, $context, $domain )`: the installed lookup (identity
/// without one) followed by the `gettext_with_context` and `gettext_with_context_{$domain}`
/// filters.
pub fn translate_with_gettext_context(
    ctx: &Ctx,
    text: &str,
    context: &str,
    domain: &str,
) -> String {
    let translation = match ctx
        .reg::<ThemeJsonTranslatorHook>()
        .and_then(|h| h.f.clone())
    {
        Some(f) => f(ctx, text, context, domain),
        None => text.to_string(),
    };
    let args = [json!(text), json!(context), json!(domain)];
    let translation =
        rf_core::hooks::apply_filters_str(ctx, "gettext_with_context", translation, &args);
    rf_core::hooks::apply_filters_str(
        ctx,
        &format!("gettext_with_context_{domain}"),
        translation,
        &args,
    )
}

/// `translate_settings_using_i18n_schema( $i18n_schema, $settings, $textdomain )`.
///
/// `i18n_schema` is the decoded schema with JSON objects as maps (PHP `stdClass`) and JSON
/// arrays as lists.
pub fn translate_settings_using_i18n_schema(
    ctx: &Ctx,
    i18n_schema: &Value,
    settings: &Value,
    textdomain: &str,
) -> Value {
    if php_empty(i18n_schema) || php_empty(settings) || textdomain.is_empty() || textdomain == "0" {
        return settings.clone();
    }
    match (i18n_schema, settings) {
        (Value::String(context), Value::String(text)) => Value::String(
            translate_with_gettext_context(ctx, text, context, textdomain),
        ),
        (Value::Array(schema), Value::Array(_) | Value::Object(_)) => {
            let item_schema = schema.first().cloned().unwrap_or(Value::Null);
            Value::Array(
                values(settings)
                    .into_iter()
                    .map(|v| translate_settings_using_i18n_schema(ctx, &item_schema, v, textdomain))
                    .collect(),
            )
        }
        (Value::Object(schema), Value::Array(_) | Value::Object(_)) => {
            let mut out = Map::new();
            for (key, value) in crate::arr::entries(settings) {
                let translated = match schema
                    .get(&key)
                    .filter(|v| !v.is_null())
                    .or_else(|| schema.get("*").filter(|v| !v.is_null()))
                {
                    Some(sub) => translate_settings_using_i18n_schema(ctx, sub, value, textdomain),
                    None => value.clone(),
                };
                out.insert(key, translated);
            }
            // A PHP array keeps list shape when the keys are sequential.
            if matches!(settings, Value::Array(_)) {
                Value::Array(out.into_iter().map(|(_, v)| v).collect())
            } else {
                Value::Object(out)
            }
        }
        _ => settings.clone(),
    }
}

/// `WP_Theme_JSON_Resolver::translate( $theme_json, $domain )` using `theme-i18n.json`.
///
/// Walks the schema only when a gettext lookup is installed
/// ([`set_theme_json_translator`]) or a `gettext_with_context` filter exists; otherwise
/// every string translates to itself and the data is returned unchanged.
pub fn translate_theme_json(ctx: &Ctx, theme_json: Value, domain: &str) -> Value {
    let active = ctx
        .reg::<ThemeJsonTranslatorHook>()
        .is_some_and(|h| h.f.is_some())
        || has_filter(ctx, "gettext_with_context")
        || has_filter(ctx, &format!("gettext_with_context_{domain}"));
    if !active {
        return theme_json;
    }
    let schema = I18N_SCHEMA.get_or_init(|| {
        std::fs::read(ctx.cfg().includes_dir().join("theme-i18n.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Value::Array(vec![]))
    });
    translate_settings_using_i18n_schema(ctx, schema, &theme_json, domain)
}

// ---------------------------------------------------------------------------------------
// Resolver state
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct ResolverState {
    core: Option<Rc<ThemeJson>>,
    blocks: Option<Rc<ThemeJson>>,
    theme: Option<Rc<ThemeJson>>,
    user: Option<Rc<ThemeJson>>,
    user_custom_post_type_id: Option<u64>,
    merged: HashMap<String, Rc<ThemeJson>>,
    blocks_key: usize,
}

fn state(ctx: &Ctx) -> std::rc::Rc<std::cell::RefCell<ResolverState>> {
    let st = ctx.st::<ResolverState>();
    // has_same_registered_blocks(): invalidate when the block types list changes.
    let key = std::sync::Arc::as_ptr(&block_types(ctx)) as usize;
    if st.borrow().blocks_key != key {
        let mut s = st.borrow_mut();
        *s = ResolverState {
            blocks_key: key,
            ..Default::default()
        };
    }
    st
}

/// `WP_Theme_JSON_Resolver::clean_cached_data()`.
pub fn clean_cached_data(ctx: &Ctx) {
    *ctx.st::<ResolverState>().borrow_mut() = ResolverState::default();
}

/// `WP_Theme_JSON_Resolver::get_core_data()`.
pub fn get_core_data(ctx: &Ctx) -> Rc<ThemeJson> {
    if let Some(c) = state(ctx).borrow().core.clone() {
        return c;
    }
    let config = read_json_file(&ctx.cfg().includes_dir().join("theme.json"));
    let config = translate_theme_json(ctx, config, "default");
    let tj = Rc::new(filter_theme_json_data(
        ctx,
        "wp_theme_json_data_default",
        &config,
        "default",
    ));
    let st = state(ctx);
    let mut s = st.borrow_mut();
    s.core = Some(tj.clone());
    s.merged.clear();
    tj
}

/// `WP_Theme_JSON_Resolver::remove_json_comments()`.
fn remove_json_comments(input: &Value) -> Value {
    let mut out = input.clone();
    crate::arr::aunset(&mut out, "//");
    for k in keys(&out.clone()) {
        if let Some(v) = aget(&out, &k).filter(|v| is_arr(v)).cloned() {
            crate::arr::aset(&mut out, &k, remove_json_comments(&v));
        }
    }
    out
}

/// `WP_Theme_JSON_Resolver::get_block_data()`.
pub fn get_block_data(ctx: &Ctx) -> Rc<ThemeJson> {
    if let Some(b) = state(ctx).borrow().blocks.clone() {
        return b;
    }
    let mut config = json!({"version": LATEST_SCHEMA});
    for bt in &block_types(ctx).blocks {
        if let Some(style) = aget(&bt.supports, "__experimentalStyle").filter(|v| !v.is_null()) {
            wp_array_set(
                &mut config,
                &["styles", "blocks", bt.name.as_str()],
                remove_json_comments(style),
            );
        }
        if isset(wp_array_get_ref(
            &bt.supports,
            &["spacing", "blockGap", "__experimentalDefault"],
        )) && !isset(wp_array_get_ref(
            &config,
            &["styles", "blocks", bt.name.as_str(), "spacing", "blockGap"],
        )) {
            wp_array_set(
                &mut config,
                &["styles", "blocks", bt.name.as_str(), "spacing", "blockGap"],
                Value::Null,
            );
        }
    }
    let tj = Rc::new(filter_theme_json_data(
        ctx,
        "wp_theme_json_data_blocks",
        &config,
        "blocks",
    ));
    let st = state(ctx);
    let mut s = st.borrow_mut();
    s.blocks = Some(tj.clone());
    s.merged.clear();
    tj
}

/// `wp_register_block_style_variations_from_theme_json_partials( $variations )`.
pub fn wp_register_block_style_variations_from_theme_json_partials(
    ctx: &Ctx,
    variations: &[Value],
) {
    for variation in variations {
        let block_types = aget(variation, "blockTypes")
            .cloned()
            .unwrap_or(Value::Null);
        if php_empty(&block_types) || aget(variation, "styles").is_none_or(php_empty) {
            continue;
        }
        let name = variation_name(variation);
        let label = aget(variation, "title")
            .filter(|v| !v.is_null())
            .map(to_str)
            .unwrap_or_else(|| name.clone());
        for bt in values(&block_types) {
            let bt = to_str(bt);
            let registered = block_styles_registry(ctx)
                .borrow()
                .is_registered(&bt, &name);
            if !registered {
                register_block_style(ctx, &bt, json!({"name": name, "label": label}));
            }
        }
    }
}

fn variation_name(variation: &Value) -> String {
    match aget(variation, "slug").filter(|v| !v.is_null()) {
        Some(s) => to_str(s),
        None => {
            crate::util::wp_to_kebab_case(&aget(variation, "title").map(to_str).unwrap_or_default())
        }
    }
}

/// `WP_Theme_JSON_Resolver::inject_variations_from_block_style_variation_files()`.
fn inject_variations_from_block_style_variation_files(
    mut data: Value,
    variations: &[Value],
) -> Value {
    for variation in variations {
        let Some(mut styles) = aget(variation, "styles").filter(|v| !php_empty(v)).cloned() else {
            continue;
        };
        let Some(block_types) = aget(variation, "blockTypes")
            .filter(|v| !php_empty(v))
            .cloned()
        else {
            continue;
        };
        let name = variation_name(variation);
        for bt in values(&block_types) {
            let bt = to_str(bt);
            if let Some(top) = wp_array_get_ref(&data, &["styles", "variations", name.as_str()])
                .filter(|v| !php_empty(v))
            {
                styles = array_replace_recursive(&styles, top);
            }
            if let Some(bl) = wp_array_get_ref(
                &data,
                &["styles", "blocks", bt.as_str(), "variations", name.as_str()],
            )
            .filter(|v| !php_empty(v))
            {
                styles = array_replace_recursive(&styles, bl);
            }
            wp_array_set(
                &mut data,
                &["styles", "blocks", bt.as_str(), "variations", name.as_str()],
                styles.clone(),
            );
        }
    }
    data
}

/// `WP_Theme_JSON_Resolver::inject_variations_from_block_styles_registry()`.
fn inject_variations_from_block_styles_registry(ctx: &Ctx, mut data: Value) -> Value {
    let all = block_styles_registry(ctx)
        .borrow()
        .get_all_registered()
        .clone();
    for (bt, variations) in &all {
        for (name, variation) in variations {
            let Some(mut style_data) = aget(variation, "style_data")
                .filter(|v| !php_empty(v))
                .cloned()
            else {
                continue;
            };
            if let Some(top) = wp_array_get_ref(&data, &["styles", "variations", name.as_str()])
                .filter(|v| !php_empty(v))
            {
                style_data = array_replace_recursive(&style_data, top);
            }
            if let Some(bl) = wp_array_get_ref(
                &data,
                &["styles", "blocks", bt.as_str(), "variations", name.as_str()],
            )
            .filter(|v| !php_empty(v))
            {
                style_data = array_replace_recursive(&style_data, bl);
            }
            wp_array_set(
                &mut data,
                &["styles", "blocks", bt.as_str(), "variations", name.as_str()],
                style_data,
            );
        }
    }
    data
}

/// `WP_Theme_JSON_Resolver::get_theme_data( array(), array( 'with_supports' => ... ) )`.
pub fn get_theme_data(ctx: &Ctx, with_supports: bool) -> Rc<ThemeJson> {
    let cached = state(ctx).borrow().theme.clone();
    let theme = match cached {
        Some(t) => t,
        None => {
            let env = theme_env(ctx);
            let theme_json_file = crate::theme_env::wp_theme_get_file_path(ctx, "theme.json");
            let data = if is_readable(&theme_json_file) {
                translate_theme_json(ctx, read_json_file(&theme_json_file), &env.text_domain)
            } else {
                json!({"version": LATEST_SCHEMA})
            };
            let variations = get_style_variations(ctx, "block");
            wp_register_block_style_variations_from_theme_json_partials(ctx, &variations);
            let data = inject_variations_from_block_style_variation_files(data, &variations);
            let data = inject_variations_from_block_styles_registry(ctx, data);
            let mut theme = filter_theme_json_data(ctx, "wp_theme_json_data_theme", &data, "theme");
            if let Some(parent_file) =
                crate::theme_env::wp_theme_parent_get_file_path(ctx, "theme.json")
                && theme_json_file != parent_file
                && is_readable(&parent_file)
            {
                let parent_data = translate_theme_json(
                    ctx,
                    read_json_file(&parent_file),
                    &env.template_text_domain(ctx),
                );
                let mut parent = ThemeJson::new(ctx, &parent_data, "theme");
                parent.merge(&theme);
                theme = parent;
            }
            let rc = Rc::new(theme);
            let st = state(ctx);
            let mut s = st.borrow_mut();
            s.theme = Some(rc.clone());
            s.merged.clear();
            rc
        }
    };
    if !with_supports {
        return theme;
    }
    let mut support =
        ThemeJson::get_from_editor_settings(&get_classic_theme_supports_block_editor_settings(ctx));
    if !wp_theme_has_theme_json(ctx) {
        let unset_or = |support: &Value, path: &[&str], feature: &str| -> Value {
            Value::Bool(
                !isset(wp_array_get_ref(support, path)) || current_theme_supports(ctx, feature),
            )
        };
        let v = unset_or(
            &support,
            &["settings", "color", "palette"],
            "default-color-palette",
        );
        wp_array_set(&mut support, &["settings", "color", "defaultPalette"], v);
        let v = unset_or(
            &support,
            &["settings", "color", "gradients"],
            "default-gradient-presets",
        );
        wp_array_set(&mut support, &["settings", "color", "defaultGradients"], v);
        let v = unset_or(
            &support,
            &["settings", "typography", "fontSizes"],
            "default-font-sizes",
        );
        wp_array_set(
            &mut support,
            &["settings", "typography", "defaultFontSizes"],
            v,
        );
        let v = unset_or(
            &support,
            &["settings", "spacing", "spacingSizes"],
            "default-spacing-sizes",
        );
        wp_array_set(
            &mut support,
            &["settings", "spacing", "defaultSpacingSizes"],
            v,
        );
        wp_array_set(
            &mut support,
            &["settings", "shadow", "defaultPresets"],
            Value::Bool(false),
        );
        if current_theme_supports(ctx, "link-color") {
            wp_array_set(
                &mut support,
                &["settings", "color", "link"],
                Value::Bool(true),
            );
        }
        if current_theme_supports(ctx, "border") {
            for k in ["color", "radius", "style", "width"] {
                wp_array_set(&mut support, &["settings", "border", k], Value::Bool(true));
            }
        }
        if current_theme_supports(ctx, "appearance-tools") {
            wp_array_set(
                &mut support,
                &["settings", "appearanceTools"],
                Value::Bool(true),
            );
        }
    }
    let mut with_supports = ThemeJson::new(ctx, &support, "theme");
    with_supports.merge(&theme);
    Rc::new(with_supports)
}

/// One `wp_global_styles` post (the columns used here).
#[derive(Debug, Clone, Default)]
pub struct GlobalStylesPost {
    pub id: u64,
    pub post_content: String,
    pub post_status: String,
    pub post_name: String,
}

/// `WP_Theme_JSON_Resolver::get_user_data_from_wp_global_styles( $theme, $create_post, $post_status_filter )`.
///
/// Queries the newest `wp_global_styles` post attached to the `wp_theme` term named after
/// the stylesheet. With `create_post`, a default post is inserted when none exists.
pub fn get_user_data_from_wp_global_styles(
    ctx: &Ctx,
    stylesheet: &str,
    create_post: bool,
    post_status_filter: &[&str],
) -> Option<GlobalStylesPost> {
    if !ctx.app.has_db() {
        return None;
    }
    let db = ctx.db();
    let statuses = if post_status_filter.is_empty() {
        vec!["publish"]
    } else {
        post_status_filter.to_vec()
    };
    let sql = format!(
        "SELECT p.ID, p.post_content, p.post_status, p.post_name FROM {posts} p \
         INNER JOIN {tr} tr ON (p.ID = tr.object_id) \
         INNER JOIN {tt} tt ON (tr.term_taxonomy_id = tt.term_taxonomy_id) \
         INNER JOIN {terms} t ON (tt.term_id = t.term_id) \
         WHERE tt.taxonomy = 'wp_theme' AND t.name = ? AND p.post_type = 'wp_global_styles' AND p.post_status IN ({ph}) \
         GROUP BY p.ID ORDER BY p.post_date DESC LIMIT 0, 1",
        posts = db.posts(),
        tr = db.term_relationships(),
        tt = db.term_taxonomy(),
        terms = db.terms(),
        ph = rf_core::db::placeholders(statuses.len()),
    );
    let mut params: Vec<String> = vec![stylesheet.to_string()];
    params.extend(statuses.iter().map(|s| s.to_string()));
    match db.get_results(&sql, rf_core::db::params(&params)) {
        Ok(rows) => {
            if let Some(r) = rows.first() {
                return Some(GlobalStylesPost {
                    id: r.u64("ID"),
                    post_content: r.s("post_content").to_string(),
                    post_status: r.s("post_status").to_string(),
                    post_name: r.s("post_name").to_string(),
                });
            }
        }
        Err(e) => {
            tracing::warn!("wp_global_styles query failed: {e}");
            return None;
        }
    }
    if !create_post {
        return None;
    }
    create_global_styles_post(ctx, stylesheet)
}

/// Inserts the default `wp_global_styles` post for a theme (the `$create_post` branch).
///
/// This is a minimal `wp_insert_post()`: the post row, the `wp_theme` term and the term
/// relationship are written directly (no `save_post` hooks run).
fn create_global_styles_post(ctx: &Ctx, stylesheet: &str) -> Option<GlobalStylesPost> {
    use rf_core::db::DbValue;
    let db = ctx.db();
    let content =
        format!("{{\"version\": {LATEST_SCHEMA}, \"isGlobalStylesUserThemeJSON\": true }}");
    let name = format!("wp-global-styles-{}", rf_core::util::urlencode(stylesheet));
    let now = chrono_like_now(ctx);
    let author = ctx.current_user_id();
    let id = db
        .insert(
            &db.posts(),
            &[
                ("post_author", DbValue::from(author)),
                ("post_date", DbValue::from(now.0.clone())),
                ("post_date_gmt", DbValue::from(now.1.clone())),
                ("post_content", DbValue::from(content.clone())),
                ("post_title", DbValue::from("Custom Styles")),
                ("post_excerpt", DbValue::from("")),
                ("post_status", DbValue::from("publish")),
                ("comment_status", DbValue::from("closed")),
                ("ping_status", DbValue::from("closed")),
                ("post_password", DbValue::from("")),
                ("post_name", DbValue::from(name.clone())),
                ("to_ping", DbValue::from("")),
                ("pinged", DbValue::from("")),
                ("post_modified", DbValue::from(now.0.clone())),
                ("post_modified_gmt", DbValue::from(now.1.clone())),
                ("post_content_filtered", DbValue::from("")),
                ("post_parent", DbValue::from(0u64)),
                ("guid", DbValue::from("")),
                ("menu_order", DbValue::from(0i64)),
                ("post_type", DbValue::from("wp_global_styles")),
                ("post_mime_type", DbValue::from("")),
                ("comment_count", DbValue::from(0i64)),
            ],
        )
        .ok()?;
    // wp_set_object_terms( $id, array( $stylesheet ), 'wp_theme' ).
    let tt_id: Option<u64> = db
        .get_var(
            &format!(
                "SELECT tt.term_taxonomy_id FROM {} tt INNER JOIN {} t ON tt.term_id = t.term_id WHERE tt.taxonomy = 'wp_theme' AND t.name = ? LIMIT 1",
                db.term_taxonomy(),
                db.terms()
            ),
            (stylesheet,),
        )
        .ok()
        .flatten()
        .and_then(|s| s.parse().ok());
    let tt_id = match tt_id {
        Some(t) => t,
        None => {
            let term_id = db
                .insert(
                    &db.terms(),
                    &[
                        ("name", DbValue::from(stylesheet)),
                        (
                            "slug",
                            DbValue::from(crate::util::sanitize_title(stylesheet)),
                        ),
                        ("term_group", DbValue::from(0i64)),
                    ],
                )
                .ok()?;
            db.insert(
                &db.term_taxonomy(),
                &[
                    ("term_id", DbValue::from(term_id)),
                    ("taxonomy", DbValue::from("wp_theme")),
                    ("description", DbValue::from("")),
                    ("parent", DbValue::from(0u64)),
                    ("count", DbValue::from(0i64)),
                ],
            )
            .ok()?
        }
    };
    let _ = db.insert(
        &db.term_relationships(),
        &[
            ("object_id", DbValue::from(id)),
            ("term_taxonomy_id", DbValue::from(tt_id)),
            ("term_order", DbValue::from(0i64)),
        ],
    );
    let _ = db.query(
        &format!(
            "UPDATE {} SET count = count + 1 WHERE term_taxonomy_id = ?",
            db.term_taxonomy()
        ),
        (tt_id,),
    );
    Some(GlobalStylesPost {
        id,
        post_content: content,
        post_status: "publish".into(),
        post_name: name,
    })
}

/// (local, gmt) `Y-m-d H:i:s` timestamps for "now" (site timezone offset from `gmt_offset`).
fn chrono_like_now(ctx: &Ctx) -> (String, String) {
    let gmt = ctx.time();
    let offset_h = rf_core::php::floatval(&rf_core::options::get_option_str(ctx, "gmt_offset"));
    let local = gmt + (offset_h * 3600.0) as i64;
    (fmt_ts(local), fmt_ts(gmt))
}

fn fmt_ts(ts: i64) -> String {
    let days = ts.div_euclid(86400);
    let secs = ts.rem_euclid(86400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

/// `WP_Theme_JSON_Resolver::get_user_data()`.
pub fn get_user_data(ctx: &Ctx) -> Rc<ThemeJson> {
    if let Some(u) = state(ctx).borrow().user.clone() {
        return u;
    }
    let mut config = Value::Array(vec![]);
    let stylesheet = theme_env(ctx).stylesheet.clone();
    if let Some(post) = get_user_data_from_wp_global_styles(ctx, &stylesheet, false, &["publish"]) {
        match serde_json::from_str::<Value>(&post.post_content) {
            Err(e) => {
                tracing::warn!("Error when decoding a theme.json schema for user data. {e}");
                return Rc::new(filter_theme_json_data(
                    ctx,
                    "wp_theme_json_data_user",
                    &config,
                    "custom",
                ));
            }
            Ok(decoded) => {
                if is_arr(&decoded)
                    && aget(&decoded, "isGlobalStylesUserThemeJSON")
                        .is_some_and(rf_core::php::truthy)
                {
                    let mut d = decoded;
                    crate::arr::aunset(&mut d, "isGlobalStylesUserThemeJSON");
                    config = d;
                }
            }
        }
    }
    let tj = Rc::new(filter_theme_json_data(
        ctx,
        "wp_theme_json_data_user",
        &config,
        "custom",
    ));
    let st = state(ctx);
    let mut s = st.borrow_mut();
    s.user = Some(tj.clone());
    s.merged.clear();
    tj
}

/// `WP_Theme_JSON_Resolver::get_merged_data( $origin )` (`default`, `blocks`, `theme` or
/// `custom`).
pub fn get_merged_data(ctx: &Ctx, origin: &str) -> Rc<ThemeJson> {
    if let Some(m) = state(ctx).borrow().merged.get(origin).cloned() {
        return m;
    }
    let mut result = ThemeJson::new(ctx, &json!({"version": LATEST_SCHEMA}), "theme");
    result.merge(&get_core_data(ctx));
    if origin != "default" {
        result.merge(&get_block_data(ctx));
        if origin != "blocks" {
            result.merge(&get_theme_data(ctx, true));
            if origin != "theme" {
                result.merge(&get_user_data(ctx));
            }
        }
    }
    let rc = Rc::new(result);
    state(ctx)
        .borrow_mut()
        .merged
        .insert(origin.to_string(), rc.clone());
    rc
}

/// `WP_Theme_JSON_Resolver::get_user_global_styles_post_id()`.
pub fn get_user_global_styles_post_id(ctx: &Ctx) -> Option<u64> {
    if let Some(id) = state(ctx).borrow().user_custom_post_type_id {
        return Some(id);
    }
    let stylesheet = theme_env(ctx).stylesheet.clone();
    let post = get_user_data_from_wp_global_styles(ctx, &stylesheet, true, &["publish"])?;
    state(ctx).borrow_mut().user_custom_post_type_id = Some(post.id);
    Some(post.id)
}

/// `WP_Theme_JSON_Resolver::theme_has_support()` (deprecated).
pub fn theme_has_support(ctx: &Ctx) -> bool {
    wp_theme_has_theme_json(ctx)
}

/// `WP_Theme_JSON_Resolver::get_file_path_from_theme( $file_name, $template )`.
pub fn get_file_path_from_theme(ctx: &Ctx, file_name: &str, template: bool) -> Option<PathBuf> {
    let env = theme_env(ctx);
    let dir = if template {
        &env.template_dir
    } else {
        &env.stylesheet_dir
    };
    let c = dir.join(file_name);
    c.is_file().then_some(c)
}

fn recursively_iterate_json(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            recursively_iterate_json(&p, out);
        } else if p
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.len() > 5 && n.to_ascii_lowercase().ends_with(".json"))
        {
            out.push(p);
        }
    }
}

/// `WP_Theme_JSON_Resolver::style_variation_has_scope( $variation, $scope )`.
fn style_variation_has_scope(variation: &Value, scope: &str) -> bool {
    match scope {
        "block" => isset(aget(variation, "blockTypes")),
        "theme" => !isset(aget(variation, "blockTypes")),
        _ => false,
    }
}

/// `WP_Theme_JSON_Resolver::get_style_variations( $scope )` (`theme` or `block`).
pub fn get_style_variations(ctx: &Ctx, scope: &str) -> Vec<Value> {
    let env = theme_env(ctx);
    let base = env.stylesheet_dir.join("styles");
    let template = env.template_dir.join("styles");
    let mut files: Vec<PathBuf> = Vec::new();
    if base.is_dir() {
        recursively_iterate_json(&base, &mut files);
    }
    if template.is_dir() && template != base {
        let mut parent = Vec::new();
        recursively_iterate_json(&template, &mut parent);
        parent.retain(|p| !files.iter().any(|c| c.file_name() == p.file_name()));
        files.extend(parent);
    }
    let mut files: Vec<String> = files
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    files.sort_by(|a, b| php_key_cmp(a, b));
    let mut out = Vec::new();
    for path in files {
        let decoded = read_json_file(Path::new(&path));
        if is_arr(&decoded) && style_variation_has_scope(&decoded, scope) {
            let translated = translate_theme_json(ctx, decoded, &env.text_domain);
            let mut variation = ThemeJson::new(ctx, &translated, "theme")
                .get_raw_data()
                .clone();
            if aget(&variation, "title").is_none_or(php_empty) {
                let base = Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let title = base.strip_suffix(".json").unwrap_or(&base).to_string();
                crate::arr::aset(&mut variation, "title", Value::String(title));
            }
            out.push(variation);
        }
    }
    out
}

/// `WP_Theme_JSON_Resolver::get_resolved_theme_uris( $theme_json )`.
pub fn get_resolved_theme_uris(ctx: &Ctx, theme_json: &ThemeJson) -> Vec<Value> {
    const PLACEHOLDER: &str = "file:./";
    let data = theme_json.get_raw_data();
    let mut out = Vec::new();
    let mut resolve = |url: &str, target: String| {
        let src = url.replace(PLACEHOLDER, "");
        let mut m = Map::new();
        m.insert("name".into(), Value::String(url.to_string()));
        m.insert(
            "href".into(),
            Value::String(crate::util::sanitize_url(
                Some(ctx),
                &get_theme_file_uri(ctx, &src),
            )),
        );
        m.insert("target".into(), Value::String(target));
        m.insert(
            "type".into(),
            crate::util::wp_check_filetype_type_ctx(Some(ctx), url),
        );
        out.push(Value::Object(m));
    };
    if let Some(Value::String(url)) =
        wp_array_get_ref(data, &["styles", "background", "backgroundImage", "url"])
        && url.starts_with(PLACEHOLDER)
    {
        resolve(url, "styles.background.backgroundImage.url".into());
    }
    if let Some(blocks) = wp_array_get_ref(data, &["styles", "blocks"]).filter(|v| !php_empty(v)) {
        for (name, styles) in crate::arr::entries(blocks) {
            if let Some(Value::String(url)) =
                wp_array_get_ref(styles, &["background", "backgroundImage", "url"])
                && url.starts_with(PLACEHOLDER)
            {
                resolve(
                    url,
                    format!("styles.blocks.{name}.background.backgroundImage.url"),
                );
            }
        }
    }
    out
}

/// `WP_Theme_JSON_Resolver::resolve_theme_file_uris( $theme_json )`.
pub fn resolve_theme_file_uris(ctx: &Ctx, theme_json: Rc<ThemeJson>) -> Rc<ThemeJson> {
    let resolved = get_resolved_theme_uris(ctx, &theme_json);
    if resolved.is_empty() {
        return theme_json;
    }
    let mut data = theme_json.get_raw_data().clone();
    for r in &resolved {
        let target = aget(r, "target").map(to_str).unwrap_or_default();
        let path: Vec<&str> = target.split('.').collect();
        wp_array_set(
            &mut data,
            &path,
            aget(r, "href").cloned().unwrap_or(Value::Null),
        );
    }
    Rc::new(ThemeJson::new(ctx, &data, "theme"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps() {
        assert_eq!(fmt_ts(0), "1970-01-01 00:00:00");
        assert_eq!(fmt_ts(1_700_000_000), "2023-11-14 22:13:20");
    }

    #[test]
    fn json_comments() {
        assert_eq!(
            remove_json_comments(&json!({"//": "x", "a": {"//": 1, "b": 2}})),
            json!({"a": {"b": 2}})
        );
    }
}
