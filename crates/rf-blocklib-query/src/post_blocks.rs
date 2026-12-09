//! The single-post blocks: `core/post-title`, `core/post-content`, `core/post-date`,
//! `core/post-excerpt`, `core/post-terms` (+ its variations), `core/post-author`,
//! `core/post-author-name`, `core/post-author-biography`, `core/post-navigation-link`,
//! `core/post-time-to-read` and `core/read-more` (wp-includes/blocks/*.php).

use crate::post_template::closure_id;
use crate::util::{
    attr, bctx, ctx_post_id, esc_attr, esc_html, esc_url, get_post, int, kses_post, nonempty, permalink, post_author_of, query_var_author, s, t, tn, tx,
    wrapper_with_class,
};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_blocks::Block;
use rf_core::hooks::{add_filter, apply_filters, remove_filter};
use rf_core::php::{to_php_string, truthy};
use rf_core::util::sprintf;
use rf_core::{Ctx, Map, Value, json};
use std::collections::HashSet;

/// `has-text-align-*` / `has-link-color` classes most post blocks add.
fn align_and_link_classes(attributes: &Value) -> Vec<String> {
    let mut classes = Vec::new();
    if let Some(a) = attr(attributes, &["textAlign"]) {
        classes.push(format!("has-text-align-{}", to_php_string(a)));
    }
    if crate::util::has_link_color(attributes) {
        classes.push("has-link-color".to_string());
    }
    classes
}

// ---------------------------------------------------------------------------------------
// core/post-title
// ---------------------------------------------------------------------------------------

/// `render_block_core_post_title( $attributes, $content, $block )`.
pub fn render_block_core_post_title(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let Some(post_id) = bctx(block, &["postId"]) else { return String::new() };
    let mut title = rf_query::post_template::get_the_title(ctx, None);
    if !truthy(&Value::String(title.clone())) {
        return String::new();
    }
    let mut tag_name = "h2".to_string();
    if let Some(level) = attr(attributes, &["level"]) {
        tag_name = if level.as_i64() == Some(0) && level.is_i64() { "p".into() } else { format!("h{}", int(Some(level))) };
    }
    if attr(attributes, &["isLink"]).is_some_and(truthy) {
        let rel = match attr(attributes, &["rel"]).filter(|v| truthy(v)) {
            Some(r) => format!("rel=\"{}\"", esc_attr(ctx, &to_php_string(r))),
            None => String::new(),
        };
        title = format!(
            "<a href=\"{}\" target=\"{}\" {rel}>{title}</a>",
            esc_url(ctx, &permalink(ctx, rf_core::php::absint(post_id))),
            esc_attr(ctx, &s(attr(attributes, &["linkTarget"])))
        );
    }
    let classes = align_and_link_classes(attributes);
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    format!("<{tag_name} {wrapper_attributes}>{title}</{tag_name}>")
}

// ---------------------------------------------------------------------------------------
// core/post-content
// ---------------------------------------------------------------------------------------

/// `static $seen_ids` of `render_block_core_post_content()`.
#[derive(Default)]
struct PostContentSeen(HashSet<String>);

/// `WP_DEBUG && WP_DEBUG_DISPLAY`.
fn debug_display(ctx: &Ctx) -> bool {
    ctx.constant_bool("WP_DEBUG", false) && ctx.constant_bool("WP_DEBUG_DISPLAY", true)
}

