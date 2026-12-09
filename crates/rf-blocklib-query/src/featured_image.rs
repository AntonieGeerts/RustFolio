//! `core/post-featured-image` (wp-includes/blocks/post-featured-image.php) and
//! `core/avatar` (wp-includes/blocks/avatar.php), which share the border-attribute helper.

use crate::thumbnail::get_the_post_thumbnail;
use crate::util::{attr, bctx, esc_attr, esc_url, permalink, s, t, wrapper};
use rf_blocks::Block;
use rf_core::php::{to_php_string, truthy};
use rf_core::util::sprintf;
use rf_core::{Ctx, Map, Value, json};
use rf_html::TagProcessor;
use rf_themejson::style_engine::{StyleEngineOptions, wp_style_engine_get_styles};

/// `get_block_core_post_featured_image_border_attributes( $attributes )` /
/// `get_block_core_avatar_border_attributes( $attributes )` (identical in PHP):
/// `class` / `style` from the block's border styles.
pub fn border_attributes(ctx: &Ctx, attributes: &Value) -> Map<String, Value> {
    let mut border_styles = Map::new();
    for k in ["radius", "style", "width"] {
        if let Some(v) = attr(attributes, &["style", "border", k]) {
            border_styles.insert(k.into(), v.clone());
        }
    }
    let am = crate::util::amap(attributes);
    let preset_color = am.get("borderColor").map(|c| format!("var:preset|color|{}", to_php_string(c)));
    let custom_color = attr(attributes, &["style", "border", "color"]).cloned().unwrap_or(Value::Null);
    border_styles.insert(
        "color".into(),
        match preset_color.filter(|p| !p.is_empty()) {
            Some(p) => json!(p),
            None => custom_color,
        },
    );
    for side in ["top", "right", "bottom", "left"] {
        let border = attr(attributes, &["style", "border", side]);
        let g = |k: &str| border.and_then(|b| b.get(k)).cloned().unwrap_or(Value::Null);
        border_styles.insert(side.into(), json!({"color": g("color"), "style": g("style"), "width": g("width")}));
    }
    let styles = wp_style_engine_get_styles(ctx, &json!({"border": Value::Object(border_styles)}), &StyleEngineOptions::default());
    let mut out = Map::new();
    if let Some(c) = styles.classnames.filter(|c| !c.is_empty() && c != "0") {
        out.insert("class".into(), json!(c));
    }
    if let Some(c) = styles.css.filter(|c| !c.is_empty() && c != "0") {
        out.insert("style".into(), json!(c));
    }
    out
}

/// `get_block_core_post_featured_image_overlay_element_markup( $attributes )`.
pub fn get_block_core_post_featured_image_overlay_element_markup(ctx: &Ctx, attributes: &Value) -> String {
    let has = |k: &str| attr(attributes, &[k]).is_some_and(truthy);
    let has_dim_background = has("dimRatio");
    let has_gradient = has("gradient");
    let has_custom_gradient = has("customGradient");
    let has_solid_overlay = has("overlayColor");
    let has_custom_overlay = has("customOverlayColor");
    let mut class_names = vec!["wp-block-post-featured-image__overlay".to_string()];
    let mut styles: Vec<String> = Vec::new();
    if !has_dim_background {
        return String::new();
    }
    // Apply border classes and styles.
    let border_attributes = border_attributes(ctx, attributes);
    if let Some(c) = border_attributes.get("class").filter(|v| truthy(v)) {
        class_names.push(to_php_string(c));
    }
    if let Some(st) = border_attributes.get("style").filter(|v| truthy(v)) {
        styles.push(to_php_string(st));
    }
    // Apply overlay and gradient classes.
    class_names.push("has-background-dim".into());
    class_names.push(format!("has-background-dim-{}", s(attr(attributes, &["dimRatio"]))));
    if has_solid_overlay {
        class_names.push(format!("has-{}-background-color", s(attr(attributes, &["overlayColor"]))));
    }
    if has_gradient || has_custom_gradient {
        class_names.push("has-background-gradient".into());
    }
    if has_gradient {
        class_names.push(format!("has-{}-gradient-background", s(attr(attributes, &["gradient"]))));
    }
    // Apply background styles.
    if has_custom_gradient {
        styles.push(format!("background-image: {};", s(attr(attributes, &["customGradient"]))));
    }
    if has_custom_overlay {
        styles.push(format!("background-color: {};", s(attr(attributes, &["customOverlayColor"]))));
    }
    format!(
        "<span class=\"{}\" style=\"{}\" aria-hidden=\"true\"></span>",
        esc_attr(ctx, &class_names.join(" ")),
        esc_attr(ctx, &rf_formatting::kses::safecss_filter_attr(ctx, &styles.join(" ")))
    )
}

/// `safecss_filter_attr()`.
fn safecss(ctx: &Ctx, css: &str) -> String {
    rf_formatting::kses::safecss_filter_attr(ctx, css)
}

