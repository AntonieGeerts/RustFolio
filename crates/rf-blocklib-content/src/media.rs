//! Media blocks: blocks/image.php (incl. the lightbox), gallery.php, cover.php, file.php,
//! video.php, playlist.php, playlist-track.php, media-text.php, plus the
//! post-thumbnail-template.php functions they use.

use crate::util::{
    __, _x, esc_attr, esc_html, esc_url, get, get_str, isset, not_empty, php_round_str,
    wp_json_encode_hex, wrapper,
};
use once_cell::sync::Lazy;
use regex::Regex;
use rf_blocks::Block;
use rf_blocks::php_json::{dig, php_empty};
use rf_core::hooks::{
    add_action, add_filter, apply_filters, apply_filters_str, do_action, remove_filter,
};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use rf_html::TagProcessor;
use rf_html::types::{Span, TagQuery, TextReplacement};
use rf_models::attachments::ImageSize;

fn tq(tag: Option<&str>, class: Option<&str>) -> TagQuery {
    let mut q = TagQuery::new();
    q.tag_name = tag.map(str::to_string);
    q.class_name = class.map(str::to_string);
    q
}

fn image_size(v: &Value) -> ImageSize {
    match v {
        Value::Array(a) if a.len() >= 2 => {
            ImageSize::Dims(value_intval(&a[0]), value_intval(&a[1]))
        }
        Value::Object(m) if m.len() >= 2 => {
            let vals: Vec<&Value> = m.values().collect();
            ImageSize::Dims(value_intval(vals[0]), value_intval(vals[1]))
        }
        other => ImageSize::Named(to_php_string(other)),
    }
}

// ---------------------------------------------------------------------------------------
// post-thumbnail-template.php

/// `get_post_thumbnail_id( $post )` (`0` = the global post; `0` when there is none).
pub fn get_post_thumbnail_id(ctx: &Ctx, post_id: u64) -> i64 {
    let id = if post_id == 0 {
        rf_query::state::global_post(ctx).map(|p| p.id).unwrap_or(0)
    } else {
        post_id
    };
    if id == 0 {
        return 0;
    }
    rf_models::attachments::get_post_thumbnail_id(ctx, id)
        .ok()
        .flatten()
        .unwrap_or(0)
}

/// `get_the_post_thumbnail( $post, $size, $attr )` (`0` = the global post).
pub fn get_the_post_thumbnail(ctx: &Ctx, post_id: u64, size: &str, attr: &Value) -> String {
    let post = crate::comment_template::get_post(ctx, post_id);
    let Some(post) = post else {
        return String::new();
    };
    let post_thumbnail_id = get_post_thumbnail_id(ctx, post.id);
    let size = apply_filters(ctx, "post_thumbnail_size", json!(size), &[json!(post.id)]);
    let html = if post_thumbnail_id != 0 {
        do_action(
            ctx,
            "begin_fetch_post_thumbnail_html",
            &[json!(post.id), json!(post_thumbnail_id), size.clone()],
        );
        let html = rf_media::img::wp_get_attachment_image(
            ctx,
            post_thumbnail_id as u64,
            &image_size(&size),
            false,
            attr,
        )
        .unwrap_or_default();
        do_action(
            ctx,
            "end_fetch_post_thumbnail_html",
            &[json!(post.id), json!(post_thumbnail_id), size.clone()],
        );
        html
    } else {
        String::new()
    };
    apply_filters_str(
        ctx,
        "post_thumbnail_html",
        html,
        &[json!(post.id), json!(post_thumbnail_id), size, attr.clone()],
    )
}

/// `get_the_post_thumbnail_url( $post, $size )` (`None` for `false`).
pub fn get_the_post_thumbnail_url(ctx: &Ctx, post_id: u64, size: &str) -> Option<String> {
    let id = get_post_thumbnail_id(ctx, post_id);
    if id == 0 {
        return None;
    }
    let url = rf_models::attachments::wp_get_attachment_image_url(
        ctx,
        id as u64,
        &ImageSize::Named(size.into()),
    )
    .ok()
    .flatten();
    let v = apply_filters(
        ctx,
        "post_thumbnail_url",
        url.map(Value::String).unwrap_or(Value::Bool(false)),
        &[Value::Null, json!(size)],
    );
    if truthy(&v) {
        Some(to_php_string(&v))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------
// core/image

/// `block_core_image_get_lightbox_settings( $block )`.
pub fn block_core_image_get_lightbox_settings(ctx: &Ctx, parsed_attrs: &Value) -> Option<Value> {
    if let Some(l) = get(parsed_attrs, &["lightbox"]) {
        return Some(l.clone());
    }
    let ctx_args = rf_themejson::global_styles::GlobalContext {
        block_name: Some("core/image".into()),
        ..Default::default()
    };
    let mut settings =
        rf_themejson::global_styles::wp_get_global_settings(ctx, &["lightbox"], &ctx_args);
    if isset(&settings, &["lightbox"]) {
        settings = rf_themejson::global_styles::wp_get_global_settings(
            ctx,
            &["lightbox"],
            &Default::default(),
        );
    }
    if settings.is_null() {
        None
    } else {
        Some(settings)
    }
}

/// `render_block_core_image( $attributes, $content, $block )`.
pub fn render_block_core_image(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    block: &Block,
) -> String {
    if !content.to_ascii_lowercase().contains("<img") {
        return String::new();
    }
    let mut p = TagProcessor::new(content);
    // `! $processor->get_attribute( 'src' )`: a missing or falsy value bails out (a boolean
    // `src` attribute is `true`, which is truthy).
    if !p.next_tag("img")
        || p.get_attribute("src").is_none()
        || p.get_attribute_str("src")
            .is_some_and(|s| s.is_empty() || s == "0")
    {
        return String::new();
    }
    let has_id_binding =
        isset(attributes, &["metadata", "bindings", "id"]) && isset(attributes, &["id"]);
    if has_id_binding {
        let id = get_str(attributes, &["id"]);
        let class_with_binding_value = format!("wp-image-{id}");
        if let Some(classes) = p.get_attribute_str("class")
            && !classes.contains(&class_with_binding_value)
        {
            static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"wp-image-(\d+)").unwrap());
            let replaced = RE
                .replace_all(&classes, regex::NoExpand(&class_with_binding_value))
                .into_owned();
            p.set_attribute_ctx(ctx, "class", replaced);
        }
    }
    if isset(attributes, &["data-id"]) {
        let data_id = if has_id_binding {
            attributes["id"].clone()
        } else {
            attributes["data-id"].clone()
        };
        p.set_attribute_ctx(ctx, "data-id", to_php_string(&data_id));
    }

    let mut figcaption_span: Option<Span> = None;
    if p.next_tag("FIGCAPTION") && php_empty(attributes.get("caption").unwrap_or(&Value::Null)) {
        figcaption_span = extract_empty_figcaption_element(&mut p);
    }

    let link_destination = attributes
        .get("linkDestination")
        .filter(|v| !v.is_null())
        .map(to_php_string)
        .unwrap_or_else(|| "none".into());
    let lightbox_settings = block_core_image_get_lightbox_settings(ctx, &block.parsed_block.attrs);
    let enabled = lightbox_settings
        .as_ref()
        .is_some_and(|l| matches!(l.get("enabled"), Some(Value::Bool(true))));
    if lightbox_settings.is_some() && link_destination == "none" && enabled {
        crate::enqueue_script_module(ctx, "@wordpress/block-library/image/view");
        add_filter(
            ctx,
            "render_block_core/image",
            "block_core_image_render_lightbox",
            15,
            |ctx, v, args| {
                let parsed = args.first().cloned().unwrap_or(Value::Null);
                let instance = args.get(1).cloned().unwrap_or(Value::Null);
                json!(block_core_image_render_lightbox(
                    ctx,
                    &to_php_string(&v),
                    &parsed,
                    &instance
                ))
            },
        );
    } else {
        remove_filter(
            ctx,
            "render_block_core/image",
            "block_core_image_render_lightbox",
            Some(15),
        );
    }

    let output = p.get_updated_html();
    if let Some(span) = figcaption_span {
        let start = span.start.min(output.len());
        let end = (span.start + span.length).min(output.len());
        if output.is_char_boundary(start) && output.is_char_boundary(end) {
            return format!("{}{}", &output[..start], &output[end..]);
        }
    }
    output
}