/// `render_block_core_post_content( $attributes, $content, $block )`.
pub fn render_block_core_post_content(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let Some(post_id) = bctx(block, &["postId"]) else { return String::new() };
    let key = to_php_string(post_id);
    if ctx.st::<PostContentSeen>().borrow().0.contains(&key) {
        // WP_DEBUG_DISPLAY must only be honored when WP_DEBUG.
        return if debug_display(ctx) { t(ctx, "[block rendering halted]") } else { String::new() };
    }
    ctx.st::<PostContentSeen>().borrow_mut().0.insert(key.clone());

    // When inside the main loop, we want to use queried object so that `the_preview` for
    // the current post can apply. We force this behavior by omitting the third argument
    // (post ID) from the `get_the_content`.
    let mut content = rf_query::post_template::get_the_content(ctx, None, false, None);
    // Check for nextpage to display page links for paginated posts.
    let global_content = rf_query::global_post(ctx).map(|p| p.post_content).unwrap_or_default();
    if rf_blocks::has_block("core/nextpage", &global_content) {
        content.push_str(&rf_query::post_template::wp_link_pages(ctx, &json!({"echo": 0})));
    }
    let content = to_php_string(&apply_filters(ctx, "the_content", Value::String(content.replace("]]>", "]]&gt;")), &[]));
    ctx.st::<PostContentSeen>().borrow_mut().0.remove(&key);

    if !truthy(&Value::String(content.clone())) {
        return String::new();
    }
    let mut tag_name = "div".to_string();
    if let Some(Value::String(tn)) = attr(attributes, &["tagName"]) {
        let normalized = tn.to_lowercase();
        if ["div", "main", "section", "article"].contains(&normalized.as_str()) {
            tag_name = normalized;
        }
    }
    let wrapper_attributes = wrapper_with_class(ctx, "entry-content");
    format!("<{tag_name} {wrapper_attributes}>{content}</{tag_name}>")
}

// ---------------------------------------------------------------------------------------
// core/post-date
// ---------------------------------------------------------------------------------------

/// `render_block_core_post_date( $attributes, $content, $block )`.
pub fn render_block_core_post_date(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let mut attributes = crate::util::amap(attributes).clone();
    let mut classes: Vec<String> = Vec::new();
    let mut source_field: Option<&str> = None;
    let bound = crate::util::get_in(&attributes, &["metadata", "bindings", "datetime", "source"]).is_some()
        && crate::util::get_in(&attributes, &["metadata", "bindings", "datetime", "args"]).is_some();
    if crate::util::get_in(&attributes, &["datetime"]).is_none() && !bound {
        // This is the legacy version of the block that didn't have the `datetime`
        // attribute: emulate a block binding to the post's date / modified date.
        let field = if crate::util::get_in(&attributes, &["displayType"]).map(to_php_string).as_deref() == Some("modified") { "modified" } else { "date" };
        source_field = Some(field);
        let mut source_args = Map::new();
        source_args.insert("field".into(), json!(field));
        let v = rf_blocks::get_block_bindings_source(ctx, "core/post-data").and_then(|src| src.get_value(ctx, &source_args, block, "datetime"));
        attributes.insert("datetime".into(), v.unwrap_or(Value::Null));
    }
    if source_field == Some("modified") {
        classes.push("wp-block-post-date__modified-date".into());
    }
    let datetime = attributes.get("datetime").cloned().unwrap_or(Value::Null);
    if !truthy(&datetime) {
        // Respect an empty value set by Block Bindings.
        return String::new();
    }
    let unformatted_date = to_php_string(&datetime);
    let post_timestamp = rf_l10n::timelib::strtotime(&unformatted_date, ctx.time());
    let format_attr = attributes.get("format").filter(|v| !v.is_null());
    let formatted_date = if format_attr.map(to_php_string).as_deref() == Some("human-diff") {
        let ts = post_timestamp.unwrap_or(0);
        let diff = rf_l10n::number::human_time_diff(ctx, ts, None);
        if ts > ctx.time() { sprintf(&t(ctx, "%s from now"), &[&diff]) } else { sprintf(&t(ctx, "%s ago"), &[&diff]) }
    } else {
        let format = match format_attr.filter(|v| truthy(v)) {
            Some(f) => to_php_string(f),
            None => rf_core::options::get_option_str(ctx, "date_format"),
        };
        match post_timestamp {
            Some(ts) => rf_l10n::date::wp_date(ctx, &format, Some(ts), None),
            // `wp_date( $format, false )` → false → ''.
            None => String::new(),
        }
    };
    let attrs_v = Value::Object(attributes.clone());
    classes.extend(align_and_link_classes(&attrs_v));
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    let mut time_tag = format!("<time datetime=\"{}\">{}</time>", esc_attr(ctx, &unformatted_date), esc_html(ctx, &formatted_date));
    if attributes.get("isLink").is_some_and(truthy)
        && let Some(post_id) = bctx(block, &["postId"])
    {
        time_tag = format!("<a href=\"{}\">{time_tag}</a>", esc_url(ctx, &permalink(ctx, rf_core::php::absint(post_id))));
    }
    format!("<div {wrapper_attributes}>{time_tag}</div>")
}

