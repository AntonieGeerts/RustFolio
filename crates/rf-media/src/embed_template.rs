//! The embed iframe template: the template helpers of wp-includes/embed.php
//! (`enqueue_embed_scripts()`, `wp_enqueue_embed_styles()`, `print_embed_scripts()`,
//! `print_embed_comments_button()`, `print_embed_sharing_button()`,
//! `print_embed_sharing_dialog()`, `the_embed_site_title()`, `the_excerpt_embed()`, the
//! deprecated `print_embed_styles()`), and the theme-compat template parts used when the
//! active theme has no embed templates (wp-includes/theme-compat/embed.php,
//! header-embed.php, embed-content.php, embed-404.php, footer-embed.php).
//!
//! Every function echoes into `ctx` exactly like the PHP template. The front controller
//! (template loader, rf-frontend) runs the loop; [`embed_template`] is a convenience that
//! renders the complete theme-compat `embed.php` for a list of posts.

use crate::bridges::{current_post_id, get_permalink, get_the_title, is_404};
use crate::php;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action, has_filter_id, remove_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url};
use rf_l10n::{__, _n};
use std::path::Path;

fn read_core_file(ctx: &Ctx, rel: &str) -> String {
    let file = format!("{}wp-includes{rel}", rf_models::attachments::abspath(ctx));
    std::fs::read_to_string(Path::new(&file)).unwrap_or_default()
}

/// `capital_P_dangit( $text )` (outside the `the_title` / `wp_title` filters).
pub fn capital_p_dangit(ctx: &Ctx, text: &str) -> String {
    let current = rf_core::hooks::current_filter(ctx);
    if matches!(current.as_deref(), Some("the_title" | "wp_title")) {
        return text.replace("Wordpress", "WordPress");
    }
    let dblq = rf_l10n::_x(ctx, "&#8220;", "opening curly double quote", "default");
    let mut out = text.to_string();
    for p in [" ", "&#8216;", dblq.as_str(), ">", "("] {
        out = out.replace(&format!("{p}Wordpress"), &format!("{p}WordPress"));
    }
    out
}

/// `enqueue_embed_scripts()` — fires `enqueue_embed_scripts` (an `embed_head` action @1).
pub fn enqueue_embed_scripts(ctx: &Ctx) {
    do_action(ctx, "enqueue_embed_scripts", &[]);
}

/// `wp_enqueue_embed_styles()` (`embed_head` @9): unhooks `print_embed_styles` and enqueues
/// the inline `wp-embed-template` style instead.
pub fn wp_enqueue_embed_styles(ctx: &Ctx) {
    if has_filter_id(ctx, "embed_head", "print_embed_styles").is_none() {
        return;
    }
    remove_filter(ctx, "embed_head", "print_embed_styles", None);
    let suffix = rf_assets::env::wp_scripts_get_suffix(ctx, "");
    let handle = "wp-embed-template";
    rf_assets::styles::wp_register_style(ctx, handle, "", &[], Value::Bool(false), "all");
    rf_assets::styles::wp_add_inline_style(ctx, handle, &read_core_file(ctx, &format!("/css/wp-embed-template{suffix}.css")));
    rf_assets::styles::wp_enqueue_style_handle(ctx, handle);
}

/// `print_embed_styles()` (deprecated since 6.4.0; still hooked to `embed_head` for
/// back-compat and unhooked by [`wp_enqueue_embed_styles`]).
pub fn print_embed_styles(ctx: &Ctx) {
    tracing::debug!("print_embed_styles() is deprecated since version 6.4.0! Use wp_enqueue_embed_styles() instead.");
    let suffix = if ctx.cfg().constant_bool("SCRIPT_DEBUG", false) { "" } else { ".min" };
    let css = read_core_file(ctx, &format!("/css/wp-embed-template{suffix}.css"));
    ctx.echo(&format!("\t<style>\n\t\t{css}\t</style>\n\t"));
}