/// The anonymous class method `block_core_image_extract_empty_figcaption_element()`.
fn extract_empty_figcaption_element(p: &mut TagProcessor) -> Option<Span> {
    p.set_bookmark("here");
    let opener = p.get_bookmark("here")?;
    while p.next_token() && p.get_token_name().as_deref() == Some("#comment") {}
    if p.get_tag().as_deref() != Some("FIGCAPTION") || !p.is_tag_closer() {
        return None;
    }
    p.release_bookmark("here");
    p.set_bookmark("here");
    let closer = p.get_bookmark("here")?;
    Some(Span {
        start: opener.start,
        length: closer.start + closer.length - opener.start,
    })
}

/// `block_core_image_render_lightbox( $block_content, $block, $block_instance )`.
pub fn block_core_image_render_lightbox(
    ctx: &Ctx,
    block_content: &str,
    block: &Value,
    instance: &Value,
) -> String {
    let mut p = TagProcessor::new(block_content);
    if p.next_tag("figure") {
        p.set_bookmark("figure");
    }
    if !p.next_tag("img") {
        return block_content.to_string();
    }
    let alt = p
        .get_attribute("alt")
        .map(|a| attr_value(&a))
        .unwrap_or(Value::Null);
    let mut img_uploaded_src = p
        .get_attribute("src")
        .map(|a| attr_value(&a))
        .unwrap_or(Value::Null);
    let img_class_names = p
        .get_attribute("class")
        .map(|a| attr_value(&a))
        .unwrap_or(Value::Null);
    let img_styles = p
        .get_attribute("style")
        .map(|a| attr_value(&a))
        .unwrap_or(Value::Null);
    let mut img_width = json!("none");
    let mut img_height = json!("none");
    let mut img_srcset = Value::Bool(false);

    rf_html::interactivity::wp_interactivity_config(
        ctx,
        "core/image",
        Some(&json!({
            "defaultAriaLabel": __(ctx, "Enlarged image"),
            "closeButtonText": rf_l10n::esc_html__(ctx, "Close", "default"),
            "prevButtonText": rf_l10n::esc_html_x(ctx, "Previous", "previous image in lightbox", "default"),
            "nextButtonText": rf_l10n::esc_html_x(ctx, "Next", "next image in lightbox", "default"),
        })),
    );
    let custom_aria_label = if truthy(&alt) {
        Some(crate::util::sprintf(
            &__(ctx, "Enlarged image: %s"),
            &[&to_php_string(&alt)],
        ))
    } else {
        None
    };

    let attrs = block.get("attrs").cloned().unwrap_or(Value::Null);
    if isset(&attrs, &["id"]) {
        let id = value_intval(&attrs["id"]).max(0) as u64;
        img_uploaded_src = rf_models::attachments::wp_get_attachment_url(ctx, id)
            .ok()
            .flatten()
            .map(Value::String)
            .unwrap_or(Value::Bool(false));
        let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, id, false)
            .ok()
            .flatten()
            .map(Value::Object)
            .unwrap_or(Value::Bool(false));
        let w = meta.get("width").cloned().unwrap_or(Value::Null);
        let h = meta.get("height").cloned().unwrap_or(Value::Null);
        let has_dimensions = truthy(&w) && truthy(&h);
        let size = if has_dimensions {
            ImageSize::Dims(value_intval(&w), value_intval(&h))
        } else {
            ImageSize::Named("large".into())
        };
        img_srcset = rf_media::img::wp_get_attachment_image_srcset(ctx, id, &size, None)
            .ok()
            .flatten()
            .map(Value::String)
            .unwrap_or(Value::Bool(false));
        img_width = if w.is_null() { json!("none") } else { w };
        img_height = if h.is_null() { json!("none") } else { h };
    }

    p.seek("figure");
    let figure_class_names = p
        .get_attribute("class")
        .map(|a| attr_value(&a))
        .unwrap_or(Value::Null);
    let figure_styles = p
        .get_attribute("style")
        .map(|a| attr_value(&a))
        .unwrap_or(Value::Null);

    let unique_image_id = crate::util::uniqid();
    let context = instance.get("context").cloned().unwrap_or(Value::Null);
    let mut meta = Map::new();
    meta.insert(
        unique_image_id.clone(),
        json!({
            "uploadedSrc": img_uploaded_src,
            "lightboxSrcset": img_srcset,
            "figureClassNames": figure_class_names,
            "figureStyles": figure_styles,
            "imgClassNames": img_class_names,
            "imgStyles": img_styles,
            "targetWidth": img_width,
            "targetHeight": img_height,
            "scaleAttr": get(&attrs, &["scale"]).cloned().unwrap_or(Value::Bool(false)),
            "alt": alt,
            "galleryId": get(&context, &["galleryId"]).cloned().unwrap_or(Value::Null),
            "customAriaLabel": custom_aria_label,
            "navigationButtonType": get(&context, &["navigationButtonType"]).cloned().unwrap_or(json!("icon")),
            "triggerButtonAriaLabel": __(ctx, "Enlarge"),
        }),
    );
    rf_html::interactivity::wp_interactivity_state(
        ctx,
        Some("core/image"),
        Some(&json!({"metadata": Value::Object(meta)})),
    );

    p.add_class("wp-lightbox-container");
    p.set_attribute_ctx(ctx, "data-wp-interactive", "core/image");
    p.set_attribute_ctx(
        ctx,
        "data-wp-context",
        wp_json_encode_hex(&json!({"imageId": unique_image_id})),
    );
    p.set_attribute_ctx(ctx, "data-wp-key", unique_image_id.as_str());

    p.next_tag("img");
    for (k, v) in [
        ("data-wp-init", "callbacks.setButtonStyles"),
        ("data-wp-on--load", "callbacks.setButtonStyles"),
        ("data-wp-on-window--resize", "callbacks.setButtonStyles"),
        ("data-wp-on--pointerenter", "actions.preloadImageWithDelay"),
        ("data-wp-on--pointerdown", "actions.preloadImage"),
        ("data-wp-on--pointerleave", "actions.cancelPreload"),
        ("data-wp-on--click", "actions.showLightbox"),
        ("data-wp-class--hide", "state.isContentHidden"),
        ("data-wp-class--show", "state.isContentVisible"),
    ] {
        p.set_attribute_ctx(ctx, k, v);
    }
    let body_content = p.get_updated_html();

    let button = "<button\n\t\t\tclass=\"lightbox-trigger\"\n\t\t\ttype=\"button\"\n\t\t\taria-haspopup=\"dialog\"\n\t\t\tdata-wp-bind--aria-label=\"state.thisImage.triggerButtonAriaLabel\"\n\t\t\tdata-wp-init=\"callbacks.initTriggerButton\"\n\t\t\tdata-wp-on--click=\"actions.showLightbox\"\n\t\t\tdata-wp-style--right=\"state.thisImage.buttonRight\"\n\t\t\tdata-wp-style--top=\"state.thisImage.buttonTop\"\n\t\t>\n\t\t\t<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"12\" height=\"12\" fill=\"none\" viewBox=\"0 0 12 12\">\n\t\t\t\t<path fill=\"#fff\" d=\"M2 0a2 2 0 0 0-2 2v2h1.5V2a.5.5 0 0 1 .5-.5h2V0H2Zm2 10.5H2a.5.5 0 0 1-.5-.5V8H0v2a2 2 0 0 0 2 2h2v-1.5ZM8 12v-1.5h2a.5.5 0 0 0 .5-.5V8H12v2a2 2 0 0 1-2 2H8Zm2-12a2 2 0 0 1 2 2v2h-1.5V2a.5.5 0 0 0-.5-.5H8V0h2Z\" />\n\t\t\t</svg>\n\t\t</button>";
    let mut bp = TagProcessor::new(body_content);
    if bp.next_tag("img") {
        insert_after_current_tag(&mut bp, button);
    }
    let body_content = bp.get_updated_html();
    add_action(
        ctx,
        "wp_footer",
        "block_core_image_print_lightbox_overlay",
        10,
        |ctx, _| block_core_image_print_lightbox_overlay(ctx),
    );
    body_content
}