/// `render_block_core_post_featured_image( $attributes, $content, $block )`.
pub fn render_block_core_post_featured_image(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let Some(pid) = bctx(block, &["postId"]) else { return String::new() };
    let post_id = rf_core::php::absint(pid);
    let is_link = attr(attributes, &["isLink"]).is_some_and(truthy);
    let size_slug = attr(attributes, &["sizeSlug"]).cloned().unwrap_or(json!("post-thumbnail"));
    let mut attr_m = border_attributes(ctx, attributes);
    let overlay_markup = get_block_core_post_featured_image_overlay_element_markup(ctx, attributes);

    if is_link {
        let title = crate::util::title_of(ctx, post_id);
        let alt = if truthy(&Value::String(title.clone())) {
            crate::util::php_trim(&rf_formatting::phpfn::strip_tags(&title)).to_string()
        } else {
            sprintf(&t(ctx, "Untitled post %d"), &[&to_php_string(pid)])
        };
        attr_m.insert("alt".into(), json!(alt));
    }

    let am = crate::util::amap(attributes);
    let mut extra_styles = String::new();
    let present = |k: &str| am.get(k).is_some_and(|v| !v.is_null() && v.as_str() != Some(""));
    let has_width = present("width");
    let has_height = present("height");
    if let Some(ar) = attr(attributes, &["aspectRatio"]).filter(|v| truthy(v)) {
        // If there's no non-default value set, let the image's width and height attributes
        // determine its intrinsic aspect ratio.
        if to_php_string(ar) != "auto" {
            extra_styles.push_str(&format!("{};", esc_attr(ctx, &safecss(ctx, &format!("aspect-ratio:{}", to_php_string(ar))))));
        }
        extra_styles.push_str("width:100%;");
    }
    if has_height {
        extra_styles.push_str(&format!("{};", esc_attr(ctx, &safecss(ctx, &format!("height:{}", s(am.get("height")))))));
    } else if has_width {
        extra_styles.push_str("height:auto;");
    }
    if has_width {
        extra_styles.push_str(&format!("{};", esc_attr(ctx, &safecss(ctx, &format!("width:{}", s(am.get("width")))))));
    }
    if let Some(scale) = attr(attributes, &["scale"]).filter(|v| truthy(v)) {
        extra_styles.push_str(&format!("{};", esc_attr(ctx, &safecss(ctx, &format!("object-fit:{}", to_php_string(scale))))));
    }
    if let Some(shadow) = attr(attributes, &["style", "shadow"]).filter(|v| truthy(v)) {
        let shadow_styles = wp_style_engine_get_styles(ctx, &json!({"shadow": shadow}), &StyleEngineOptions::default());
        if let Some(css) = shadow_styles.css.filter(|c| !c.is_empty() && c != "0") {
            extra_styles.push_str(&css);
        }
    }
    if !extra_styles.is_empty() {
        let style = match attr_m.get("style").filter(|v| truthy(v)) {
            Some(st) => format!("{}{extra_styles}", to_php_string(st)),
            None => extra_styles.clone(),
        };
        attr_m.insert("style".into(), json!(style));
    }

    let mut featured_image = get_the_post_thumbnail(ctx, Some(post_id), &size_slug, &Value::Object(attr_m.clone()));

    // Get the first image from the post.
    if attr(attributes, &["useFirstImageFromPost"]).is_some_and(truthy) && !truthy(&Value::String(featured_image.clone())) {
        let content = crate::util::get_post(ctx, post_id).map(|p| p.post_content).unwrap_or_default();
        let mut processor = TagProcessor::new(content);
        // Transfer the image tag from the post into a new text snippet. Because the HTML
        // API doesn't currently expose a way to extract the HTML for an element, a new
        // tag is created and all attributes are copied over.
        if processor.next_tag("img") {
            let mut tag_html = TagProcessor::new("<img>");
            tag_html.next_tag(());
            for name in processor.get_attribute_names_with_prefix("").unwrap_or_default() {
                match processor.get_attribute(&name) {
                    Some(rf_html::AttributeValue::Str(v)) => {
                        tag_html.set_attribute(&name, v);
                    }
                    Some(rf_html::AttributeValue::True) => {
                        tag_html.set_attribute(&name, true);
                    }
                    None => {}
                }
            }
            if let Some(style) = attr_m.get("style").filter(|v| truthy(v)).map(to_php_string) {
                let existing = tag_html.get_attribute_str("style").filter(|s| !s.is_empty());
                let style = match existing {
                    Some(e) => format!("{};{style}", e.trim_end_matches(';')),
                    None => style,
                };
                tag_html.set_attribute("style", style.as_str());
            }
            featured_image = tag_html.get_updated_html();
        }
    }

    if !truthy(&Value::String(featured_image.clone())) {
        return String::new();
    }
    if is_link {
        let link_target = s(attr(attributes, &["linkTarget"]));
        let rel = match attr(attributes, &["rel"]).filter(|v| truthy(v)) {
            Some(r) => format!("rel=\"{}\"", esc_attr(ctx, &to_php_string(r))),
            None => String::new(),
        };
        featured_image = format!(
            "<a href=\"{}\" target=\"{}\" {rel}>{featured_image}{overlay_markup}</a>",
            esc_url(ctx, &permalink(ctx, post_id)),
            esc_attr(ctx, &link_target)
        );
    } else {
        featured_image.push_str(&overlay_markup);
    }
    let wrapper_attributes = wrapper(ctx);
    format!("<figure {wrapper_attributes}>{featured_image}</figure>")
}