/// `print_embed_scripts()` (`embed_footer`): the inline `wp-embed-template` script.
pub fn print_embed_scripts(ctx: &Ctx) {
    let js_path = format!("/js/wp-embed-template{}.js", rf_assets::env::wp_scripts_get_suffix(ctx, ""));
    let js = read_core_file(ctx, &js_path);
    let url = rf_formatting::escape::esc_url_raw(ctx, &rf_core::links::includes_url(ctx, &js_path), None);
    // rf-assets' `wp_print_inline_script_tag()` echoes into its own buffer; echo into ctx.
    ctx.echo(&rf_assets::tags::wp_get_inline_script_tag(ctx, &format!("{}\n//# sourceURL={url}", js.trim()), Default::default()));
}

/// `get_comments_number( $post )` → the filtered count (string or int in PHP).
fn get_comments_number(ctx: &Ctx, post_id: u64) -> Value {
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten();
    let n = post.as_ref().map(|p| json!(p.comment_count.to_string())).unwrap_or(json!(0));
    let id = post.as_ref().map(|p| p.id).unwrap_or(0);
    apply_filters(ctx, "get_comments_number", n, &[json!(id)])
}

/// `get_comments_link( $post )`.
fn get_comments_link(ctx: &Ctx, post_id: u64) -> String {
    let hash = if truthy(&get_comments_number(ctx, post_id)) { "#comments" } else { "#respond" };
    let link = format!("{}{hash}", get_permalink(ctx, post_id));
    apply_filters_str(ctx, "get_comments_link", link, &[json!(post_id)])
}

/// `the_permalink()` → the escaped, `the_permalink`-filtered permalink of the current post.
fn the_permalink(ctx: &Ctx, post_id: u64) -> String {
    let post_v = rf_models::posts::get_post(ctx, post_id).ok().flatten().map(|p| p.to_value()).unwrap_or(Value::Null);
    let link = apply_filters_str(ctx, "the_permalink", get_permalink(ctx, post_id), &[post_v]);
    esc_url(ctx, &link)
}

/// `print_embed_comments_button()` (`embed_content_meta`).
pub fn print_embed_comments_button(ctx: &Ctx) {
    let post_id = current_post_id(ctx).unwrap_or(0);
    let count = get_comments_number(ctx, post_id);
    if is_404(ctx) || !(truthy(&count) || rf_models::comments::comments_open(ctx, post_id).unwrap_or(false)) {
        return;
    }
    let n = value_intval(&count);
    let text = php::sprintf(
        &_n(ctx, "%s <span class=\"screen-reader-text\">Comment</span>", "%s <span class=\"screen-reader-text\">Comments</span>", n, "default"),
        &[&rf_l10n::number::number_format_i18n(ctx, n as f64, 0)],
    );
    ctx.echo(&format!(
        "\t<div class=\"wp-embed-comments\">\n\t\t<a href=\"{}\" target=\"_top\">\n\t\t\t<span class=\"dashicons dashicons-admin-comments\"></span>\n\t\t\t{text}\t\t</a>\n\t</div>\n\t",
        esc_url(ctx, &get_comments_link(ctx, post_id))
    ));
}

/// `print_embed_sharing_button()` (`embed_content_meta`).
pub fn print_embed_sharing_button(ctx: &Ctx) {
    if is_404(ctx) {
        return;
    }
    ctx.echo(&format!(
        "\t<div class=\"wp-embed-share\">\n\t\t<button type=\"button\" class=\"wp-embed-share-dialog-open\" aria-label=\"{}\">\n\t\t\t<span class=\"dashicons dashicons-share\"></span>\n\t\t</button>\n\t</div>\n\t",
        esc_attr(ctx, &__(ctx, "Open sharing dialog", "default"))
    ));
}