// ---------------------------------------------------------------------------------------
// core/post-excerpt
// ---------------------------------------------------------------------------------------

/// Hook id of `block_core_post_excerpt_excerpt_length`.
pub const EXCERPT_LENGTH_ID: &str = "block_core_post_excerpt_excerpt_length";

/// `block_core_post_excerpt_excerpt_length()` — the excerpt length used for the excerpt
/// block (101: the maximum the editor allows, plus one so `wp_trim_words()` can append
/// the ellipsis).
pub fn block_core_post_excerpt_excerpt_length() -> i64 {
    101
}

/// `render_block_core_post_excerpt( $attributes, $content, $block )`.
pub fn render_block_core_post_excerpt(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let Some(post_id) = ctx_post_id(block) else { return String::new() };
    let more_text = match attr(attributes, &["moreText"]).filter(|v| truthy(v)) {
        Some(m) => format!(
            "<a class=\"wp-block-post-excerpt__more-link\" href=\"{}\">{}</a>",
            esc_url(ctx, &permalink(ctx, post_id)),
            kses_post(ctx, &to_php_string(m))
        ),
        None => String::new(),
    };
    let more_id = closure_id(ctx, "render_block_core_post_excerpt::filter_excerpt_more");
    let has_more = !more_text.is_empty();
    add_filter(ctx, "excerpt_more", &more_id, 10, move |_, more, _| if has_more { json!("") } else { more });

    // The excerpt length setting needs to be applied to both the trimmed excerpt content
    // and the full post content, with the higher limit used in the length filter.
    let excerpt_length = attr(attributes, &["excerptLength"]).cloned();
    add_filter(ctx, "excerpt_length", EXCERPT_LENGTH_ID, i32::MAX, |_, _, _| json!(block_core_post_excerpt_excerpt_length()));
    let post = get_post(ctx, post_id);
    let mut excerpt = match &post {
        Some(p) => rf_query::post_template::get_the_excerpt(ctx, Some(p)),
        None => String::new(),
    };
    remove_filter(ctx, "excerpt_length", EXCERPT_LENGTH_ID, Some(i32::MAX));
    if let Some(len) = excerpt_length {
        excerpt = rf_formatting::text::wp_trim_words(ctx, &excerpt, int(Some(&len)), None);
    }

    let classes = align_and_link_classes(attributes);
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    let mut content = format!("<p class=\"wp-block-post-excerpt__excerpt\">{excerpt}");
    let show_more_on_new_line = attr(attributes, &["showMoreOnNewLine"]).is_none_or(truthy);
    if show_more_on_new_line && !more_text.is_empty() {
        content.push_str(&format!("</p><p class=\"wp-block-post-excerpt__more-text\">{more_text}</p>"));
    } else {
        content.push_str(&format!(" {more_text}</p>"));
    }
    remove_filter(ctx, "excerpt_more", &more_id, Some(10));
    format!("<div {wrapper_attributes}>{content}</div>")
}

// ---------------------------------------------------------------------------------------
// core/post-terms
// ---------------------------------------------------------------------------------------