/// The `block_core_*_insert_after()` helpers of the anonymous Tag Processor subclasses:
/// a lexical update inserting `html` right after the current tag.
pub fn insert_after_current_tag(p: &mut TagProcessor, html: &str) {
    p.set_bookmark("here");
    if let Some(span) = p.get_bookmark("here") {
        p.add_lexical_update(TextReplacement {
            start: span.start + span.length,
            length: 0,
            text: html.to_string(),
        });
    }
}

fn attr_value(a: &rf_html::types::AttributeValue) -> Value {
    match a {
        rf_html::types::AttributeValue::True => Value::Bool(true),
        other => other.to_value(),
    }
}

/// `block_core_image_print_lightbox_overlay()` (echoes on `wp_footer`).
pub fn block_core_image_print_lightbox_overlay(ctx: &Ctx) {
    let dialog_label = rf_l10n::esc_attr__(ctx, "Enlarged images", "default");
    let close_button_text = rf_l10n::esc_attr__(ctx, "Close", "default");
    let prev_button_text =
        rf_l10n::esc_attr_x(ctx, "Previous", "previous image in lightbox", "default");
    let next_button_text = rf_l10n::esc_attr_x(ctx, "Next", "next image in lightbox", "default");
    let close_button_icon = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="20" height="20" aria-hidden="true" focusable="false"><path d="m13.06 12 6.47-6.47-1.06-1.06L12 10.94 5.53 4.47 4.47 5.53 10.94 12l-6.47 6.47 1.06 1.06L12 13.06l6.47 6.47 1.06-1.06L13.06 12Z"></path></svg>"#;
    let prev_button_icon = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="28" height="28" aria-hidden="true" focusable="false"><path d="M14.6 7l-1.2-1L8 12l5.4 6 1.2-1-4.6-5z"></path></svg>"#;
    let next_button_icon = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="28" height="28" aria-hidden="true" focusable="false"><path d="M10.6 6L9.4 7l4.6 5-4.6 5 1.2 1 5.4-6z"></path></svg>"#;
    let mut background_color = "#fff".to_string();
    let mut close_button_color = "#000".to_string();
    if rf_themejson::theme_env::wp_theme_has_theme_json(ctx) {
        let c =
            rf_themejson::global_styles::wp_get_global_styles(ctx, &["color"], &Default::default());
        if not_empty(&c, &["background"]) {
            background_color = esc_attr(ctx, &get_str(&c, &["background"]));
        }
        if not_empty(&c, &["text"]) {
            close_button_color = esc_attr(ctx, &get_str(&c, &["text"]));
        }
    }
    let html = format!(
        r#"		<div
			class="wp-lightbox-overlay zoom"
			aria-label="{dialog_label}"
			data-wp-interactive="core/image"
			data-wp-router-region='{{ "id": "core/image-overlay", "attachTo": "body" }}'
			data-wp-key="wp-lightbox-overlay"
			data-wp-context='{{}}'
			data-wp-bind--role="state.roleAttribute"
			data-wp-bind--aria-label="state.ariaLabel"
			data-wp-bind--aria-modal="state.ariaModal"
			data-wp-class--active="state.overlayEnabled"
			data-wp-class--show-closing-animation="state.overlayOpened"
			data-wp-watch---focus="callbacks.setOverlayFocus"
			data-wp-watch---inert="callbacks.setInertElements"
			data-wp-on--keydown="actions.handleKeydown"
			data-wp-on--touchstart="actions.handleTouchStart"
			data-wp-on--touchmove="actions.handleTouchMove"
			data-wp-on--touchend="actions.handleTouchEnd"
			data-wp-on--click="actions.hideLightbox"
			data-wp-on-window--resize="callbacks.setOverlayStyles"
			data-wp-on-window--scroll="actions.handleScroll"
			data-wp-bind--style="state.overlayStyles"
			tabindex="-1"
			>
				<button type="button" style="fill:{close_button_color}" class="wp-lightbox-close-button" data-wp-bind--aria-label="state.closeButtonAriaLabel">
					<span class="wp-lightbox-close-icon" data-wp-bind--hidden="!state.hasNavigationIcon">{close_button_icon}</span>
					<span class="wp-lightbox-close-text" data-wp-bind--hidden="!state.hasNavigationText">{close_button_text}</span>
				</button>
				<button type="button" style="fill:{close_button_color}" class="wp-lightbox-navigation-button wp-lightbox-navigation-button-prev" data-wp-bind--hidden="!state.hasNavigation" data-wp-on--click="actions.showPreviousImage" data-wp-bind--aria-label="state.prevButtonAriaLabel">
					<span class="wp-lightbox-navigation-icon" data-wp-bind--hidden="!state.hasNavigationIcon">{prev_button_icon}</span>
					<span class="wp-lightbox-navigation-text" data-wp-bind--hidden="!state.hasNavigationText">{prev_button_text}</span>
				</button>
				<div class="lightbox-image-container">
					<figure data-wp-bind--class="state.selectedImage.figureClassNames" data-wp-bind--style="state.figureStyles">
						<img data-wp-bind--alt="state.selectedImage.alt" data-wp-bind--class="state.selectedImage.imgClassNames" data-wp-bind--style="state.imgStyles" data-wp-bind--src="state.selectedImage.currentSrc">
					</figure>
				</div>
				<div class="lightbox-image-container">
					<figure data-wp-bind--class="state.selectedImage.figureClassNames" data-wp-bind--style="state.figureStyles">
						<img
							data-wp-bind--alt="state.selectedImage.alt"
							data-wp-bind--class="state.selectedImage.imgClassNames"
							data-wp-bind--style="state.imgStyles"
							data-wp-bind--src="state.enlargedSrc"
							data-wp-bind--srcset="state.enlargedSrcset"
							sizes="100vw"
						>
					</figure>
				</div>
				<button type="button" style="fill:{close_button_color}" class="wp-lightbox-navigation-button wp-lightbox-navigation-button-next" data-wp-bind--hidden="!state.hasNavigation" data-wp-on--click="actions.showNextImage" data-wp-bind--aria-label="state.nextButtonAriaLabel">
					<span class="wp-lightbox-navigation-text" data-wp-bind--hidden="!state.hasNavigationText">{next_button_text}</span>
					<span class="wp-lightbox-navigation-icon" data-wp-bind--hidden="!state.hasNavigationIcon">{next_button_icon}</span>
				</button>
				<div data-wp-text="state.ariaLabel" aria-live="polite" aria-atomic="true" class="screen-reader-text"></div>
				<div class="scrim" style="background-color: {background_color}" aria-hidden="true"></div>
		</div>"#
    );
    ctx.echo(&html);
}

// ---------------------------------------------------------------------------------------
// core/gallery

/// `block_core_gallery_data_id_backcompatibility( $parsed_block )` (`render_block_data`).
pub fn block_core_gallery_data_id_backcompatibility(ctx: &Ctx, mut parsed_block: Value) -> Value {
    if parsed_block.get("blockName").and_then(Value::as_str) != Some("core/gallery") {
        return parsed_block;
    }
    let Some(Value::Array(inner)) = parsed_block.get_mut("innerBlocks") else {
        return parsed_block;
    };
    for inner_block in inner.iter_mut() {
        if inner_block.get("blockName").and_then(Value::as_str) != Some("core/image") {
            continue;
        }
        let attrs = inner_block.get("attrs").cloned().unwrap_or(Value::Null);
        if !isset(&attrs, &["data-id"]) && isset(&attrs, &["id"]) {
            let v = esc_attr(ctx, &to_php_string(&attrs["id"]));
            if let Some(a) = inner_block.get_mut("attrs") {
                rf_blocks::php_json::ensure_object(a).insert("data-id".into(), json!(v));
            }
        }
    }
    parsed_block
}

/// `block_core_gallery_render_context( $context, $parsed_block )` (`render_block_context`).
pub fn block_core_gallery_render_context(mut context: Value, parsed_block: &Value) -> Value {
    if parsed_block.get("blockName").and_then(Value::as_str) == Some("core/gallery") {
        rf_blocks::php_json::ensure_object(&mut context)
            .insert("galleryId".into(), json!(crate::util::uniqid()));
    }
    context
}

