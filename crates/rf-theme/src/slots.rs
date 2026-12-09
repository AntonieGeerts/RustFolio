//! Pluggable integration points for functionality that lives in sibling (wave-2) or later
//! crates. Every slot is optional and has a documented fallback that matches what a
//! default WordPress install produces when that subsystem has nothing to contribute.
//!
//! Install at boot:
//! ```ignore
//! rf_theme::slots::slots_mut(&mut b).filter_content_tags = Some(Arc::new(|ctx, html, context| ...));
//! ```

use rf_core::{AppBuilder, Ctx, Map, Value, WpError};
use std::sync::Arc;

/// Facts about the main query (`$wp_query` conditionals) needed by theme functions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueryFacts {
    /// `is_front_page()`.
    pub is_front_page: bool,
    /// `is_home()`.
    pub is_home: bool,
    /// `is_paged()`.
    pub is_paged: bool,
    /// `is_singular()`.
    pub is_singular: bool,
    /// `get_queried_object_id()`.
    pub queried_object_id: u64,
    /// `$wp_query->post_count`.
    pub post_count: u64,
    /// `have_posts()` before the loop starts.
    pub have_posts: bool,
    /// `in_the_loop()`.
    pub in_the_loop: bool,
    /// `is_main_query()` (the global `$wp_query` is the main query).
    pub is_main_query: bool,
    /// `$wp_query->before_loop`.
    pub before_loop: bool,
}

/// `fn(ctx) -> facts`.
pub type QueryFactsFn = Arc<dyn Fn(&Ctx) -> QueryFacts + Send + Sync>;
/// `fn(ctx, text) -> text`.
pub type TextFn = Arc<dyn Fn(&Ctx, &str) -> String + Send + Sync>;
/// `fn(ctx, text, context) -> text`.
pub type TextContextFn = Arc<dyn Fn(&Ctx, &str, &str) -> String + Send + Sync>;
/// `fn(ctx) -> String`.
pub type CtxStringFn = Arc<dyn Fn(&Ctx) -> String + Send + Sync>;
/// `fn(ctx)`.
pub type CtxFn = Arc<dyn Fn(&Ctx) + Send + Sync>;
/// `wp_get_attachment_image( $attachment_id, $size, $icon, $attr )`.
pub type AttachmentImageFn = Arc<dyn Fn(&Ctx, u64, &str, bool, &Map<String, Value>) -> String + Send + Sync>;
/// Runs the Loop for a singular template: for each post, set it up (`the_post()`) and call
/// the closure.
pub type SingularLoopFn = Arc<dyn Fn(&Ctx, &mut dyn FnMut()) + Send + Sync>;
/// `get_edit_post_link( $post_id, $context )`.
pub type EditPostLinkFn = Arc<dyn Fn(&Ctx, u64, &str) -> String + Send + Sync>;
/// Fetches patterns from the WordPress.org pattern directory
/// (`rest_do_request( '/wp/v2/pattern-directory/patterns' )` with the given query params).
pub type RemotePatternsFn = Arc<dyn Fn(&Ctx, &Map<String, Value>) -> Result<Vec<Value>, WpError> + Send + Sync>;
/// `wp_calculate_image_srcset()` / `wp_calculate_image_sizes()`:
/// `(ctx, [width, height], src, image_meta, attachment_id) -> Option<String>`.
pub type ImageSrcsetFn = Arc<dyn Fn(&Ctx, [u64; 2], &str, &Value, u64) -> Option<String> + Send + Sync>;
/// `wp_get_loading_optimization_attributes( $tag_name, $attr, $context )`.
pub type LoadingAttrsFn = Arc<dyn Fn(&Ctx, &str, &Map<String, Value>, &str) -> Map<String, Value> + Send + Sync>;
/// `fn(ctx) -> Value`.
pub type CtxValueFn = Arc<dyn Fn(&Ctx) -> Value + Send + Sync>;
/// `fn(ctx) -> bool`.
pub type CtxBoolFn = Arc<dyn Fn(&Ctx) -> bool + Send + Sync>;