/// `render_block_core_post_terms( $attributes, $content, $block )`.
pub fn render_block_core_post_terms(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let (Some(post_id), Some(term)) = (bctx(block, &["postId"]), attr(attributes, &["term"])) else { return String::new() };
    let term = to_php_string(term);
    if !rf_models::taxonomies::is_taxonomy_viewable(ctx, &term) {
        return String::new();
    }
    let mut classes = vec![format!("taxonomy-{term}")];
    classes.extend(align_and_link_classes(attributes));
    let separator = match attr(attributes, &["separator"]).filter(|v| truthy(v)) {
        Some(sep) => to_php_string(sep),
        None => " ".to_string(),
    };
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    let mut prefix = format!("<div {wrapper_attributes}>");
    if let Some(p) = attr(attributes, &["prefix"]).filter(|v| truthy(v)) {
        prefix.push_str(&format!("<span class=\"wp-block-post-terms__prefix\">{}</span>", to_php_string(p)));
    }
    let mut suffix = "</div>".to_string();
    if let Some(sx) = attr(attributes, &["suffix"]).filter(|v| truthy(v)) {
        suffix = format!("<span class=\"wp-block-post-terms__suffix\">{}</span>{suffix}", to_php_string(sx));
    }
    let post_terms = rf_query::category_template::get_the_term_list(
        ctx,
        rf_core::php::absint(post_id),
        &term,
        &kses_post(ctx, &prefix),
        &format!("<span class=\"wp-block-post-terms__separator\">{}</span>", esc_html(ctx, &separator)),
        &kses_post(ctx, &suffix),
    );
    match post_terms {
        Some(p) if !p.is_empty() && p != "0" => p,
        _ => String::new(),
    }
}

/// `block_core_post_terms_build_variations()`.
pub fn block_core_post_terms_build_variations(ctx: &Ctx) -> Vec<Value> {
    let names = rf_models::taxonomies::get_taxonomies(ctx, &json!({"publicly_queryable": true, "show_in_rest": true}), "and");
    let mut built_ins = Vec::new();
    let mut custom_variations = Vec::new();
    for name in names {
        let Some(taxonomy) = rf_models::taxonomies::get_taxonomy(ctx, &name) else { continue };
        let mut variation = Map::new();
        variation.insert("name".into(), json!(taxonomy.name));
        variation.insert("title".into(), json!(taxonomy.label));
        variation.insert(
            "description".into(),
            json!(sprintf(&t(ctx, "Display a list of assigned terms from the taxonomy: %s"), &[&taxonomy.label])),
        );
        variation.insert("attributes".into(), json!({"term": taxonomy.name}));
        variation.insert("isActive".into(), json!(["term"]));
        variation.insert("scope".into(), json!(["inserter", "transform"]));
        // Set the category variation as the default one.
        if taxonomy.name == "category" {
            variation.insert("isDefault".into(), json!(true));
        }
        if taxonomy.builtin {
            built_ins.push(Value::Object(variation));
        } else {
            custom_variations.push(Value::Object(variation));
        }
    }
    built_ins.extend(custom_variations);
    built_ins
}

// ---------------------------------------------------------------------------------------
// core/post-author, core/post-author-name, core/post-author-biography
// ---------------------------------------------------------------------------------------

/// The author id of the post in context, or the `author` query var (as PHP prints it).
fn author_id_for(ctx: &Ctx, block: &Block) -> String {
    match bctx(block, &["postId"]) {
        Some(pid) => post_author_of(ctx, pid),
        None => query_var_author(ctx),
    }
}

/// PHP `empty()` of a string value.
fn empty_str(s: &str) -> bool {
    s.is_empty() || s == "0"
}

fn author_post_type_unsupported(ctx: &Ctx, block: &Block) -> bool {
    match bctx(block, &["postType"]) {
        Some(pt) => !rf_models::post_types::post_type_supports(ctx, &to_php_string(pt), "author"),
        None => false,
    }
}

fn uid(author_id: &str) -> u64 {
    rf_core::php::intval(author_id).max(0) as u64
}

/// `get_author_posts_url( $author_id )`.
fn author_posts_url(ctx: &Ctx, author_id: &str) -> String {
    rf_query::links::get_author_posts_url(ctx, uid(author_id), "")
}