/// `block_core_gallery_get_column_gap_value( $gap, $fallback_gap )`.
pub fn block_core_gallery_get_column_gap_value(gap: &Value, fallback_gap: &str) -> String {
    let gap = match gap {
        Value::Object(m) => m
            .get("left")
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(json!(fallback_gap)),
        Value::Array(_) => json!(fallback_gap),
        other => other.clone(),
    };
    let gap = match gap {
        Value::String(s) => s,
        _ => String::new(),
    };
    static BAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\\(&=}]|/\*").unwrap());
    let mut gap: Option<String> = if !gap.is_empty() && gap != "0" && BAD.is_match(&gap) {
        None
    } else {
        Some(gap)
    };
    if let Some(g) = &gap
        && g.contains("var:preset|spacing|")
    {
        let idx = g.rfind('|').map(|i| i + 1).unwrap_or(0);
        let slug = rf_themejson::util::wp_to_kebab_case(&g[idx..]);
        gap = Some(format!("var(--wp--preset--spacing--{slug})"));
    }
    let gap_column = match gap {
        Some(g) if !g.is_empty() => g,
        _ => fallback_gap.to_string(),
    };
    if gap_column == "0" {
        "0px".into()
    } else {
        gap_column
    }
}

/// `block_core_gallery_resolve_dynamic_source( $source, $block )`.
pub fn block_core_gallery_resolve_dynamic_source(
    ctx: &Ctx,
    source: &Value,
    block: &Block,
) -> Vec<u64> {
    if !(source.is_object() || source.is_array()) {
        return Vec::new();
    }
    let source_name = get_str(source, &["source"]);
    let args = source
        .get("args")
        .filter(|a| a.is_object() || a.is_array())
        .cloned()
        .unwrap_or(json!({}));
    if source_name != "core/attached-media" {
        return Vec::new();
    }
    let post_id = block
        .context
        .get("postId")
        .filter(|v| !v.is_null())
        .map(value_intval)
        .unwrap_or_else(|| rf_query::post_template::get_the_id(ctx).unwrap_or(0) as i64);
    if post_id == 0 {
        return Vec::new();
    }
    let mut orderby = get(&args, &["orderBy"])
        .map(to_php_string)
        .unwrap_or_else(|| "date".into());
    if orderby != "date" && orderby != "title" {
        orderby = "date".into();
    }
    let order = if get(&args, &["order"])
        .map(to_php_string)
        .unwrap_or_else(|| "desc".into())
        .to_uppercase()
        == "ASC"
    {
        "ASC"
    } else {
        "DESC"
    };
    let q = rf_query::WpQuery::empty();
    let r = q.query(
        ctx,
        &json!({
            "post_parent": post_id,
            "post_type": "attachment",
            "post_status": "inherit",
            "post_mime_type": "image",
            "orderby": orderby,
            "order": order,
            "posts_per_page": 100,
            "fields": "ids",
            "no_found_rows": true,
        }),
    );
    match r {
        Ok(r) => r.ids(),
        Err(e) => {
            tracing::warn!("gallery dynamic source query failed: {e}");
            Vec::new()
        }
    }
}

/// `block_core_gallery_dynamic_image_link_attributes( $attachment_id, $attributes )`.
pub fn block_core_gallery_dynamic_image_link_attributes(
    ctx: &Ctx,
    attachment_id: u64,
    attributes: &Value,
) -> Map<String, Value> {
    let link_to = get(attributes, &["linkTo"])
        .map(to_php_string)
        .unwrap_or_else(|| "none".into());
    let mut attrs = Map::new();
    match link_to.as_str() {
        "media" | "file" => {
            let url = rf_models::attachments::wp_get_attachment_url(ctx, attachment_id)
                .ok()
                .flatten();
            attrs.insert(
                "href".into(),
                url.map(Value::String).unwrap_or(Value::Bool(false)),
            );
            attrs.insert("linkDestination".into(), json!("media"));
        }
        "attachment" | "post" => {
            attrs.insert(
                "href".into(),
                json!(rf_rewrite::links::get_attachment_link(
                    ctx,
                    rf_rewrite::links::PostArg::Id(attachment_id),
                    false
                )),
            );
            attrs.insert("linkDestination".into(), json!("attachment"));
        }
        "lightbox" => {
            attrs.insert("linkDestination".into(), json!("none"));
            attrs.insert("lightbox".into(), json!({"enabled": true}));
        }
        _ => {}
    }
    if attrs.get("href").is_some_and(|h| !php_empty(h))
        && get_str(attributes, &["linkTarget"]) == "_blank"
    {
        attrs.insert("linkTarget".into(), json!("_blank"));
        attrs.insert("rel".into(), json!("noopener"));
    }
    attrs
}

/// `block_core_gallery_render_dynamic_image( $attachment_id, $attributes, $context )`.
pub fn block_core_gallery_render_dynamic_image(
    ctx: &Ctx,
    attachment_id: u64,
    attributes: &Value,
    context: &Map<String, Value>,
) -> String {
    let size_slug = get(attributes, &["sizeSlug"])
        .map(to_php_string)
        .unwrap_or_else(|| "large".into());
    let aspect_ratio = get(attributes, &["aspectRatio"])
        .map(to_php_string)
        .unwrap_or_else(|| "auto".into());
    let has_ratio = !aspect_ratio.is_empty() && aspect_ratio != "0" && aspect_ratio != "auto";
    let mut img_attr = Map::new();
    img_attr.insert("class".into(), json!(format!("wp-image-{attachment_id}")));
    if has_ratio {
        img_attr.insert(
            "style".into(),
            json!(rf_formatting::kses::safecss_filter_attr(
                ctx,
                &format!("aspect-ratio:{aspect_ratio};object-fit:cover;")
            )),
        );
    }
    let mut image_markup = rf_media::img::wp_get_attachment_image(
        ctx,
        attachment_id,
        &ImageSize::Named(size_slug.clone()),
        false,
        &Value::Object(img_attr),
    )
    .unwrap_or_default();
    if image_markup.is_empty() {
        return String::new();
    }
    let mut image_attributes = Map::new();
    image_attributes.insert("id".into(), json!(attachment_id));
    image_attributes.insert("data-id".into(), json!(attachment_id.to_string()));
    image_attributes.insert("sizeSlug".into(), json!(size_slug));
    for (k, v) in block_core_gallery_dynamic_image_link_attributes(ctx, attachment_id, attributes) {
        image_attributes.insert(k, v);
    }
    if has_ratio {
        image_attributes.insert("aspectRatio".into(), json!(aspect_ratio));
        image_attributes.insert("scale".into(), json!("cover"));
    }
    if image_attributes.get("href").is_some_and(|h| !php_empty(h)) {
        image_markup = format!(
            "<a href=\"{}\"{}{}>{}</a>",
            esc_url(ctx, &to_php_string(&image_attributes["href"])),
            image_attributes
                .get("linkTarget")
                .map(|t| format!(" target=\"{}\"", esc_attr(ctx, &to_php_string(t))))
                .unwrap_or_default(),
            image_attributes
                .get("rel")
                .map(|t| format!(" rel=\"{}\"", esc_attr(ctx, &to_php_string(t))))
                .unwrap_or_default(),
            image_markup
        );
    }
    let caption = rf_models::posts::get_post(ctx, attachment_id)
        .ok()
        .flatten()
        .map(|p| p.post_excerpt)
        .unwrap_or_default();
    if !caption.is_empty() {
        image_markup.push_str(&format!(
            "<figcaption class=\"wp-element-caption\">{}</figcaption>",
            rf_formatting::kses::wp_kses_post(ctx, &caption)
        ));
    }
    let figure = format!(
        "<figure class=\"wp-block-image size-{}\">{image_markup}</figure>",
        esc_attr(ctx, &size_slug)
    );
    let parsed = rf_blocks::ParsedBlock {
        block_name: Some("core/image".into()),
        attrs: Value::Object(image_attributes),
        inner_blocks: Vec::new(),
        inner_html: figure.clone(),
        inner_content: vec![Some(figure)],
    };
    Block::new(ctx, parsed, context.clone()).render(ctx)
}