/// Optional implementations provided by other crates.
#[derive(Default, Clone)]
pub struct ThemeSlots {
    /// Main query conditionals (rf-query). Fallback: all false / zero.
    pub query_facts: Option<QueryFactsFn>,
    /// The Loop over a singular main query (rf-query): `while ( have_posts() ) {
    /// the_post(); ... }`. Fallback: the closure is not called, i.e. the template is
    /// rendered without post context (see [`crate::get_the_block_template_html`]).
    pub singular_loop: Option<SingularLoopFn>,
    /// `wp_filter_content_tags( $content, $context )` (rf-media). Fallback: identity.
    pub filter_content_tags: Option<TextContextFn>,
    /// `$wp_embed->run_shortcode( $content )` (rf-media). Fallback: identity.
    pub embed_run_shortcode: Option<TextFn>,
    /// `$wp_embed->autoembed( $content )` (rf-media). Fallback: identity.
    pub embed_autoembed: Option<TextFn>,
    /// `wp_get_attachment_image()` (rf-media). Fallback: a minimal `<img>` built from
    /// `wp_get_attachment_image_src()` with `width`/`height`/`src`/`class`/`alt` and the
    /// given attributes (no `srcset`/`sizes`/`decoding`).
    pub attachment_image: Option<AttachmentImageFn>,
    /// `wp_calculate_image_srcset()` (rf-media). Fallback: none.
    pub image_srcset: Option<ImageSrcsetFn>,
    /// `wp_calculate_image_sizes()` (rf-media). Fallback: none.
    pub image_sizes: Option<ImageSrcsetFn>,
    /// `wp_get_loading_optimization_attributes()` (rf-media). Fallback:
    /// [`wp_get_loading_optimization_attributes`], a port keeping its own per-request
    /// media count / high-priority flag (install rf-media's implementation so that the
    /// state is shared with the content filters).
    pub loading_attributes: Option<LoadingAttrsFn>,
    /// `wp_get_document_title()` (rf-query). Fallback: [`wp_get_document_title`]'s
    /// front-page/other approximation.
    pub document_title: Option<CtxStringFn>,
    /// `get_edit_post_link( $id, $context )` (rf-rewrite). Fallback:
    /// `admin_url( 'post.php?post=ID&action=edit' )`.
    pub edit_post_link: Option<EditPostLinkFn>,
    /// `flush_rewrite_rules()` (rf-rewrite), called by `check_theme_switched()`. Fallback:
    /// deletes the `rewrite_rules` option (what a soft flush leaves behind until the rules
    /// are regenerated).
    pub flush_rewrite_rules: Option<CtxFn>,
    /// `is_customize_preview()` (customizer). Fallback: false.
    pub is_customize_preview: Option<CtxBoolFn>,
    /// Pattern directory requests (rf-rest). Fallback: an `http_request_failed` error, i.e.
    /// what an offline site gets — no remote patterns are registered.
    pub remote_patterns: Option<RemotePatternsFn>,
    /// `$wp_registered_sidebars` for `switch_theme()` (widgets), stored as the
    /// `wp_classic_sidebars` theme mod of block themes. Fallback: an empty array.
    pub registered_sidebars: Option<CtxValueFn>,
    /// `$sidebars_widgets` for `switch_theme()` (widgets). Fallback: none (no
    /// `sidebars_widgets` theme mod is written).
    pub sidebars_widgets: Option<CtxValueFn>,
    /// `wp_get_document_title()`-independent `get_bloginfo( 'name', 'display' )`. Fallback:
    /// `apply_filters( 'bloginfo', get_option( 'blogname' ), 'name' )`.
    pub bloginfo_name: Option<CtxStringFn>,
    /// `language_attributes()` markup for the template canvas (front end). Fallback:
    /// `dir="rtl"` when RTL plus `lang="{get_locale() with dashes}"`, filtered through
    /// `language_attributes`.
    pub language_attributes: Option<CtxStringFn>,
    /// `body_class()` attribute markup (`class="..."`) for the template canvas (rf-query).
    /// Fallback: `class=""`.
    pub body_class: Option<CtxStringFn>,
}