/// `render_block_core_post_author( $attributes, $content, $block )`.
pub fn render_block_core_post_author(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let author_id = author_id_for(ctx, block);
    if empty_str(&author_id) {
        return String::new();
    }
    if author_post_type_unsupported(ctx, block) {
        return String::new();
    }
    let avatar = match attr(attributes, &["avatarSize"]).filter(|v| truthy(v)) {
        Some(size) => rf_rewrite::avatar::get_avatar(ctx, &rf_rewrite::avatar::AvatarSubject::Id(uid(&author_id)), int(Some(size)), "", "", &Value::Null)
            .unwrap_or_default(),
        None => String::new(),
    };
    let link = author_posts_url(ctx, &author_id);
    let mut author_name = rf_query::author_template::get_the_author_meta(ctx, "display_name", uid(&author_id));
    if attr(attributes, &["isLink"]).is_some_and(truthy) && attr(attributes, &["linkTarget"]).is_some_and(truthy) {
        author_name = format!(
            "<a href=\"{}\" target=\"{}\">{author_name}</a>",
            esc_url(ctx, &link),
            esc_attr(ctx, &s(attr(attributes, &["linkTarget"])))
        );
    }
    let byline = attr(attributes, &["byline"]).filter(|v| truthy(v)).map(to_php_string);
    let mut classes = Vec::new();
    if let Some(j) = attr(attributes, &["itemsJustification"]) {
        classes.push(format!("items-justified-{}", to_php_string(j)));
    }
    classes.extend(align_and_link_classes(attributes));
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    let mut out = format!("<div {wrapper_attributes}>");
    if attr(attributes, &["showAvatar"]).is_some_and(truthy) {
        out.push_str(&format!("<div class=\"wp-block-post-author__avatar\">{avatar}</div>"));
    }
    out.push_str("<div class=\"wp-block-post-author__content\">");
    if let Some(b) = byline {
        out.push_str(&format!("<p class=\"wp-block-post-author__byline\">{}</p>", kses_post(ctx, &b)));
    }
    out.push_str(&format!("<p class=\"wp-block-post-author__name\">{author_name}</p>"));
    if attr(attributes, &["showBio"]).is_some_and(truthy) {
        out.push_str(&format!(
            "<p class=\"wp-block-post-author__bio\">{}</p>",
            rf_query::author_template::get_the_author_meta(ctx, "user_description", uid(&author_id))
        ));
    }
    out.push_str("</div></div>");
    out
}

/// `render_block_core_post_author_name( $attributes, $content, $block )`.
pub fn render_block_core_post_author_name(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let author_id = author_id_for(ctx, block);
    if empty_str(&author_id) {
        return String::new();
    }
    if author_post_type_unsupported(ctx, block) {
        return String::new();
    }
    let mut author_name = rf_query::author_template::get_the_author_meta(ctx, "display_name", uid(&author_id));
    if attr(attributes, &["isLink"]).is_some_and(truthy) {
        author_name = format!(
            "<a href=\"{}\" target=\"{}\" class=\"wp-block-post-author-name__link\">{author_name}</a>",
            esc_url(ctx, &author_posts_url(ctx, &author_id)),
            esc_attr(ctx, &s(attr(attributes, &["linkTarget"])))
        );
    }
    let classes = align_and_link_classes(attributes);
    let wrapper_attributes = wrapper_with_class(ctx, &classes.join(" "));
    format!("<div {wrapper_attributes}>{author_name}</div>")
}

/// `render_block_core_post_author_biography( $attributes, $content, $block )`.
pub fn render_block_core_post_author_biography(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let author_id = author_id_for(ctx, block);
    if empty_str(&author_id) {
        return String::new();
    }
    let author_biography = rf_query::author_template::get_the_author_meta(ctx, "description", uid(&author_id));
    if empty_str(&author_biography) {
        return String::new();
    }
    let align_class_name = match attr(attributes, &["textAlign"]).filter(|v| truthy(v)) {
        Some(a) => format!("has-text-align-{}", to_php_string(a)),
        None => String::new(),
    };
    let wrapper_attributes = wrapper_with_class(ctx, &align_class_name);
    format!("<div {wrapper_attributes}>{author_biography}</div>")
}