/// `print_embed_sharing_dialog()` (`embed_footer`).
pub fn print_embed_sharing_dialog(ctx: &Ctx) {
    if is_404(ctx) {
        return;
    }
    let post_id = current_post_id(ctx).unwrap_or(0);
    let suffix = format!("{}-{}", if post_id == 0 { String::new() } else { post_id.to_string() }, rf_core::util::wp_rand(0, 4294967295));
    let tab_wp = format!("wp-embed-share-tab-wordpress-{suffix}");
    let tab_html = format!("wp-embed-share-tab-html-{suffix}");
    let desc_wp = format!("wp-embed-share-description-wordpress-{suffix}");
    let desc_html = format!("wp-embed-share-description-html-{suffix}");
    let t = |s: &str| __(ctx, s, "default");
    let embed_html = crate::embed::get_post_embed_html(ctx, 600, 400, post_id).unwrap_or_default();
    let mut o = String::new();
    o.push_str(&format!("\t<div class=\"wp-embed-share-dialog hidden\" role=\"dialog\" aria-label=\"{}\">\n", esc_attr(ctx, &t("Sharing options"))));
    o.push_str("\t\t<div class=\"wp-embed-share-dialog-content\">\n\t\t\t<div class=\"wp-embed-share-dialog-text\">\n\t\t\t\t<ul class=\"wp-embed-share-tabs\" role=\"tablist\">\n");
    o.push_str("\t\t\t\t\t<li class=\"wp-embed-share-tab-button wp-embed-share-tab-button-wordpress\" role=\"presentation\">\n");
    o.push_str(&format!(
        "\t\t\t\t\t\t<button type=\"button\" role=\"tab\" aria-controls=\"{tab_wp}\" aria-selected=\"true\" tabindex=\"0\">{}</button>\n",
        esc_html(ctx, &t("WordPress Embed"))
    ));
    o.push_str("\t\t\t\t\t</li>\n\t\t\t\t\t<li class=\"wp-embed-share-tab-button wp-embed-share-tab-button-html\" role=\"presentation\">\n");
    o.push_str(&format!(
        "\t\t\t\t\t\t<button type=\"button\" role=\"tab\" aria-controls=\"{tab_html}\" aria-selected=\"false\" tabindex=\"-1\">{}</button>\n",
        esc_html(ctx, &t("HTML Embed"))
    ));
    o.push_str("\t\t\t\t\t</li>\n\t\t\t\t</ul>\n");
    o.push_str(&format!("\t\t\t\t<div id=\"{tab_wp}\" class=\"wp-embed-share-tab\" role=\"tabpanel\" aria-hidden=\"false\">\n"));
    o.push_str(&format!(
        "\t\t\t\t\t<input type=\"text\" value=\"{}\" class=\"wp-embed-share-input\" aria-label=\"{}\" aria-describedby=\"{desc_wp}\" tabindex=\"0\" readonly/>\n\n",
        the_permalink(ctx, post_id),
        esc_attr(ctx, &t("URL"))
    ));
    o.push_str(&format!("\t\t\t\t\t<p class=\"wp-embed-share-description\" id=\"{desc_wp}\">\n"));
    o.push_str(&format!("\t\t\t\t\t\t{}\t\t\t\t\t</p>\n\t\t\t\t</div>\n", t("Copy and paste this URL into your WordPress site to embed")));
    o.push_str(&format!("\t\t\t\t<div id=\"{tab_html}\" class=\"wp-embed-share-tab\" role=\"tabpanel\" aria-hidden=\"true\">\n"));
    o.push_str(&format!(
        "\t\t\t\t\t<textarea class=\"wp-embed-share-input\" aria-label=\"{}\" aria-describedby=\"{desc_html}\" tabindex=\"0\" readonly>{}</textarea>\n\n",
        esc_attr(ctx, &t("HTML")),
        rf_formatting::escape::esc_textarea(ctx, &embed_html)
    ));
    o.push_str(&format!("\t\t\t\t\t<p class=\"wp-embed-share-description\" id=\"{desc_html}\">\n"));
    o.push_str(&format!("\t\t\t\t\t\t{}\t\t\t\t\t</p>\n\t\t\t\t</div>\n\t\t\t</div>\n\n", t("Copy and paste this code into your site to embed")));
    o.push_str(&format!(
        "\t\t\t<button type=\"button\" class=\"wp-embed-share-dialog-close\" aria-label=\"{}\">\n\t\t\t\t<span class=\"dashicons dashicons-no\"></span>\n\t\t\t</button>\n\t\t</div>\n\t</div>\n\t",
        esc_attr(ctx, &t("Close sharing dialog"))
    ));
    ctx.echo(&o);
}