#[derive(Default)]
struct GalleryGlobalStyles(Option<Value>);

/// `block_core_gallery_render( $attributes, $content, $block )`.
pub fn block_core_gallery_render(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    block: &Block,
) -> String {
    let mut content = content.to_string();
    if not_empty(attributes, &["dynamicContent"]) {
        let attachment_ids =
            block_core_gallery_resolve_dynamic_source(ctx, &attributes["dynamicContent"], block);
        if attachment_ids.is_empty() {
            return String::new();
        }
        if attachment_ids.len() > 1 {
            let _ = rf_models::posts::_prime_post_caches(ctx, &attachment_ids, true);
        }
        let mut image_context = block.context.clone();
        image_context.insert(
            "allowResize".into(),
            get(attributes, &["allowResize"])
                .cloned()
                .unwrap_or(json!(false)),
        );
        image_context.insert(
            "imageCrop".into(),
            get(attributes, &["imageCrop"])
                .cloned()
                .unwrap_or(json!(true)),
        );
        image_context.insert(
            "fixedHeight".into(),
            get(attributes, &["fixedHeight"])
                .cloned()
                .unwrap_or(json!(true)),
        );
        image_context.insert(
            "navigationButtonType".into(),
            get(attributes, &["navigationButtonType"])
                .cloned()
                .unwrap_or(json!("icon")),
        );
        let mut images_markup = String::new();
        for id in attachment_ids {
            images_markup.push_str(&block_core_gallery_render_dynamic_image(
                ctx,
                id,
                attributes,
                &image_context,
            ));
        }
        let mut gallery_classes = "wp-block-gallery has-nested-images".to_string();
        if isset(attributes, &["columns"]) {
            gallery_classes.push_str(&format!(
                " columns-{}",
                value_intval(&attributes["columns"])
            ));
        } else {
            gallery_classes.push_str(" columns-default");
        }
        if get(attributes, &["imageCrop"]).map(truthy).unwrap_or(true) {
            gallery_classes.push_str(" is-cropped");
        }
        let wrapper_attributes = wrapper(ctx, &[("class", &gallery_classes)]);
        content = format!("<figure {wrapper_attributes}>{images_markup}{content}</figure>");
    }

    let style_attr = match attributes.get("style") {
        Some(v @ (Value::Object(_) | Value::Array(_))) => v.clone(),
        _ => json!({}),
    };
    let unique_gallery_classname = rf_core::util::wp_unique_id(ctx, "wp-block-gallery-");
    let mut processed = TagProcessor::new(content);
    processed.next_tag(());
    processed.add_class(&unique_gallery_classname);
    let fallback_gap = "var( --wp--style--gallery-gap-default, var( --gallery-block--gutter-size, var( --wp--style--block-gap, 0.5em ) ) )";

    let global_styles = {
        let st = ctx.st::<GalleryGlobalStyles>();
        let cached = st.borrow().0.clone();
        match cached {
            Some(g) => g,
            None => {
                let g = rf_themejson::global_styles::wp_get_global_styles(
                    ctx,
                    &[],
                    &Default::default(),
                );
                st.borrow_mut().0 = Some(g.clone());
                g
            }
        }
    };
    let global_gallery_styles = dig(&global_styles, &["blocks", "core/gallery"])
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(json!({}));
    let global_gallery_gap = dig(&global_gallery_styles, &["spacing", "blockGap"])
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(json!(fallback_gap));
    let spacing = style_attr.get("spacing");
    let has_block_gap =
        spacing.is_some_and(|s| s.as_object().is_some_and(|m| m.contains_key("blockGap")));
    let block_gap = if has_block_gap {
        style_attr["spacing"]["blockGap"].clone()
    } else {
        global_gallery_gap
    };
    let gap_column = block_core_gallery_get_column_gap_value(&block_gap, fallback_gap);
    let selector = format!(".wp-block-gallery.{unique_gallery_classname}");
    let mut rules = vec![rf_themejson::style_engine::CssRuleInput {
        selector: selector.clone(),
        declarations: [(
            "--wp--style--unstable-gallery-gap".to_string(),
            json!(gap_column),
        )]
        .into_iter()
        .collect(),
        rules_group: None,
    }];
    let global_settings =
        rf_themejson::global_styles::wp_get_global_settings_rc(ctx, &Default::default());
    let viewport = global_settings.get("viewport").filter(|v| !v.is_null());
    let queries = rf_themejson::theme_json::selectors::get_viewport_media_queries(viewport, false);
    for (breakpoint, media_query) in queries {
        let viewport_style = style_attr.get(&breakpoint).filter(|v| !v.is_null());
        let has_viewport_block_gap = viewport_style
            .and_then(|v| v.get("spacing"))
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key("blockGap"));
        let has_global_viewport_block_gap = global_gallery_styles
            .get(&breakpoint)
            .and_then(|v| v.get("spacing"))
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key("blockGap"));
        let viewport_gap = if has_viewport_block_gap {
            viewport_style
                .map(|v| v["spacing"]["blockGap"].clone())
                .unwrap_or(Value::Null)
        } else if !has_block_gap && has_global_viewport_block_gap {
            global_gallery_styles[&breakpoint]["spacing"]["blockGap"].clone()
        } else {
            continue;
        };
        if viewport_gap.is_null() {
            continue;
        }
        rules.push(rf_themejson::style_engine::CssRuleInput {
            selector: selector.clone(),
            declarations: [(
                "--wp--style--unstable-gallery-gap".to_string(),
                json!(block_core_gallery_get_column_gap_value(
                    &viewport_gap,
                    fallback_gap
                )),
            )]
            .into_iter()
            .collect(),
            rules_group: Some(media_query),
        });
    }
    rf_themejson::style_engine::wp_style_engine_get_stylesheet_from_css_rules(
        ctx,
        &rules,
        &rf_themejson::style_engine::StylesheetOptions {
            context: Some("block-supports".into()),
            ..Default::default()
        },
    );
    let mut updated_content = processed.get_updated_html();

    if not_empty(attributes, &["randomOrder"]) {
        static FIG: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"(?s)<figure[^>]*\bwp-block-image\b[^>]*>.*?</figure>").unwrap()
        });
        let mut image_blocks: Vec<String> = FIG
            .find_iter(&updated_content)
            .map(|m| m.as_str().to_string())
            .collect();
        shuffle(&mut image_blocks);
        let mut i = 0;
        updated_content = FIG
            .replace_all(&updated_content, |_: &regex::Captures| {
                let s = image_blocks.get(i).cloned().unwrap_or_default();
                i += 1;
                s
            })
            .into_owned();
    }

    let state = rf_html::interactivity::wp_interactivity_state(ctx, Some("core/image"), None);
    let gallery_id = block
        .context
        .get("galleryId")
        .filter(|v| !v.is_null())
        .cloned();
    let mut image_ids: Vec<String> = Vec::new();
    if let (Some(gid), Some(Value::Object(metadata))) = (&gallery_id, state.get("metadata")) {
        for (image_id, m) in metadata {
            if m.get("galleryId").is_some_and(|g| g == gid) {
                image_ids.push(image_id.clone());
            }
        }
    }
    if !image_ids.is_empty() {
        let total = image_ids.len();
        let mut lightbox_index = 0usize;
        let mut p = TagProcessor::new(updated_content);
        p.next_tag(());
        p.set_attribute_ctx(ctx, "data-wp-interactive", "core/gallery");
        p.set_attribute_ctx(
            ctx,
            "data-wp-context",
            wp_json_encode_hex(&json!({"galleryId": gallery_id})),
        );
        while p.next_tag("figure") {
            let Some(wp_key) = p
                .get_attribute_str("data-wp-key")
                .filter(|k| !k.is_empty() && k != "0")
            else {
                continue;
            };
            let meta = state.get("metadata").and_then(|m| m.get(&wp_key)).cloned();
            if let Some(meta) = meta {
                let alt = meta.get("alt").cloned().unwrap_or(Value::Null);
                let (i, t) = ((lightbox_index + 1).to_string(), total.to_string());
                let custom = if php_empty(&alt) {
                    crate::util::sprintf(&__(ctx, "Enlarged image %1$s of %2$s"), &[&i, &t])
                } else {
                    crate::util::sprintf(
                        &__(ctx, "Enlarged image %1$s of %2$s: %3$s"),
                        &[&i, &t, &to_php_string(&alt)],
                    )
                };
                let mut m = Map::new();
                m.insert(
                    wp_key.clone(),
                    json!({
                        "customAriaLabel": custom,
                        "triggerButtonAriaLabel": crate::util::sprintf(&__(ctx, "Enlarge %1$s of %2$s"), &[&i, &t]),
                        "order": lightbox_index,
                    }),
                );
                rf_html::interactivity::wp_interactivity_state(
                    ctx,
                    Some("core/image"),
                    Some(&json!({"metadata": Value::Object(m)})),
                );
                lightbox_index += 1;
            }
        }
        return p.get_updated_html();
    }
    updated_content
}