// ---------------------------------------------------------------------------------------
// core/post-navigation-link
// ---------------------------------------------------------------------------------------

/// `render_block_core_post_navigation_link( $attributes, $content )`.
pub fn render_block_core_post_navigation_link(ctx: &Ctx, attributes: &Value, _content: &str, _block: &Block) -> String {
    if !rf_query::conditionals::is_singular(ctx, &Value::String(String::new())) {
        return String::new();
    }
    // Get the navigation type to show the proper link. Available options are `next|previous`.
    let navigation_type = attr(attributes, &["type"]).map(to_php_string).unwrap_or_else(|| "next".into());
    if attr(attributes, &["type"]).is_some_and(|v| !v.is_string()) || (navigation_type != "next" && navigation_type != "previous") {
        return String::new();
    }
    let mut classes = format!("post-navigation-link-{navigation_type}");
    if let Some(a) = attr(attributes, &["textAlign"]) {
        classes.push_str(&format!(" has-text-align-{}", to_php_string(a)));
    }
    let wrapper_attributes = wrapper_with_class(ctx, &classes);
    // Set default values.
    let mut format = "%link".to_string();
    let mut link =
        if navigation_type == "next" { tx(ctx, "Next", "label for next post link") } else { tx(ctx, "Previous", "label for previous post link") };
    let mut label = String::new();

    // If a custom label is provided, make this a link.
    if let Some(l) = attr(attributes, &["label"]).filter(|v| truthy(v)) {
        label = to_php_string(l);
        link = kses_post(ctx, &label);
    }

    // If we want to also show the page title, make the page title a link and prepend the label.
    if attr(attributes, &["showTitle"]).is_some_and(truthy) {
        // If the label link option is not enabled but there is a custom label, display the
        // custom label as text before the linked title.
        let link_label = attr(attributes, &["linkLabel"]);
        if !link_label.is_some_and(truthy) {
            if !label.is_empty() {
                format = format!("<span class=\"post-navigation-link__label\">{}</span> %link", kses_post(ctx, &label));
            }
            link = "%title".to_string();
        } else {
            // If the label link option is enabled and there is a custom label, display it
            // before the title.
            if !label.is_empty() {
                link = format!(
                    "<span class=\"post-navigation-link__label\">{}</span> <span class=\"post-navigation-link__title\">%title</span>",
                    kses_post(ctx, &label)
                );
            } else {
                // If the label link option is enabled and there is no custom label, add a
                // colon for screen readers.
                let l = if navigation_type == "next" {
                    tx(ctx, "Next:", "label before the title of the next post")
                } else {
                    tx(ctx, "Previous:", "label before the title of the previous post")
                };
                link = format!(
                    "<span class=\"post-navigation-link__label\">{}</span> <span class=\"post-navigation-link__title\">{}</span>",
                    kses_post(ctx, &l),
                    "%title"
                );
            }
        }
    }

    // Display arrows.
    if let Some(arrow_attr) = attr(attributes, &["arrow"]).map(to_php_string)
        && arrow_attr != "none"
    {
        let arrow = match (arrow_attr.as_str(), navigation_type.as_str()) {
            ("arrow", "next") => Some("→"),
            ("arrow", _) => Some("←"),
            ("chevron", "next") => Some("»"),
            ("chevron", _) => Some("«"),
            _ => None,
        };
        if let Some(arrow) = arrow {
            format = if navigation_type == "next" {
                format!("%link<span class=\"wp-block-post-navigation-link__arrow-next is-arrow-{arrow_attr}\" aria-hidden=\"true\">{arrow}</span>")
            } else {
                format!("<span class=\"wp-block-post-navigation-link__arrow-previous is-arrow-{arrow_attr}\" aria-hidden=\"true\">{arrow}</span>%link")
            };
        }
    }

    // The dynamic portion of the function name, `$navigation_type`, refers to the type of
    // adjacency, 'next' or 'previous'.
    let excluded = Value::String(String::new());
    let content = match attr(attributes, &["taxonomy"]).filter(|v| truthy(v)) {
        Some(tax) => {
            let tax = to_php_string(tax);
            if navigation_type == "next" {
                rf_rewrite::nav::get_next_post_link(ctx, &format, &link, true, &excluded, &tax)
            } else {
                rf_rewrite::nav::get_previous_post_link(ctx, &format, &link, true, &excluded, &tax)
            }
        }
        None => {
            if navigation_type == "next" {
                rf_rewrite::nav::get_next_post_link(ctx, &format, &link, false, &excluded, "category")
            } else {
                rf_rewrite::nav::get_previous_post_link(ctx, &format, &link, false, &excluded, "category")
            }
        }
    };
    format!("<div {wrapper_attributes}>{content}</div>")
}