/// `render_block_core_avatar( $attributes, $content, $block )`.
pub fn render_block_core_avatar(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    use rf_rewrite::avatar::{AvatarSubject, get_avatar};
    let size = attr(attributes, &["size"]).map(|v| crate::util::int(Some(v))).unwrap_or(96);
    let wrapper_attributes = wrapper(ctx);
    let border_attributes = border_attributes(ctx, attributes);
    // Class gets passed through `esc_attr` via `get_avatar`.
    let image_classes = match border_attributes.get("class").filter(|v| truthy(v)) {
        Some(c) => format!("wp-block-avatar__image {}", to_php_string(c)),
        None => "wp-block-avatar__image".to_string(),
    };
    // Unlike class, `get_avatar` doesn't filter the styles via `esc_attr`. The style engine
    // does pass the border styles through `safecss_filter_attr` however.
    let image_styles = match border_attributes.get("style").filter(|v| truthy(v)) {
        Some(st) => format!(" style=\"{}\"", esc_attr(ctx, &to_php_string(st))),
        None => String::new(),
    };
    let avatar_args = json!({"extra_attr": image_styles, "class": image_classes});
    let link_target = s(attr(attributes, &["linkTarget"]));

    if bctx(block, &["commentId"]).is_none() {
        let author_id = if let Some(uid) = attr(attributes, &["userId"]) {
            to_php_string(uid)
        } else if let Some(pid) = bctx(block, &["postId"]) {
            crate::util::post_author_of(ctx, pid)
        } else {
            crate::util::query_var_author(ctx)
        };
        if author_id.is_empty() || author_id == "0" {
            return String::new();
        }
        let uid = rf_core::php::intval(&author_id).max(0) as u64;
        let author_name = rf_query::author_template::get_the_author_meta(ctx, "display_name", uid);
        let alt = sprintf(&t(ctx, "%s Avatar"), &[&author_name]);
        let mut avatar_block = get_avatar(ctx, &AvatarSubject::Id(uid), size, "", &alt, &avatar_args).unwrap_or_default();
        if attr(attributes, &["isLink"]).is_some_and(truthy) {
            let label = if link_target == "_blank" {
                format!(
                    "aria-label=\"{}\"",
                    esc_attr(ctx, &sprintf(&t(ctx, "(%s author archive, opens in a new tab)"), &[&author_name]))
                )
            } else {
                String::new()
            };
            avatar_block = format!(
                "<a href=\"{}\" target=\"{}\" {label} class=\"wp-block-avatar__link\">{avatar_block}</a>",
                esc_url(ctx, &rf_query::links::get_author_posts_url(ctx, uid, "")),
                esc_attr(ctx, &link_target)
            );
        }
        return format!("<div {wrapper_attributes}>{avatar_block}</div>");
    }

    // `get_comment( $id )`: 0 = the global comment.
    let comment = match bctx(block, &["commentId"]).map(rf_core::php::absint).unwrap_or(0) {
        0 => rf_query::global_comment(ctx),
        id => rf_models::comments::get_comment(ctx, id).ok().flatten(),
    };
    let Some(comment) = comment else { return String::new() };
    let alt = sprintf(&t(ctx, "%s Avatar"), &[&comment.comment_author]);
    let mut avatar_block = get_avatar(ctx, &AvatarSubject::Comment(comment.clone()), size, "", &alt, &avatar_args).unwrap_or_default();
    if attr(attributes, &["isLink"]).is_some_and(truthy) && !comment.comment_author_url.is_empty() {
        let label = if link_target == "_blank" {
            format!(
                "aria-label=\"{}\"",
                esc_attr(ctx, &sprintf(&t(ctx, "(%s website link, opens in a new tab)"), &[&comment.comment_author]))
            )
        } else {
            String::new()
        };
        avatar_block = format!(
            "<a href=\"{}\" target=\"{}\" {label} class=\"wp-block-avatar__link\">{avatar_block}</a>",
            esc_url(ctx, &comment.comment_author_url),
            esc_attr(ctx, &link_target)
        );
    }
    format!("<div {wrapper_attributes}>{avatar_block}</div>")
}