fn shuffle(v: &mut [String]) {
    for i in (1..v.len()).rev() {
        let j = rf_core::util::wp_rand(0, i as i64) as usize;
        v.swap(i, j.min(i));
    }
}

// ---------------------------------------------------------------------------------------
// core/cover

/// `render_block_core_cover( $attributes, $content )`.
pub fn render_block_core_cover(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    let mut content = content.to_string();
    if get_str(attributes, &["backgroundType"]) == "embed-video"
        && isset(attributes, &["url"])
        && not_empty(attributes, &["url"])
        && attributes["url"].is_string()
    {
        let url = get_str(attributes, &["url"]);
        if let Some(oembed_html) =
            rf_media::embed::wp_oembed_get(ctx, &url, &json!({})).filter(|h| !h.is_empty())
        {
            static SRC: Lazy<Regex> = Lazy::new(|| Regex::new(r#"src=["']([^"']+)["']"#).unwrap());
            if let Some(src) = SRC
                .captures(&oembed_html)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_string())
            {
                content = cover_embed_background(ctx, &content, &src);
            }
        }
        return content;
    }
    if get_str(attributes, &["backgroundType"]) != "image"
        || attributes.get("useFeaturedImage") == Some(&Value::Bool(false))
    {
        return content;
    }
    let object_position = if isset(attributes, &["focalPoint"]) {
        Some(format!(
            "{}% {}%",
            php_round_str(&json!(num(&attributes["focalPoint"]["x"]) * 100.0)),
            php_round_str(&json!(num(&attributes["focalPoint"]["y"]) * 100.0))
        ))
    } else {
        None
    };
    let has_parallax = attributes.get("hasParallax").is_some_and(truthy);
    let is_repeated = attributes.get("isRepeated").is_some_and(truthy);
    let image = if !(has_parallax || is_repeated) {
        let mut attr = Map::new();
        attr.insert("class".into(), json!("wp-block-cover__image-background"));
        attr.insert("data-object-fit".into(), json!("cover"));
        if let Some(op) = &object_position {
            attr.insert("data-object-position".into(), json!(op));
            attr.insert("style".into(), json!(format!("object-position:{op};")));
        }
        let size = get(attributes, &["sizeSlug"])
            .map(to_php_string)
            .unwrap_or_else(|| "post-thumbnail".into());
        get_the_post_thumbnail(ctx, 0, &size, &Value::Object(attr))
    } else {
        let size = get(attributes, &["sizeSlug"])
            .map(to_php_string)
            .unwrap_or_else(|| "full".into());
        let Some(current_featured_image) = get_the_post_thumbnail_url(ctx, 0, &size) else {
            return content;
        };
        let current_thumbnail_id = get_post_thumbnail_id(ctx, 0);
        let mut p = TagProcessor::new("<div></div>");
        p.next_tag(());
        let alt = rf_models::meta::get_post_meta(
            ctx,
            current_thumbnail_id.max(0) as u64,
            "_wp_attachment_image_alt",
            true,
        )
        .unwrap_or(Value::Null);
        let current_alt =
            crate::util::php_trim(&crate::util::strip_tags(&to_php_string(&alt))).to_string();
        if !current_alt.is_empty() && current_alt != "0" {
            p.set_attribute_ctx(ctx, "role", "img");
            p.set_attribute_ctx(ctx, "aria-label", current_alt.as_str());
        }
        p.add_class("wp-block-cover__image-background");
        p.add_class(&format!("wp-image-{current_thumbnail_id}"));
        if has_parallax {
            p.add_class("has-parallax");
        }
        if is_repeated {
            p.add_class("is-repeated");
        }
        let styles = format!(
            "background-position:{};background-image:url({});",
            object_position.as_deref().unwrap_or("50% 50%"),
            esc_url(ctx, &current_featured_image)
        );
        p.set_attribute_ctx(ctx, "style", styles);
        p.get_updated_html()
    };
    static INNER: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"<div\b[^>]+?wp-block-cover__inner-container[\s|"][^>]*?>"#).unwrap()
    });
    if let Some(m) = INNER.find(&content) {
        let offset = m.start();
        content = format!("{}{image}{}", &content[..offset], &content[offset..]);
    }
    content
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => rf_core::php::floatval(s),
        Value::Bool(true) => 1.0,
        _ => 0.0,
    }
}

fn cover_embed_background(ctx: &Ctx, content: &str, iframe_src: &str) -> String {
    let lower = iframe_src.to_lowercase();
    let provider = if lower.contains("youtube.com") || lower.contains("youtu.be") {
        Some("youtube")
    } else if lower.contains("vimeo.com") {
        Some("vimeo")
    } else if lower.contains("videopress.com") {
        Some("videopress")
    } else if lower.contains("wordpress.tv") {
        Some("wordpress-tv")
    } else {
        None
    };
    let mut iframe_src = iframe_src.to_string();
    let parsed = rf_formatting::url::wp_parse_url(&iframe_src);
    if let Some(parsed) = parsed.as_ref().filter(|p| p.host.is_some()) {
        let mut params: Map<String, Value> = match &parsed.query {
            Some(q) => match rf_core::http::parse_str(q) {
                Value::Object(m) => m,
                _ => Map::new(),
            },
            None => Map::new(),
        };
        let mut set = |k: &str, v: &str| {
            params.insert(k.into(), json!(v));
        };
        match provider {
            Some("youtube") => {
                for (k, v) in [
                    ("autoplay", "1"),
                    ("mute", "1"),
                    ("loop", "1"),
                    ("controls", "0"),
                    ("modestbranding", "1"),
                    ("playsinline", "1"),
                ] {
                    set(k, v);
                }
                let path = parsed.path.clone().unwrap_or_default();
                let video_id = path.split('/').next_back().unwrap_or("").to_string();
                if !video_id.is_empty() && video_id != "0" {
                    set("playlist", &video_id);
                }
            }
            Some("vimeo") => {
                for (k, v) in [
                    ("autoplay", "1"),
                    ("muted", "1"),
                    ("loop", "1"),
                    ("background", "1"),
                    ("controls", "0"),
                    ("transparent", "0"),
                ] {
                    set(k, v);
                }
            }
            Some("videopress") | Some("wordpress-tv") => {
                for (k, v) in [("autoplay", "1"), ("loop", "1"), ("muted", "1")] {
                    set(k, v);
                }
            }
            _ => {}
        }
        iframe_src = format!(
            "{}://{}",
            parsed.scheme.clone().unwrap_or_default(),
            parsed.host.clone().unwrap_or_default()
        );
        if let Some(p) = &parsed.path {
            iframe_src.push_str(p);
        }
        if !params.is_empty() {
            iframe_src.push('?');
            iframe_src.push_str(&rf_core::util::http_build_query_ex(
                &Value::Object(params),
                "&",
                true,
            ));
        }
    }
    let iframe_html = format!(
        "<div class=\"wp-block-cover__video-background wp-block-cover__embed-background\"><iframe src=\"{}\" title=\"Background video\" frameborder=\"0\" allow=\"autoplay; fullscreen\"></iframe></div>",
        esc_url(ctx, &iframe_src)
    );
    let mut p = TagProcessor::new(content);
    if p.next_tag(tq(Some("FIGURE"), Some("wp-block-embed"))) {
        static FIG: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"(?is)<figure\s+[^>]*\bwp-block-embed\b[^>]*>.*?</figure>").unwrap()
        });
        if let Some(m) = FIG.find(content) {
            return format!(
                "{}{iframe_html}{}",
                &content[..m.start()],
                &content[m.end()..]
            );
        }
    }
    content.to_string()
}