// ---------------------------------------------------------------------------------------
// core/post-time-to-read
// ---------------------------------------------------------------------------------------

// PCRE `\s` / `\S` without UCP: ASCII whitespace only (space, \t, \n, \v, \f, \r).
// Case-insensitive matches use ASCII case folding (`(?i-u)`), like PCRE without UCP.
static HTML_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"</?(?i-u:[a-z])[^>]*?>").unwrap());
static HTML_COMMENT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
static SPACE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i-u)&nbsp;|&#160;").unwrap());
static ENTITY_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"&[^\t\n\x0B\x0C\r ]+?;").unwrap());
static CONNECTOR_RE: Lazy<Regex> = Lazy::new(|| Regex::new("--|\u{2014}").unwrap());
static REMOVE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"[\x{0021}-\x{0040}\x{005B}-\x{0060}\x{007B}-\x{007E}\x{0080}-\x{00BF}\x{00D7}\x{00F7}\x{2000}-\x{2BFF}\x{2E00}-\x{2E7F}]").unwrap()
});
static ASTRAL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\x{010000}-\x{10FFFF}]").unwrap());
static WORDS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\t\n\x0B\x0C\r ][\t\n\x0B\x0C\r ]+").unwrap());
static CHARS_EXCL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\t\n\x0B\x0C\r ]").unwrap());
static CHARS_INCL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\x0C\n\r\t\x0B\x{00AD}\x{2028}\x{2029}]").unwrap());

/// `block_core_post_time_to_read_word_count( $text, $type )`.
pub fn block_core_post_time_to_read_word_count(text: &str, type_: &str) -> i64 {
    if crate::util::php_trim(text).is_empty() {
        return 0;
    }
    // Sanitize type to one of three possibilities: 'words', 'characters_excluding_spaces'
    // or 'characters_including_spaces'.
    let type_ = if type_ != "characters_excluding_spaces" && type_ != "characters_including_spaces" { "words" } else { type_ };
    let mut text = format!("{text}\n");
    // Replace all HTML with a new-line.
    text = HTML_RE.replace_all(&text, "\n").into_owned();
    // Remove all HTML comments.
    text = HTML_COMMENT_RE.replace_all(&text, "").into_owned();
    // Normalize non-breaking space to a normal space.
    text = SPACE_RE.replace_all(&text, " ").into_owned();
    if type_ == "words" {
        text = ENTITY_RE.replace_all(&text, "").into_owned();
        text = CONNECTOR_RE.replace_all(&text, " ").into_owned();
        text = REMOVE_RE.replace_all(&text, "").into_owned();
    } else {
        text = ENTITY_RE.replace_all(&text, "a").into_owned();
        text = ASTRAL_RE.replace_all(&text, "a").into_owned();
    }
    let re: &Regex = match type_ {
        "characters_excluding_spaces" => &CHARS_EXCL_RE,
        "characters_including_spaces" => &CHARS_INCL_RE,
        _ => &WORDS_RE,
    };
    re.find_iter(&text).count() as i64
}

/// PHP `round()` (half away from zero) to an integer.
fn php_round(f: f64) -> i64 {
    f.round() as i64
}