/// Get-or-create the slots on the builder.
pub fn slots_mut(b: &mut AppBuilder) -> &mut ThemeSlots {
    b.registry::<ThemeSlots>()
}

/// The installed slots (empty when none).
pub fn slots(ctx: &Ctx) -> ThemeSlots {
    ctx.reg::<ThemeSlots>().cloned().unwrap_or_default()
}

/// Main query facts via the slot.
pub fn query_facts(ctx: &Ctx) -> QueryFacts {
    match ctx.reg::<ThemeSlots>().and_then(|s| s.query_facts.clone()) {
        Some(f) => f(ctx),
        None => QueryFacts::default(),
    }
}

/// `is_customize_preview()` via the slot.
pub fn is_customize_preview(ctx: &Ctx) -> bool {
    match ctx.reg::<ThemeSlots>().and_then(|s| s.is_customize_preview.clone()) {
        Some(f) => f(ctx),
        None => false,
    }
}

/// `wp_filter_content_tags( $content, $context )` via the slot.
pub fn wp_filter_content_tags(ctx: &Ctx, content: &str, context: &str) -> String {
    match ctx.reg::<ThemeSlots>().and_then(|s| s.filter_content_tags.clone()) {
        Some(f) => f(ctx, content, context),
        None => content.to_string(),
    }
}

/// `flush_rewrite_rules()` via the slot (fallback: delete the `rewrite_rules` option).
pub fn flush_rewrite_rules(ctx: &Ctx) {
    match ctx.reg::<ThemeSlots>().and_then(|s| s.flush_rewrite_rules.clone()) {
        Some(f) => f(ctx),
        None => {
            if ctx.app.has_db() {
                let _ = rf_core::options::update_option(ctx, "rewrite_rules", Value::String(String::new()), None);
            }
        }
    }
}

/// `get_bloginfo( 'name', 'display' )` via the slot.
pub fn bloginfo_name_display(ctx: &Ctx) -> String {
    match ctx.reg::<ThemeSlots>().and_then(|s| s.bloginfo_name.clone()) {
        Some(f) => f(ctx),
        None => {
            let name = if ctx.app.has_db() { rf_core::options::get_option_str(ctx, "blogname") } else { String::new() };
            rf_core::hooks::apply_filters_str(ctx, "bloginfo", name, &[Value::String("name".into())])
        }
    }
}

/// `wp_get_document_title()` via the slot (rf-query). The fallback follows WordPress with
/// the [`QueryFacts`] available: the site name on the front page (plus the tagline), else an
/// empty title followed by the site name; `pre_get_document_title`,
/// `document_title_separator`, `document_title_parts` and `document_title` are applied.
pub fn wp_get_document_title(ctx: &Ctx) -> String {
    if let Some(f) = ctx.reg::<ThemeSlots>().and_then(|s| s.document_title.clone()) {
        return f(ctx);
    }
    use rf_core::hooks::{apply_filters, apply_filters_str};
    let pre = apply_filters(ctx, "pre_get_document_title", Value::from(""), &[]);
    if rf_core::php::truthy(&pre) {
        return rf_core::php::to_php_string(&pre);
    }
    let q = query_facts(ctx);
    let mut title = Map::new();
    title.insert("title".into(), Value::from(if q.is_front_page { bloginfo_name_display(ctx) } else { String::new() }));
    if q.is_front_page {
        let d = if ctx.app.has_db() { rf_core::options::get_option_str(ctx, "blogdescription") } else { String::new() };
        title.insert("tagline".into(), Value::from(apply_filters_str(ctx, "bloginfo", d, &[Value::from("description")])));
    } else {
        title.insert("site".into(), Value::from(bloginfo_name_display(ctx)));
    }
    let sep = apply_filters_str(ctx, "document_title_separator", "-", &[]);
    let title = apply_filters(ctx, "document_title_parts", Value::Object(title), &[]);
    let parts: Vec<String> = match &title {
        Value::Object(m) => m.values().filter(|v| rf_core::php::truthy(v)).map(rf_core::php::to_php_string).collect(),
        Value::Array(a) => a.iter().filter(|v| rf_core::php::truthy(v)).map(rf_core::php::to_php_string).collect(),
        _ => Vec::new(),
    };
    apply_filters_str(ctx, "document_title", parts.join(&format!(" {sep} ")), &[])
}