/// `get_site_icon_url( $size, $url )` (general-template.php, single site): rf-models'
/// shared implementation.
pub fn get_site_icon_url(ctx: &Ctx, size: i64, url: &str) -> String {
    rf_models::attachments::get_site_icon_url(ctx, size, url)
}

/// `the_embed_site_title()`.
pub fn the_embed_site_title(ctx: &Ctx) {
    let fallback = rf_core::links::includes_url(ctx, "images/w-logo-gray-white-bg.svg");
    let icon = get_site_icon_url(ctx, 32, &fallback);
    let mut icon_img = String::new();
    if !icon.is_empty() {
        let icon2x = get_site_icon_url(ctx, 64, &fallback);
        let srcset = if !icon2x.is_empty() && icon != icon2x { format!(" srcset=\"{} 2x\"", esc_url(ctx, &icon2x)) } else { String::new() };
        icon_img = format!("<img src=\"{}\"{srcset} width=\"32\" height=\"32\" alt=\"\" class=\"wp-embed-site-icon\" />", esc_url(ctx, &icon));
    }
    let site_title = format!(
        "<a href=\"{}\" target=\"_top\">{icon_img}<span>{}</span></a>",
        esc_url(ctx, &rf_core::links::home_url(ctx, "")),
        esc_html(ctx, &rf_core::options::get_option_str(ctx, "blogname"))
    );
    let site_title = format!("<div class=\"wp-embed-site-title\">{site_title}</div>");
    ctx.echo(&apply_filters_str(ctx, "embed_site_title_html", site_title, &[]));
}

/// `the_excerpt_embed()`.
pub fn the_excerpt_embed(ctx: &Ctx) {
    let post_id = current_post_id(ctx).unwrap_or(0);
    let output = crate::bridges::get_the_excerpt(ctx, post_id);
    ctx.echo(&apply_filters_str(ctx, "the_excerpt_embed", output, &[]));
}