// ---------------------------------------------------------------------------------------
// core/file, core/video

/// `render_block_core_file( $attributes, $content )`.
pub fn render_block_core_file(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    if !not_empty(attributes, &["displayPreview"]) {
        return content.to_string();
    }
    crate::enqueue_script_module(ctx, "@wordpress/block-library/file/view");
    let mut p = TagProcessor::new(content);
    if p.next_tag(()) {
        p.set_attribute_ctx(ctx, "data-wp-interactive", "core/file");
    }
    if !p.next_tag("OBJECT") {
        return content.to_string();
    }
    p.set_attribute_ctx(ctx, "data-wp-bind--hidden", "!state.hasPdfPreview");
    p.set_attribute_ctx(ctx, "hidden", true);
    let filename = p.get_attribute("aria-label");
    let filename_s = match &filename {
        Some(rf_html::types::AttributeValue::True) | None => None,
        Some(a) => a.as_str().map(str::to_string),
    };
    let label = match filename_s.filter(|f| !f.is_empty() && f != "0" && f != "PDF embed") {
        Some(f) => crate::util::sprintf(&__(ctx, "Embed of %s."), &[&f]),
        None => __(ctx, "PDF embed"),
    };
    p.set_attribute_ctx(ctx, "aria-label", label);
    p.get_updated_html()
}

/// `render_block_core_video( $attributes, $content )`.
pub fn render_block_core_video(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    if !content.contains("<video") {
        return content.to_string();
    }
    let id = match attributes.get("id") {
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => n.as_i64().unwrap_or(0),
        _ => return content.to_string(),
    };
    if id <= 0 {
        return content.to_string();
    }
    if rf_models::posts::get_post_type(ctx, id as u64)
        .ok()
        .flatten()
        .as_deref()
        != Some("attachment")
    {
        return content.to_string();
    }
    let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, id as u64, false)
        .ok()
        .flatten();
    let (w, h) = match meta.as_ref().map(|m| (m.get("width"), m.get("height"))) {
        Some((Some(Value::Number(w)), Some(Value::Number(h)))) if w.is_i64() && h.is_i64() => {
            (w.as_i64().unwrap_or(0), h.as_i64().unwrap_or(0))
        }
        _ => return content.to_string(),
    };
    if !(w > 0 && h > 0) {
        return content.to_string();
    }
    let mut p = TagProcessor::new(content);
    if !p.next_tag(tq(Some("VIDEO"), None)) {
        return content.to_string();
    }
    p.set_attribute_ctx(ctx, "width", w.to_string());
    p.set_attribute_ctx(ctx, "height", h.to_string());
    let style = p.get_attribute_str("style").unwrap_or_default();
    p.set_attribute_ctx(ctx, "style", format!("aspect-ratio: {w} / {h};{style}"));
    p.get_updated_html()
}

// ---------------------------------------------------------------------------------------
// core/playlist, core/playlist-track

/// `render_block_core_playlist( $attributes, $content, $block )`.
pub fn render_block_core_playlist(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    block: &Block,
) -> String {
    let playlist_id = rf_core::util::wp_unique_id(ctx, "playlist-");
    let mut playlist_tracks: Vec<String> = Vec::new();
    let mut tracks_data = Map::new();
    let show_play_button_artwork = not_empty(attributes, &["showPlayButtonArtwork"]);
    let mut inner = block.inner_blocks.clone();
    for i in 0..inner.len() {
        let Some(ib) = inner.get(ctx, i) else {
            continue;
        };
        if ib.name.as_deref() != Some("core/playlist-track") {
            continue;
        }
        let ta = Value::Object(ib.attributes());
        if !not_empty(&ta, &["id"]) {
            continue;
        }
        let track_id = format!("track-{}", playlist_tracks.len());
        playlist_tracks.push(track_id.clone());
        let title = if not_empty(&ta, &["title"]) {
            get_str(&ta, &["title"])
        } else {
            __(ctx, "Unknown title")
        };
        let artist = get_str(&ta, &["artist"]);
        let album = get_str(&ta, &["album"]);
        let image = get_str(&ta, &["image"]);
        let image_alt = get_str(&ta, &["imageAlt"]);
        let url = get_str(&ta, &["src"]);
        let t = |s: &str| !s.is_empty() && s != "0";
        let aria_label = if t(&title) && t(&artist) && t(&album) {
            crate::util::sprintf(
                &_x(
                    ctx,
                    "%1$s by %2$s from the album %3$s",
                    "track title, artist name, album name",
                ),
                &[&title, &artist, &album],
            )
        } else {
            title.clone()
        };
        let strip = |s: &str| rf_formatting::text::wp_strip_all_tags(s, false);
        tracks_data.insert(
            track_id,
            json!({
                "url": esc_url(ctx, &url),
                "title": strip(&title),
                "artist": strip(&artist),
                "album": strip(&album),
                "image": esc_url(ctx, &image),
                "imageAlt": strip(&image_alt),
                "ariaLabel": strip(&aria_label),
            }),
        );
    }
    if playlist_tracks.is_empty() {
        return String::new();
    }
    crate::enqueue_script_module(ctx, "@wordpress/block-library/playlist/view");
    let mut pl = Map::new();
    pl.insert(
        playlist_id.clone(),
        json!({"tracks": Value::Object(tracks_data)}),
    );
    rf_html::interactivity::wp_interactivity_state(
        ctx,
        Some("core/playlist"),
        Some(&json!({"playlists": Value::Object(pl)})),
    );

    let label_play = rf_l10n::esc_attr__(ctx, "Play", "default");
    let label_pause = rf_l10n::esc_attr__(ctx, "Pause", "default");
    let label_seek = rf_l10n::esc_attr__(ctx, "Seek", "default");
    let label_seek_value = rf_l10n::esc_attr_x(
        ctx,
        "%1$s of %2$s",
        "audio current time of total duration",
        "default",
    );
    let mut attrs_html = String::new();
    for (key, data) in [
        ("waveformColor", "data-waveform-player-color"),
        ("waveformGradient", "data-waveform-player-gradient"),
        (
            "waveformBackgroundColor",
            "data-waveform-player-background-color",
        ),
        (
            "waveformBackgroundGradient",
            "data-waveform-player-background-gradient",
        ),
    ] {
        if not_empty(attributes, &[key]) {
            attrs_html.push_str(&format!(
                " {data}=\"{}\"",
                esc_attr(ctx, &get_str(attributes, &[key]))
            ));
        }
    }
    let html = format!(
        "<div class=\"wp-block-playlist__waveform-player\"{attrs_html}\n\t\tdata-wp-watch=\"callbacks.initWaveformPlayer\"\n\t\tdata-label-play=\"{label_play}\"\n\t\tdata-label-pause=\"{label_pause}\"\n\t\tdata-label-seek=\"{label_seek}\"\n\t\tdata-label-seek-value=\"{label_seek_value}\"\n\t></div>"
    );
    let waveform_style = get(attributes, &["waveformStyle"])
        .cloned()
        .unwrap_or(json!("bars"));
    let mut p = TagProcessor::new(content);
    if p.next_tag("figure") {
        insert_after_current_tag(&mut p, &html);
        p.set_attribute_ctx(ctx, "data-wp-interactive", "core/playlist");
        p.set_attribute_ctx(
            ctx,
            "data-wp-context",
            rf_core::util::wp_json_encode(&json!({
                "playlistId": playlist_id,
                "currentId": playlist_tracks[0],
                "isPlaying": false,
                "tracks": playlist_tracks,
                "waveformStyle": waveform_style,
                "showPlayButtonArtwork": show_play_button_artwork,
                "labelPauseTrack": __(ctx, "Pause"),
                "labelSelectTrack": __(ctx, "Play"),
            })),
        );
    }
    let mut track_index = 0usize;
    while p.next_tag(tq(None, Some("wp-block-playlist-track__button"))) {
        let Some(track_id) = playlist_tracks.get(track_index) else {
            break;
        };
        p.set_attribute_ctx(
            ctx,
            "data-wp-context",
            rf_core::util::wp_json_encode(&json!({"trackId": track_id})),
        );
        track_index += 1;
    }
    p.get_updated_html()
}