/// `get_edit_post_link( $id, $context )` via the slot.
pub fn get_edit_post_link(ctx: &Ctx, id: u64, context: &str) -> String {
    match ctx.reg::<ThemeSlots>().and_then(|s| s.edit_post_link.clone()) {
        Some(f) => f(ctx, id, context),
        None => {
            let action = "&amp;action=edit";
            let _ = context;
            rf_core::links::admin_url(ctx, &format!("post.php?post={id}{action}"))
        }
    }
}

/// Per-request state of the loading optimization fallback (`wp_increase_content_media_count()`
/// and `wp_high_priority_element_flag()` statics).
#[derive(Debug, Clone)]
pub struct LoadingOptimizationState {
    pub content_media_count: i64,
    pub high_priority_element: bool,
    omit_threshold: Option<i64>,
}

impl Default for LoadingOptimizationState {
    fn default() -> Self {
        LoadingOptimizationState { content_media_count: 0, high_priority_element: true, omit_threshold: None }
    }
}

/// `wp_increase_content_media_count( $amount )`.
pub fn wp_increase_content_media_count(ctx: &Ctx, amount: i64) -> i64 {
    let st = ctx.st::<LoadingOptimizationState>();
    let mut st = st.borrow_mut();
    st.content_media_count += amount;
    st.content_media_count
}

/// `wp_omit_loading_attr_threshold()` (filter `wp_omit_loading_attr_threshold`, default 3).
pub fn wp_omit_loading_attr_threshold(ctx: &Ctx) -> i64 {
    if let Some(t) = ctx.st::<LoadingOptimizationState>().borrow().omit_threshold {
        return t;
    }
    let t = rf_core::php::value_intval(&rf_core::hooks::apply_filters(ctx, "wp_omit_loading_attr_threshold", Value::from(3), &[]));
    ctx.st::<LoadingOptimizationState>().borrow_mut().omit_threshold = Some(t);
    t
}

/// `wp_high_priority_element_flag( $value )`.
pub fn wp_high_priority_element_flag(ctx: &Ctx, value: Option<bool>) -> bool {
    let st = ctx.st::<LoadingOptimizationState>();
    let mut st = st.borrow_mut();
    if let Some(v) = value {
        st.high_priority_element = v;
    }
    st.high_priority_element
}

/// `wp_lazy_loading_enabled( $tag_name, $context )`.
pub fn wp_lazy_loading_enabled(ctx: &Ctx, tag_name: &str, context: &str) -> bool {
    let default = tag_name == "img" || tag_name == "iframe";
    rf_core::php::truthy(&rf_core::hooks::apply_filters(ctx, "wp_lazy_loading_enabled", Value::Bool(default), &[Value::from(tag_name), Value::from(context)]))
}

fn attr_num(attr: &Map<String, Value>, k: &str) -> f64 {
    match attr.get(k) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(v) => rf_core::php::value_intval(v) as f64,
        None => 0.0,
    }
}

fn min_priority_img_pixels(ctx: &Ctx) -> f64 {
    let v = rf_core::hooks::apply_filters(ctx, "wp_min_priority_img_pixels", Value::from(50000), &[]);
    v.as_f64().unwrap_or_else(|| rf_core::php::value_intval(&v) as f64)
}