/// The classes of `get_post_class( $class, $post )` without query context (used when no
/// [`crate::MediaBridges::post_class`] is installed).
pub fn get_post_class_fallback(ctx: &Ctx, class: &[String], post_id: u64) -> Vec<String> {
    let mut classes: Vec<String> = class.iter().map(|c| esc_attr(ctx, c)).collect();
    let Ok(Some(post)) = rf_models::posts::get_post(ctx, post_id) else { return classes };
    classes.push(format!("post-{}", post.id));
    if !ctx.is_admin() {
        classes.push(post.post_type.clone());
    }
    classes.push(format!("type-{}", post.post_type));
    classes.push(format!("status-{}", post.post_status));
    if rf_models::post_types::post_type_supports(ctx, &post.post_type, "post-formats") {
        match rf_models::posts::formats::get_post_format(ctx, post.id).ok().flatten() {
            Some(f) if !f.is_empty() => classes.push(format!("format-{}", rf_formatting::sanitize::sanitize_html_class(ctx, &f, ""))),
            _ => classes.push("format-standard".into()),
        }
    }
    let pw_required = rf_models::posts::post_password_required(ctx, post.id).unwrap_or(false);
    if pw_required {
        classes.push("post-password-required".into());
    } else if !post.post_password.is_empty() {
        classes.push("post-password-protected".into());
    }
    if crate::bridges::current_theme_supports(ctx, "post-thumbnails", &[])
        && rf_models::attachments::has_post_thumbnail(ctx, post.id).unwrap_or(false)
        && !crate::bridges::is_attachment(ctx)
        && !pw_required
    {
        classes.push("has-post-thumbnail".into());
    }
    if rf_models::posts::is_sticky(ctx, post.id) && ctx.is_admin() {
        classes.push("status-sticky".into());
    }
    classes.push("hentry".into());
    let taxonomies = rf_models::taxonomies::get_taxonomies(ctx, &json!({"public": true}), "and");
    let taxonomies = apply_filters(
        ctx,
        "post_class_taxonomies",
        json!(taxonomies.iter().map(|t| (t.clone(), json!(t))).collect::<rf_core::Map<String, Value>>()),
        &[post.to_value(), json!(classes), json!(class)],
    );
    let list: Vec<String> = match &taxonomies {
        Value::Object(m) => m.values().map(to_php_string).collect(),
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        _ => Vec::new(),
    };
    for taxonomy in list {
        if !rf_models::taxonomies::is_object_in_taxonomy(ctx, &post.post_type, &taxonomy) {
            continue;
        }
        let Ok(Ok(Some(terms))) = rf_models::terms::get_the_terms(ctx, post.id, &taxonomy) else { continue };
        for term in terms {
            let mut term_class = rf_formatting::sanitize::sanitize_html_class(ctx, &term.slug, &term.term_id.to_string());
            if rf_core::php::is_numeric(&term_class) || term_class.trim_matches('-').is_empty() {
                term_class = term.term_id.to_string();
            }
            if taxonomy == "post_tag" {
                classes.push(format!("tag-{term_class}"));
            } else {
                classes.push(rf_formatting::sanitize::sanitize_html_class(ctx, &format!("{taxonomy}-{term_class}"), &format!("{taxonomy}-{}", term.term_id)));
            }
        }
    }
    let classes: Vec<String> = classes.iter().map(|c| esc_attr(ctx, c)).collect();
    let filtered = apply_filters(ctx, "post_class", json!(classes), &[json!(class), json!(post.id)]);
    let mut out: Vec<String> = Vec::new();
    for c in filtered.as_array().map(|a| a.iter().map(to_php_string).collect::<Vec<_>>()).unwrap_or_default() {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// The `get_body_class()` classes of an embed request without query context (used when no
/// [`crate::MediaBridges::body_class`] is installed): `single`/`page` singular classes for
/// the current post, `error404` otherwise, plus `logged-in`, filtered by `body_class`.
pub fn get_body_class_fallback(ctx: &Ctx) -> Vec<String> {
    let mut classes: Vec<String> = Vec::new();
    if rf_l10n::is_rtl(ctx) {
        classes.push("rtl".into());
    }
    match current_post_id(ctx).and_then(|id| rf_models::posts::get_post(ctx, id).ok().flatten()) {
        Some(post) if !is_404(ctx) => {
            let sanitize = |s: &str| rf_formatting::sanitize::sanitize_html_class(ctx, s, "");
            match post.post_type.as_str() {
                "page" => {
                    classes.push("page-template-default".into());
                    classes.push("page".into());
                    classes.push(format!("page-id-{}", post.id));
                }
                "attachment" => {
                    classes.push("attachment".into());
                    classes.push("single".into());
                    classes.push(format!("single-{}", sanitize(&post.post_type)));
                    classes.push(format!("postid-{}", post.id));
                    classes.push(format!("attachmentid-{}", post.id));
                    classes.push(format!("attachment-{}", post.post_mime_type.replace('/', "-")));
                }
                _ => {
                    classes.push("single".into());
                    classes.push(format!("single-{}", sanitize(&post.post_type)));
                    classes.push(format!("postid-{}", post.id));
                    if rf_models::post_types::post_type_supports(ctx, &post.post_type, "post-formats") {
                        match rf_models::posts::formats::get_post_format(ctx, post.id).ok().flatten() {
                            Some(f) if !f.is_empty() => classes.push(format!("single-format-{}", sanitize(&f))),
                            _ => classes.push("single-format-standard".into()),
                        }
                    }
                }
            }
        }
        _ => classes.push("error404".into()),
    }
    if ctx.current_user_id() > 0 {
        classes.push("logged-in".into());
    }
    let classes: Vec<String> = classes.iter().map(|c| esc_attr(ctx, c)).collect();
    let filtered = apply_filters(ctx, "body_class", json!(classes), &[json!([])]);
    let mut out: Vec<String> = Vec::new();
    for c in filtered.as_array().map(|a| a.iter().map(to_php_string).collect::<Vec<_>>()).unwrap_or_default() {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// wp-includes/theme-compat/header-embed.php (`get_header( 'embed' )` fallback). Sends the
/// `X-WP-embed: true` header.
pub fn header_embed(ctx: &Ctx) {
    ctx.header("X-WP-embed", "true");
    ctx.echo(&format!(
        "<!DOCTYPE html>\n<html {} class=\"no-js\">\n<head>\n\t<title>{}</title>\n\t<meta http-equiv=\"X-UA-Compatible\" content=\"IE=edge\">\n\t",
        crate::bridges::get_language_attributes(ctx),
        crate::bridges::wp_get_document_title(ctx)
    ));
    do_action(ctx, "embed_head", &[]);
    let body = crate::bridges::body_class(ctx).join(" ");
    ctx.echo(&format!("</head>\n<body class=\"{}\">\n", esc_attr(ctx, &body)));
}

/// wp-includes/theme-compat/footer-embed.php (`get_footer( 'embed' )` fallback).
pub fn footer_embed(ctx: &Ctx) {
    do_action(ctx, "embed_footer", &[]);
    ctx.echo("</body>\n</html>\n");
}

/// wp-includes/theme-compat/embed-content.php for the current post (in the loop).
pub fn embed_content(ctx: &Ctx) {
    let post_id = current_post_id(ctx).unwrap_or(0);
    let post = rf_models::posts::get_post(ctx, post_id).ok().flatten();
    let classes = crate::bridges::post_class(ctx, &["wp-embed".to_string()], post_id).join(" ");
    ctx.echo(&format!("\t<div class=\"{}\">\n\t\t", esc_attr(ctx, &classes)));
    let mut thumbnail_id: i64 = 0;
    if rf_models::attachments::has_post_thumbnail(ctx, post_id).unwrap_or(false) {
        thumbnail_id = rf_models::attachments::get_post_thumbnail_id(ctx, post_id).ok().flatten().unwrap_or(0);
    }
    if post.as_ref().is_some_and(|p| p.post_type == "attachment") && rf_models::attachments::wp_attachment_is_image(ctx, post_id).unwrap_or(false) {
        thumbnail_id = post_id as i64;
    }
    let thumbnail_id = value_intval(&apply_filters(ctx, "embed_thumbnail_id", json!(thumbnail_id), &[]));
    let mut shape = String::new();
    let mut image_size = Value::String("full".into());
    if thumbnail_id != 0 {
        let mut aspect = 1.0f64;
        let mut measurements = (1.0f64, 1.0f64);
        if let Ok(Some(meta)) = rf_models::attachments::wp_get_attachment_metadata(ctx, thumbnail_id.max(0) as u64, false)
            && let Some(Value::Object(sizes)) = meta.get("sizes")
        {
            for (size, data) in sizes {
                let w = data.get("width").map(php::floatval).unwrap_or(0.0);
                let h = data.get("height").map(php::floatval).unwrap_or(0.0);
                if h > 0.0 && w / h > aspect {
                    aspect = w / h;
                    measurements = (w, h);
                    image_size = json!(size);
                }
            }
        }
        image_size = apply_filters(ctx, "embed_thumbnail_image_size", image_size, &[json!(thumbnail_id)]);
        let s = if measurements.0 / measurements.1 >= 1.75 { "rectangular" } else { "square" };
        shape = apply_filters_str(ctx, "embed_thumbnail_image_shape", s.to_string(), &[json!(thumbnail_id)]);
    }
    let permalink = the_permalink(ctx, post_id);
    let image = |ctx: &Ctx| -> String {
        let size = crate::sizes::size_from_value(&image_size);
        crate::img::wp_get_attachment_image(ctx, thumbnail_id.max(0) as u64, &size, false, &json!("")).unwrap_or_default()
    };
    if thumbnail_id != 0 && shape == "rectangular" {
        ctx.echo(&format!(
            "\t\t\t<div class=\"wp-embed-featured-image rectangular\">\n\t\t\t\t<a href=\"{permalink}\" target=\"_top\">\n\t\t\t\t\t{}\t\t\t\t</a>\n\t\t\t</div>\n\t\t",
            image(ctx)
        ));
    }
    ctx.echo(&format!(
        "\n\t\t<p class=\"wp-embed-heading\">\n\t\t\t<a href=\"{permalink}\" target=\"_top\">\n\t\t\t\t{}\t\t\t</a>\n\t\t</p>\n\n\t\t",
        get_the_title(ctx, post_id)
    ));
    if thumbnail_id != 0 && shape == "square" {
        ctx.echo(&format!(
            "\t\t\t<div class=\"wp-embed-featured-image square\">\n\t\t\t\t<a href=\"{permalink}\" target=\"_top\">\n\t\t\t\t\t{}\t\t\t\t</a>\n\t\t\t</div>\n\t\t",
            image(ctx)
        ));
    }
    ctx.echo("\n\t\t<div class=\"wp-embed-excerpt\">");
    the_excerpt_embed(ctx);
    ctx.echo("</div>\n\n\t\t");
    do_action(ctx, "embed_content", &[]);
    ctx.echo("\n\t\t<div class=\"wp-embed-footer\">\n\t\t\t");
    the_embed_site_title(ctx);
    ctx.echo("\n\t\t\t<div class=\"wp-embed-meta\">\n\t\t\t\t");
    do_action(ctx, "embed_content_meta", &[]);
    ctx.echo("\t\t\t</div>\n\t\t</div>\n\t</div>\n");
}

/// wp-includes/theme-compat/embed-404.php.
pub fn embed_404(ctx: &Ctx) {
    let link = format!(
        "<strong><a href=\"{}\">{}</a></strong>",
        esc_url(ctx, &rf_core::links::home_url(ctx, "")),
        esc_html(ctx, &rf_core::options::get_option_str(ctx, "blogname"))
    );
    ctx.echo(&format!(
        "<div class=\"wp-embed\">\n\t<p class=\"wp-embed-heading\">{}</p>\n\n\t<div class=\"wp-embed-excerpt\">\n\t\t<p>\n\t\t\t{}\t\t</p>\n\t</div>\n\n\t",
        __(ctx, "Oops! That embed cannot be found.", "default"),
        php::sprintf(&__(ctx, "It looks like nothing was found at this location. Maybe try visiting %s directly?", "default"), &[&link])
    ));
    do_action(ctx, "embed_content", &[]);
    ctx.echo("\n\t<div class=\"wp-embed-footer\">\n\t\t");
    the_embed_site_title(ctx);
    ctx.echo("\t</div>\n</div>\n");
}

/// wp-includes/theme-compat/embed.php: header, then [`embed_content`] for each post of the
/// loop (or [`embed_404`] when there is none), then the footer. `posts` are the main
/// query's posts; each is made the current post (through [`crate::bridges::set_current_post`]
/// — integrators with an rf-query loop should drive the loop themselves and call the parts).
pub fn embed_template(ctx: &Ctx, posts: &[u64]) {
    header_embed(ctx);
    if posts.is_empty() {
        embed_404(ctx);
    } else {
        for id in posts {
            crate::bridges::set_current_post(ctx, Some(*id));
            embed_content(ctx);
        }
    }
    footer_embed(ctx);
}

pub(crate) fn register(b: &mut rf_core::AppBuilder) {
    let h = &mut b.hooks;
    h.add_action("embed_head", "enqueue_embed_scripts", 1, |ctx, _| enqueue_embed_scripts(ctx));
    h.add_action("embed_head", "wp_enqueue_embed_styles", 9, |ctx, _| wp_enqueue_embed_styles(ctx));
    h.add_action("embed_head", "print_embed_styles", 10, |ctx, _| print_embed_styles(ctx));
    h.add_action("embed_content_meta", "print_embed_comments_button", 10, |ctx, _| print_embed_comments_button(ctx));
    h.add_action("embed_content_meta", "print_embed_sharing_button", 10, |ctx, _| print_embed_sharing_button(ctx));
    h.add_action("embed_footer", "print_embed_sharing_dialog", 10, |ctx, _| print_embed_sharing_dialog(ctx));
    h.add_action("embed_footer", "print_embed_scripts", 10, |ctx, _| print_embed_scripts(ctx));
}