/// `render_block_core_playlist_track( $attributes, $content, $block )`.
pub fn render_block_core_playlist_track(
    ctx: &Ctx,
    attributes: &Value,
    _content: &str,
    block: &Block,
) -> String {
    if !not_empty(attributes, &["id"]) {
        return String::new();
    }
    let wrapper_attributes = wrapper(ctx, &[]);
    let show_images = block
        .context
        .get("showImages")
        .filter(|v| !v.is_null())
        .map(truthy)
        .unwrap_or(true);
    let artist = get_str(attributes, &["artist"]);
    let image = get_str(attributes, &["image"]);
    let alt = get_str(attributes, &["imageAlt"]);
    let length = get_str(attributes, &["length"]);
    let title = if not_empty(attributes, &["title"]) {
        get_str(attributes, &["title"])
    } else {
        __(ctx, "Unknown title")
    };
    let t = |s: &str| !s.is_empty() && s != "0";
    let mut html = format!("<li {wrapper_attributes}>");
    html.push_str("<button data-wp-on--click=\"actions.changeTrack\" data-wp-bind--aria-current=\"state.isCurrentTrack\" class=\"wp-block-playlist-track__button\">");
    if show_images && t(&image) {
        html.push_str(&format!(
            "<img class=\"wp-block-playlist-track__image\" src=\"{}\" alt=\"{}\" />",
            esc_url(ctx, &image),
            esc_attr(ctx, &alt)
        ));
    }
    html.push_str("<span class=\"wp-block-playlist-track__content\">");
    if t(&title) {
        html.push_str(&format!(
            "<span class=\"wp-block-playlist-track__title\">{}</span>",
            esc_html(ctx, &title)
        ));
    }
    if t(&artist) {
        html.push_str(&format!(
            "<span class=\"wp-block-playlist-track__artist\">{}</span>",
            esc_html(ctx, &artist)
        ));
    }
    html.push_str("</span>");
    if t(&length) {
        html.push_str("<span class=\"wp-block-playlist-track__length\">");
        html.push_str(&format!(
            "<span class=\"screen-reader-text\">{} </span>",
            rf_l10n::esc_html__(ctx, "Duration:", "default")
        ));
        html.push_str(&esc_html(ctx, &length));
        html.push_str("</span>");
    }
    html.push_str(
        "<span class=\"screen-reader-text\" data-wp-text=\"state.trackButtonActionLabel\">",
    );
    html.push_str(&rf_l10n::esc_html__(ctx, "Play", "default"));
    html.push_str("</span>");
    html.push_str("</button>");
    html.push_str("</li>");
    html
}

// ---------------------------------------------------------------------------------------
// core/media-text

/// `render_block_core_media_text( $attributes, $content )`.
pub fn render_block_core_media_text(
    ctx: &Ctx,
    attributes: &Value,
    content: &str,
    _block: &Block,
) -> String {
    if attributes.get("useFeaturedImage") == Some(&Value::Bool(false)) {
        return content.to_string();
    }
    let Some(current_featured_image) = get_the_post_thumbnail_url(ctx, 0, "post-thumbnail") else {
        return content.to_string();
    };
    let has_media_on_right = get_str(attributes, &["mediaPosition"]) == "right";
    let image_fill = attributes.get("imageFill").is_some_and(truthy);
    let focal_point = if isset(attributes, &["focalPoint"]) {
        format!(
            "{}% {}%",
            php_round_str(&json!(num(&attributes["focalPoint"]["x"]) * 100.0)),
            php_round_str(&json!(num(&attributes["focalPoint"]["y"]) * 100.0))
        )
    } else {
        "50% 50%".to_string()
    };
    let unique_id = format!(
        "wp-block-media-text__media-{}",
        rf_core::util::wp_unique_id(ctx, "")
    );

    let mut p = TagProcessor::new(content);
    while p.next_tag(tq(Some("div"), Some("wp-block-media-text"))) {
        if image_fill {
            p.remove_class("is-image-fill");
            p.add_class("is-image-fill-element");
        }
    }
    let content = p.get_updated_html();

    let mut mp = TagProcessor::new(content);
    let figure_query = tq(Some("figure"), Some("wp-block-media-text__media"));
    if has_media_on_right {
        while mp.next_tag(&figure_query) {
            mp.set_bookmark("last_figure");
        }
        if mp.has_bookmark("last_figure") {
            mp.seek("last_figure");
            mp.set_attribute_ctx(ctx, "id", unique_id.as_str());
        }
    } else if mp.next_tag(&figure_query) {
        mp.set_attribute_ctx(ctx, "id", unique_id.as_str());
    }
    let content = mp.get_updated_html();

    let media_size_slug = get(attributes, &["mediaSizeSlug"])
        .map(to_php_string)
        .unwrap_or_else(|| "full".into());
    let image_tag = "<img class=\"wp-block-media-text__featured_image\">";
    let re = Regex::new(&format!(
        r#"(<figure\s+id="{}"\s+class="wp-block-media-text__media"\s*>)"#,
        regex::escape(&unique_id)
    ))
    .ok();
    let content = match re {
        Some(re) => re
            .replace_all(&content, |c: &regex::Captures| {
                format!("{}{image_tag}", &c[1])
            })
            .into_owned(),
        None => content,
    };
    let mut ip = TagProcessor::new(content.clone());
    // `'id' => $unique_id` is not a supported query key: the first FIGURE matches.
    if ip.next_tag(tq(Some("figure"), None)) {
        ip.remove_attribute("id");
        if ip.next_tag(tq(Some("img"), Some("wp-block-media-text__featured_image"))) {
            ip.set_attribute_ctx(ctx, "src", esc_url(ctx, &current_featured_image));
            let thumb = get_post_thumbnail_id(ctx, 0);
            ip.set_attribute_ctx(
                ctx,
                "class",
                format!("wp-image-{thumb} size-{media_size_slug}"),
            );
            let alt = rf_models::meta::get_post_meta(
                ctx,
                thumb.max(0) as u64,
                "_wp_attachment_image_alt",
                true,
            )
            .unwrap_or(Value::Null);
            ip.set_attribute_ctx(
                ctx,
                "alt",
                crate::util::php_trim(&crate::util::strip_tags(&to_php_string(&alt))).to_string(),
            );
            if image_fill {
                ip.set_attribute_ctx(ctx, "style", format!("object-position:{focal_point};"));
            }
            return ip.get_updated_html();
        }
    }
    content
}

/// The border part of `get_block_core_avatar_border_attributes()` / `render_block_core_icon()`:
/// the `border` style-engine input built from the block attributes.
pub fn border_styles_from_attributes(attributes: &Value) -> Value {
    let mut border = Map::new();
    for key in ["radius", "style", "width"] {
        if isset(attributes, &["style", "border", key]) {
            border.insert(key.into(), attributes["style"]["border"][key].clone());
        }
    }
    let preset = if attributes
        .as_object()
        .is_some_and(|m| m.contains_key("borderColor"))
    {
        Some(format!(
            "var:preset|color|{}",
            to_php_string(&attributes["borderColor"])
        ))
    } else {
        None
    };
    let custom = get(attributes, &["style", "border", "color"])
        .cloned()
        .unwrap_or(Value::Null);
    border.insert(
        "color".into(),
        match preset.filter(|p| !p.is_empty() && p != "0") {
            Some(p) => json!(p),
            None => custom,
        },
    );
    for side in ["top", "right", "bottom", "left"] {
        let b = get(attributes, &["style", "border", side])
            .cloned()
            .unwrap_or(Value::Null);
        let g = |k: &str| b.get(k).cloned().unwrap_or(Value::Null);
        border.insert(
            side.into(),
            json!({"color": g("color"), "style": g("style"), "width": g("width")}),
        );
    }
    Value::Object(border)
}