/// `wp_maybe_add_fetchpriority_high_attr( $loading_attrs, $tag_name, $attr )`.
pub fn wp_maybe_add_fetchpriority_high_attr(ctx: &Ctx, mut loading_attrs: Map<String, Value>, tag_name: &str, attr: &Map<String, Value>) -> Map<String, Value> {
    // For now, adding `fetchpriority="high"` is only supported for images.
    if tag_name != "img" {
        return loading_attrs;
    }
    let existing = attr.get("fetchpriority").filter(|v| !v.is_null());
    if let Some(e) = existing
        && e != "auto"
    {
        if e == "high" {
            loading_attrs.insert("fetchpriority".into(), Value::from("high"));
            wp_high_priority_element_flag(ctx, Some(false));
        }
        return loading_attrs;
    }
    // Lazy-loading and `fetchpriority="high"` are mutually exclusive.
    if loading_attrs.get("loading").is_some_and(|v| v == "lazy") {
        return loading_attrs;
    }
    if !wp_high_priority_element_flag(ctx, None) {
        return loading_attrs;
    }
    if min_priority_img_pixels(ctx) <= attr_num(attr, "width") * attr_num(attr, "height") {
        if existing.is_none_or(|e| e != "auto") {
            loading_attrs.insert("fetchpriority".into(), Value::from("high"));
        }
        wp_high_priority_element_flag(ctx, Some(false));
    }
    loading_attrs
}