/// `render_block_core_post_time_to_read( $attributes, $content, $block )`.
pub fn render_block_core_post_time_to_read(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    if bctx(block, &["postId"]).is_none() {
        return String::new();
    }
    let content = rf_query::post_template::get_the_content(ctx, None, false, None);
    let average_reading_rate = attr(attributes, &["averageReadingSpeed"]).map(|v| rf_core::php::floatval(&to_php_string(v))).unwrap_or(189.0);
    let display_mode = attr(attributes, &["displayMode"]).map(to_php_string).unwrap_or_else(|| "time".into());
    let word_count_type = rf_l10n::l10n::wp_get_word_count_type(ctx);
    let total_words = block_core_post_time_to_read_word_count(&content, &word_count_type);

    let mut parts: Vec<String> = Vec::new();
    // Add "time to read" part, if enabled.
    if display_mode == "time" {
        let time_string = if nonempty(attr(attributes, &["displayAsRange"])) {
            // Calculate faster reading rate with 20% speed = lower minutes, and slower
            // reading rate with 20% speed = higher minutes.
            let min_minutes = php_round(total_words as f64 / average_reading_rate * 0.8).max(1);
            let mut max_minutes = php_round(total_words as f64 / average_reading_rate * 1.2).max(1);
            if min_minutes == max_minutes {
                max_minutes = min_minutes + 1;
            }
            sprintf(&tx(ctx, "%1$s–%2$s minutes", "Range of minutes to read"), &[&min_minutes.to_string(), &max_minutes.to_string()])
        } else {
            let minutes_to_read = php_round(total_words as f64 / average_reading_rate).max(1);
            sprintf(&tn(ctx, "%s minute", "%s minutes", minutes_to_read), &[&minutes_to_read.to_string()])
        };
        parts.push(time_string);
    }
    // Add "word count" part, if enabled.
    if display_mode == "words" {
        let n = rf_l10n::number::number_format_i18n(ctx, total_words as f64, 0);
        let word_count_string = if word_count_type == "words" {
            sprintf(&tn(ctx, "%s word", "%s words", total_words), &[&n])
        } else {
            sprintf(&tn(ctx, "%s character", "%s characters", total_words), &[&n])
        };
        parts.push(word_count_string);
    }
    let display_string = parts.join("<br>");
    let align_class_name = match attr(attributes, &["textAlign"]).filter(|v| truthy(v)) {
        Some(a) => format!("has-text-align-{}", to_php_string(a)),
        None => String::new(),
    };
    let wrapper_attributes = wrapper_with_class(ctx, &align_class_name);
    format!("<div {wrapper_attributes}>{display_string}</div>")
}

// ---------------------------------------------------------------------------------------
// core/read-more
// ---------------------------------------------------------------------------------------

/// `render_block_core_read_more( $attributes, $content, $block )`.
pub fn render_block_core_read_more(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let Some(pid) = bctx(block, &["postId"]) else { return String::new() };
    let post_id = rf_core::php::absint(pid);
    let post_title = crate::util::title_of(ctx, post_id);
    let post_title = if post_title.is_empty() { sprintf(&t(ctx, "untitled post %s"), &[&to_php_string(pid)]) } else { post_title };
    let screen_reader_text = sprintf(&t(ctx, ": %s"), &[&post_title]);
    let justify_class_name = match attr(attributes, &["justifyContent"]).filter(|v| truthy(v)) {
        Some(j) => format!("is-justified-{}", to_php_string(j)),
        None => String::new(),
    };
    let wrapper_attributes = wrapper_with_class(ctx, &justify_class_name);
    let more_text = match attr(attributes, &["content"]).filter(|v| truthy(v)) {
        Some(c) => kses_post(ctx, &to_php_string(c)),
        None => t(ctx, "Read more"),
    };
    format!(
        "<a {wrapper_attributes} href=\"{}\" target=\"{}\">{more_text}<span class=\"screen-reader-text\">{screen_reader_text}</span></a>",
        esc_url(ctx, &permalink(ctx, post_id)),
        esc_attr(ctx, &s(attr(attributes, &["linkTarget"])))
    )
}