/// `wp_get_loading_optimization_attributes( $tag_name, $attr, $context )`: the installed
/// [`ThemeSlots::loading_attributes`] implementation, else a port of media.php's function
/// (main-query facts come from [`query_facts`]).
pub fn wp_get_loading_optimization_attributes(ctx: &Ctx, tag_name: &str, attr: &Map<String, Value>, context: &str) -> Map<String, Value> {
    if let Some(f) = ctx.reg::<ThemeSlots>().and_then(|s| s.loading_attributes.clone()) {
        return f(ctx, tag_name, attr, context);
    }
    use rf_core::hooks::{apply_filters, doing_filter};
    let args = |a: &Map<String, Value>| [Value::from(tag_name), Value::Object(a.clone()), Value::from(context)];
    let pre = apply_filters(ctx, "pre_wp_get_loading_optimization_attributes", Value::Bool(false), &args(attr));
    if let Value::Object(m) = pre {
        return m;
    }
    if let Value::Array(a) = &pre
        && a.is_empty()
    {
        return Map::new();
    }
    let finish = |la: Map<String, Value>| -> Map<String, Value> {
        match apply_filters(ctx, "wp_get_loading_optimization_attributes", Value::Object(la), &args(attr)) {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    };
    let mut loading_attrs = Map::new();
    // Skip lazy-loading for the overall block template, as it is handled more granularly.
    if context == "template" {
        return finish(loading_attrs);
    }
    // For now this function only supports images and iframes.
    if tag_name != "img" && tag_name != "iframe" {
        return finish(loading_attrs);
    }
    // Skip programmatically created images within content blobs as they need to be handled
    // together with the other images within the post content or widget content.
    if (context != "the_content" && doing_filter(ctx, Some("the_content")))
        || (context != "widget_text_content" && doing_filter(ctx, Some("widget_text_content")))
        || (context != "widget_block_content" && doing_filter(ctx, Some("widget_block_content")))
    {
        return finish(loading_attrs);
    }
    // Add `decoding` with a value of "async" for every image unless it has a conflicting
    // `decoding` attribute already present.
    if tag_name == "img" {
        let d = attr.get("decoding").filter(|v| !v.is_null()).cloned().unwrap_or(Value::from("async"));
        loading_attrs.insert("decoding".into(), d);
    }
    // For any resources, width and height must be provided, to avoid layout shifts.
    if attr.get("width").is_none_or(Value::is_null) || attr.get("height").is_none_or(Value::is_null) {
        return finish(loading_attrs);
    }
    let mut maybe_in_viewport: Option<bool> = None;
    let mut increase_count = false;
    let mut maybe_increase_count = false;
    // Logic to handle a `loading` attribute that is already provided.
    if let Some(l) = attr.get("loading").filter(|v| !v.is_null()) {
        maybe_in_viewport = Some(l != "lazy");
    }
    // Logic to handle a `fetchpriority` attribute that is already provided.
    let existing = attr.get("fetchpriority").filter(|v| !v.is_null()).map(rf_core::php::to_php_string);
    let is_low = existing.as_deref() == Some("low");
    match existing.as_deref() {
        Some("high") => {
            if maybe_in_viewport == Some(false) {
                crate::util::doing_it_wrong(
                    ctx,
                    "wp_get_loading_optimization_attributes",
                    &rf_l10n::__(ctx, "An image should not be lazy-loaded and marked as high priority at the same time.", "default"),
                    "6.3.0",
                );
                // Set `fetchpriority` here for backward-compatibility as we should not
                // override what a developer decided, even though it seems incorrect.
                loading_attrs.insert("fetchpriority".into(), Value::from("high"));
            } else {
                maybe_in_viewport = Some(true);
            }
        }
        Some("low") => {
            maybe_in_viewport = Some(false);
            loading_attrs.insert("fetchpriority".into(), Value::from("low"));
        }
        Some("auto") => {
            loading_attrs.insert("fetchpriority".into(), Value::from("auto"));
        }
        _ => {}
    }
    if maybe_in_viewport.is_none() {
        let mut contexts = Map::new();
        contexts.insert(format!("template_part_{}", crate::block_templates::WP_TEMPLATE_PART_AREA_HEADER), Value::Bool(true));
        contexts.insert("get_header_image_tag".into(), Value::Bool(true));
        let contexts = apply_filters(ctx, "wp_loading_optimization_force_header_contexts", Value::Object(contexts), &[]);
        let q = query_facts(ctx);
        if contexts.get(context).is_some_and(|v| !v.is_null()) {
            maybe_in_viewport = Some(true);
            maybe_increase_count = true;
        } else if !ctx.is_admin() && q.in_the_loop && q.is_main_query {
            // Get the content media count, since this is a main query content element.
            let count = wp_increase_content_media_count(ctx, 0);
            increase_count = true;
            // If the count so far is below the threshold, `loading` attribute is omitted.
            maybe_in_viewport = Some(count < wp_omit_loading_attr_threshold(ctx));
        } else if q.before_loop
            && q.is_main_query
            && rf_core::hooks::did_action(ctx, "get_header") > 0
            && rf_core::hooks::did_action(ctx, "get_footer") == 0
        {
            // Only apply for main query but before the loop, and only for elements in the
            // header (rendered after `get_header`).
            maybe_in_viewport = Some(true);
            maybe_increase_count = true;
        }
    }
    // If the element is in the viewport (`true`), potentially add `fetchpriority` with a
    // value of "high". Otherwise, i.e. if the element is not in the viewport (`false`) or
    // it is unknown (`null`), add `loading` with a value of "lazy".
    if maybe_in_viewport == Some(true) {
        loading_attrs = wp_maybe_add_fetchpriority_high_attr(ctx, loading_attrs, tag_name, attr);
    } else if !is_low && wp_lazy_loading_enabled(ctx, tag_name, context) {
        // Only add `loading="lazy"` if the feature is enabled.
        loading_attrs.insert("loading".into(), Value::from("lazy"));
    }
    // If flagged to increase the content media count, do so.
    if existing.as_deref() != Some("auto")
        && (increase_count || (maybe_increase_count && min_priority_img_pixels(ctx) <= attr_num(attr, "width") * attr_num(attr, "height")))
    {
        wp_increase_content_media_count(ctx, 1);
    }
    finish(loading_attrs)
}
