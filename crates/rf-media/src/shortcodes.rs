//! Media shortcodes and attachment-list helpers from wp-includes/media.php:
//! `img_caption_shortcode()` (`[caption]` / `[wp_caption]`), `gallery_shortcode()`,
//! `wp_playlist_shortcode()` (+ `wp_underscore_playlist_templates()`,
//! `wp_playlist_scripts()`), `wp_audio_shortcode()`, `wp_video_shortcode()`,
//! `wp_mediaelement_fallback()`, `wp_get_attachment_id3_keys()`, `get_attached_media()`,
//! `get_media_embedded_in_content()`, `get_post_galleries()` & co,
//! `attachment_url_to_postid()`, adjacent image links, `get_attachment_taxonomies()`,
//! `get_taxonomies_for_attachments()`, `wpview_media_sandbox_styles()`, the personal-data
//! exporter, plus post-template.php `wp_get_attachment_link()` / `prepend_attachment()`.

use crate::bridges::{content_width, current_post_id, current_theme_supports, is_feed, with_state, wp_unique_prefixed_id};
use crate::img::wp_get_attachment_image;
use crate::php::{self, sprintf, wp_validate_boolean};
use crate::sizes::{size_from_value, size_to_value};
use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use rf_core::hooks::{apply_filters, did_action, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url, tag_escape};
use rf_formatting::shortcodes::{ShortcodeAttrs, do_shortcode, shortcode_atts};
use rf_l10n::{__, _x};
use rf_models::Post;
use rf_models::attachments::{ImageSize, get_attached_file, wp_get_attachment_metadata, wp_get_attachment_url};

fn s(v: &Value, k: &str) -> String {
    v.get(k).map(to_php_string).unwrap_or_default()
}

fn empty(v: &Value, k: &str) -> bool {
    !v.get(k).is_some_and(truthy)
}

fn get_post(ctx: &Ctx, id: u64) -> Option<Post> {
    if id == 0 {
        return None;
    }
    rf_models::posts::get_post(ctx, id).ok().flatten()
}

/// `wp_get_attachment_link( $post, $size, $permalink, $icon, $text, $attr )`. `post` 0 =
/// the current post; `size` `Named("none")` / `Named("")` = no image; `text` `None` =
/// `false`.
#[allow(clippy::too_many_arguments)]
pub fn wp_get_attachment_link(
    ctx: &Ctx,
    post: u64,
    size: &ImageSize,
    permalink: bool,
    icon: bool,
    text: Option<&str>,
    attr: &Value,
) -> RfResult<String> {
    let id = if post == 0 { current_post_id(ctx).unwrap_or(0) } else { post };
    let p = get_post(ctx, id);
    let url = match &p {
        Some(p) if p.post_type == "attachment" => wp_get_attachment_url(ctx, p.id)?,
        _ => None,
    };
    let (Some(p), Some(mut url)) = (p, url.filter(|u| !u.is_empty())) else {
        return Ok(__(ctx, "Missing Attachment", "default"));
    };
    if permalink {
        url = rf_models::posts::get_permalink(ctx, &p)?;
    }
    let no_size = matches!(size, ImageSize::Named(n) if n.is_empty() || n == "none" || n == "0");
    let mut link_text = match text.filter(|t| !t.is_empty() && *t != "0") {
        Some(t) => t.to_string(),
        None if !no_size => wp_get_attachment_image(ctx, p.id, size, icon, attr)?,
        None => String::new(),
    };
    if link_text.trim().is_empty() {
        link_text = p.post_title.clone();
    }
    if link_text.trim().is_empty() {
        let f = get_attached_file(ctx, p.id, false)?.unwrap_or_default();
        link_text = esc_html(ctx, &php::pathinfo_filename(&f));
    }
    let attributes = apply_filters(ctx, "wp_get_attachment_link_attributes", json!({"href": url}), &[json!(p.id)]);
    let mut la = String::new();
    if let Value::Object(m) = &attributes {
        for (name, value) in m {
            let v = to_php_string(value);
            let v = if name == "href" { esc_url(ctx, &v) } else { esc_attr(ctx, &v) };
            la.push_str(&format!(" {}='{v}'", esc_attr(ctx, name)));
        }
    }
    let html = format!("<a{la}>{link_text}</a>");
    Ok(to_php_string(&apply_filters(
        ctx,
        "wp_get_attachment_link",
        json!(html),
        &[json!(post), size_to_value(size), json!(permalink), json!(icon), text.map(Value::from).unwrap_or(Value::Bool(false)), attr.clone()],
    )))
}

/// `prepend_attachment( $content )` (the `the_content` filter for attachment pages).
pub fn prepend_attachment(ctx: &Ctx, content: &str) -> RfResult<String> {
    let Some(post) = current_post_id(ctx).and_then(|id| get_post(ctx, id)) else { return Ok(content.to_string()) };
    if post.post_type != "attachment" {
        return Ok(content.to_string());
    }
    let p = if rf_models::attachments::wp_attachment_is(ctx, "video", post.id)? {
        let meta = wp_get_attachment_metadata(ctx, post.id, false)?.unwrap_or_default();
        let mut atts = ShortcodeAttrs::new();
        atts.insert("src", wp_get_attachment_url(ctx, post.id)?.unwrap_or_default());
        let w = meta.get("width").map(value_intval).unwrap_or(0);
        let h = meta.get("height").map(value_intval).unwrap_or(0);
        if w != 0 && h != 0 {
            atts.insert("width", w.to_string());
            atts.insert("height", h.to_string());
        }
        if let Some(t) = rf_models::attachments::get_post_thumbnail_id(ctx, post.id)?.filter(|t| *t > 0) {
            atts.insert("poster", wp_get_attachment_url(ctx, t as u64)?.unwrap_or_default());
        }
        wp_video_shortcode(ctx, &atts, "")?.unwrap_or_default()
    } else if rf_models::attachments::wp_attachment_is(ctx, "audio", post.id)? {
        let mut atts = ShortcodeAttrs::new();
        atts.insert("src", wp_get_attachment_url(ctx, post.id)?.unwrap_or_default());
        wp_audio_shortcode(ctx, &atts, "")?.unwrap_or_default()
    } else {
        format!("<p class=\"attachment\">{}</p>", wp_get_attachment_link(ctx, 0, &ImageSize::Named("medium".into()), false, false, None, &json!(""))?)
    };
    let p = to_php_string(&apply_filters(ctx, "prepend_attachment", json!(p), &[]));
    Ok(format!("{p}\n{content}"))
}

/// `img_caption_shortcode( $attr, $content )`.
pub fn img_caption_shortcode(ctx: &Ctx, attr: &ShortcodeAttrs, content: &str) -> String {
    let mut attr = attr.clone();
    let mut content = content.to_string();
    static CAP: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?is)((?:<a [^>]+>\s*)?<img [^>]+>(?:\s*</a>)?)(.*)").unwrap());
    match attr.get("caption").map(str::to_string) {
        None => {
            if let Some(c) = CAP.captures(&content) {
                let (m1, m2) = (c[1].to_string(), c[2].trim().to_string());
                content = m1;
                attr.insert("caption", m2);
            }
        }
        Some(c) if c.contains('<') => {
            attr.insert("caption", rf_formatting::kses::wp_kses(ctx, &c, rf_formatting::kses::AllowedHtml::Context("post"), &[]));
        }
        _ => {}
    }
    let out = apply_filters(ctx, "img_caption_shortcode", json!(""), &[attr.to_value(), json!(content)]);
    if truthy(&out) {
        return to_php_string(&out);
    }
    let mut atts = shortcode_atts(
        ctx,
        &json!({"id": "", "caption_id": "", "align": "alignnone", "width": "", "caption": "", "class": ""}),
        &attr,
        "caption",
    );
    let width = value_intval(&atts["width"]);
    atts["width"] = json!(width);
    if width < 1 || empty(&atts, "caption") {
        return content;
    }
    let mut id = String::new();
    let mut caption_id = String::new();
    let mut describedby = String::new();
    let mut unique = String::new();
    let mut caption_id_value = String::new();
    static TAIL1: Lazy<Regex> = Lazy::new(|| Regex::new(r"-1$").unwrap());
    if !empty(&atts, "id") {
        let i = rf_formatting::sanitize::sanitize_html_class(ctx, &s(&atts, "id"), "");
        atts["id"] = json!(i);
        unique = TAIL1.replace(&wp_unique_prefixed_id(ctx, &format!("{i}-")), "").into_owned();
        id = format!("id=\"{}\" ", esc_attr(ctx, &unique));
    }
    if !empty(&atts, "caption_id") {
        let c = rf_formatting::sanitize::sanitize_html_class(ctx, &s(&atts, "caption_id"), "");
        atts["caption_id"] = json!(c);
        caption_id_value = TAIL1.replace(&wp_unique_prefixed_id(ctx, &format!("{c}-")), "").into_owned();
    } else if !unique.is_empty() && unique != "0" {
        caption_id_value = format!("caption-{}", unique.replace('_', "-"));
    }
    if !caption_id_value.is_empty() && caption_id_value != "0" {
        caption_id = format!("id=\"{}\" ", esc_attr(ctx, &caption_id_value));
        describedby = format!("aria-describedby=\"{}\" ", esc_attr(ctx, &caption_id_value));
    }
    let class = format!("wp-caption {} {}", s(&atts, "align"), s(&atts, "class")).trim().to_string();
    let html5 = current_theme_supports(ctx, "html5", &[json!("caption")]);
    let w = if html5 { width } else { 10 + width };
    let cw = apply_filters(ctx, "img_caption_shortcode_width", json!(w), &[atts.clone(), json!(content)]);
    let style = if truthy(&cw) { format!("style=\"width: {}px\" ", value_intval(&cw)) } else { String::new() };
    let caption = s(&atts, "caption");
    if html5 {
        format!(
            "<figure {id}{describedby}{style}class=\"{}\">{}<figcaption {caption_id}class=\"wp-caption-text\">{caption}</figcaption></figure>",
            esc_attr(ctx, &class),
            do_shortcode(ctx, &content, false)
        )
    } else {
        format!(
            "<div {id}{style}class=\"{}\">{}<p {caption_id}class=\"wp-caption-text\">{caption}</p></div>",
            esc_attr(ctx, &class),
            do_shortcode(ctx, &content, false).replace("<img ", &format!("<img {describedby}"))
        )
    }
}

fn attachments_query(ctx: &Ctx, atts: &Value, mime: &str, parent: u64) -> RfResult<(IndexMap<u64, Post>, Option<u64>)> {
    let mut args = json!({
        "post_status": "inherit", "post_type": "attachment", "post_mime_type": mime,
        "order": atts["order"].clone(), "orderby": atts["orderby"].clone(),
    });
    if !empty(atts, "include") {
        args["include"] = atts["include"].clone();
        let list = rf_models::posts::get_posts(ctx, &args)?;
        Ok((list.into_iter().map(|p| (p.id, p)).collect(), None))
    } else {
        args["post_parent"] = json!(parent);
        if !empty(atts, "exclude") {
            args["exclude"] = atts["exclude"].clone();
        }
        Ok((rf_models::posts::get_children(ctx, &args)?, Some(parent)))
    }
}

/// `gallery_shortcode( $attr )`.
pub fn gallery_shortcode(ctx: &Ctx, attr: &ShortcodeAttrs) -> RfResult<String> {
    let post_id = current_post_id(ctx).filter(|id| get_post(ctx, *id).is_some());
    let instance = with_state(ctx, |s| {
        s.gallery_instance += 1;
        s.gallery_instance
    });
    let mut attr = attr.clone();
    if attr.get("ids").is_some_and(|v| !v.is_empty() && v != "0") {
        if attr.get("orderby").is_none_or(|v| v.is_empty() || v == "0") {
            attr.insert("orderby", "post__in");
        }
        let ids = attr.get("ids").unwrap_or("").to_string();
        attr.insert("include", ids);
    }
    let out = apply_filters(ctx, "post_gallery", json!(""), &[attr.to_value(), json!(instance)]);
    if truthy(&out) {
        return Ok(to_php_string(&out));
    }
    let html5 = current_theme_supports(ctx, "html5", &[json!("gallery")]);
    let atts = shortcode_atts(
        ctx,
        &json!({
            "order": "ASC", "orderby": "menu_order ID", "id": post_id.unwrap_or(0),
            "itemtag": if html5 { "figure" } else { "dl" }, "icontag": if html5 { "div" } else { "dt" },
            "captiontag": if html5 { "figcaption" } else { "dd" }, "columns": 3, "size": "thumbnail",
            "include": "", "exclude": "", "link": "",
        }),
        &attr,
        "gallery",
    );
    let id = value_intval(&atts["id"]);
    let (attachments, parent) = attachments_query(ctx, &atts, "image", id.max(0) as u64)?;
    if let Some(pid) = parent.filter(|p| *p != 0) {
        match get_post(ctx, pid) {
            Some(pp) => {
                if (!rf_models::posts::is_post_publicly_viewable(ctx, pp.id)?
                    && !rf_models::capabilities::current_user_can(ctx, "read_post", &[json!(pp.id)]))
                    || rf_models::posts::post_password_required(ctx, pp.id)?
                {
                    return Ok(String::new());
                }
            }
            None => return Ok(String::new()),
        }
    }
    if attachments.is_empty() {
        return Ok(String::new());
    }
    let size = size_from_value(&atts["size"]);
    let link = s(&atts, "link");
    if is_feed(ctx) {
        let mut output = String::from("\n");
        for att_id in attachments.keys() {
            if !link.is_empty() && link != "0" {
                if link == "none" {
                    output.push_str(&wp_get_attachment_image(ctx, *att_id, &size, false, &attr.to_value())?);
                } else {
                    output.push_str(&wp_get_attachment_link(ctx, *att_id, &size, false, false, None, &json!(""))?);
                }
            } else {
                output.push_str(&wp_get_attachment_link(ctx, *att_id, &size, true, false, None, &json!(""))?);
            }
            output.push('\n');
        }
        return Ok(output);
    }
    let mut itemtag = tag_escape(ctx, &s(&atts, "itemtag"));
    let mut captiontag = tag_escape(ctx, &s(&atts, "captiontag"));
    let mut icontag = tag_escape(ctx, &s(&atts, "icontag"));
    let valid = rf_formatting::kses::wp_kses_allowed_html(ctx, "post");
    if valid.get(&itemtag).is_none() {
        itemtag = "dl".into();
    }
    if valid.get(&captiontag).is_none() {
        captiontag = "dd".into();
    }
    if valid.get(&icontag).is_none() {
        icontag = "dt".into();
    }
    let columns = value_intval(&atts["columns"]);
    let itemwidth = if columns > 0 { (100 / columns).to_string() } else { "100".into() };
    let float = if rf_l10n::is_rtl(ctx) { "right" } else { "left" };
    let selector = format!("gallery-{instance}");
    let mut gallery_style = String::new();
    if truthy(&apply_filters(ctx, "use_default_gallery_style", json!(!html5), &[])) {
        gallery_style = format!(
            "\n\t\t<style>\n\t\t\t#{selector} {{\n\t\t\t\tmargin: auto;\n\t\t\t}}\n\t\t\t#{selector} .gallery-item {{\n\t\t\t\tfloat: {float};\n\t\t\t\tmargin-top: 10px;\n\t\t\t\ttext-align: center;\n\t\t\t\twidth: {itemwidth}%;\n\t\t\t}}\n\t\t\t#{selector} img {{\n\t\t\t\tborder: 2px solid #cfcfcf;\n\t\t\t}}\n\t\t\t#{selector} .gallery-caption {{\n\t\t\t\tmargin-left: 0;\n\t\t\t}}\n\t\t\t/* see gallery_shortcode() in wp-includes/media.php */\n\t\t</style>\n\t\t"
        );
    }
    let size_class = rf_formatting::sanitize::sanitize_html_class(ctx, &crate::sizes::size_class(&size), "");
    let gallery_div = format!("<div id='{selector}' class='gallery galleryid-{id} gallery-columns-{columns} gallery-size-{size_class}'>");
    let mut output = to_php_string(&apply_filters(ctx, "gallery_style", json!(format!("{gallery_style}{gallery_div}")), &[]));
    let mut i = 0i64;
    for (aid, attachment) in &attachments {
        let a = if attachment.post_excerpt.trim().is_empty() { json!("") } else { json!({"aria-describedby": format!("{selector}-{aid}")}) };
        let image_output = if link == "file" {
            wp_get_attachment_link(ctx, *aid, &size, false, false, None, &a)?
        } else if link == "none" {
            wp_get_attachment_image(ctx, *aid, &size, false, &a)?
        } else {
            wp_get_attachment_link(ctx, *aid, &size, true, false, None, &a)?
        };
        let meta = wp_get_attachment_metadata(ctx, *aid, false)?.unwrap_or_default();
        let orientation = match (meta.get("height").filter(|v| !v.is_null()), meta.get("width").filter(|v| !v.is_null())) {
            (Some(h), Some(w)) => {
                if php::floatval(h) > php::floatval(w) {
                    "portrait"
                } else {
                    "landscape"
                }
            }
            _ => "",
        };
        output.push_str(&format!("<{itemtag} class='gallery-item'>"));
        output.push_str(&format!("\n\t\t\t<{icontag} class='gallery-icon {orientation}'>\n\t\t\t\t{image_output}\n\t\t\t</{icontag}>"));
        if !captiontag.is_empty() && !attachment.post_excerpt.trim().is_empty() {
            output.push_str(&format!(
                "\n\t\t\t\t<{captiontag} class='wp-caption-text gallery-caption' id='{selector}-{aid}'>\n\t\t\t\t{}\n\t\t\t\t</{captiontag}>",
                rf_formatting::texturize::wptexturize(ctx, &attachment.post_excerpt)
            ));
        }
        output.push_str(&format!("</{itemtag}>"));
        if !html5 && columns > 0 {
            i += 1;
            if i % columns == 0 {
                output.push_str("<br style=\"clear: both\" />");
            }
        }
    }
    if !html5 && columns > 0 && i % columns != 0 {
        output.push_str("\n\t\t\t<br style='clear: both' />");
    }
    output.push_str("\n\t\t</div>\n");
    Ok(output)
}

/// `wp_underscore_playlist_templates()` output.
pub fn wp_underscore_playlist_templates(ctx: &Ctx) -> String {
    let t = |x: &str| sprintf(&_x(ctx, "&#8220;%s&#8221;", "playlist item title", "default"), &[x]);
    format!(
        "<script type=\"text/html\" id=\"tmpl-wp-playlist-current-item\">\n\t<# if ( data.thumb && data.thumb.src ) {{ #>\n\t\t<img src=\"{{{{ data.thumb.src }}}}\" alt=\"\" />\n\t<# }} #>\n\t<div class=\"wp-playlist-caption\">\n\t\t<span class=\"wp-playlist-item-meta wp-playlist-item-title\">\n\t\t\t<# if ( data.meta.album || data.meta.artist ) {{ #>\n\t\t\t\t{}\t\t\t<# }} else {{ #>\n\t\t\t\t{{{{ data.title }}}}\n\t\t\t<# }} #>\n\t\t</span>\n\t\t<# if ( data.meta.album ) {{ #><span class=\"wp-playlist-item-meta wp-playlist-item-album\">{{{{ data.meta.album }}}}</span><# }} #>\n\t\t<# if ( data.meta.artist ) {{ #><span class=\"wp-playlist-item-meta wp-playlist-item-artist\">{{{{ data.meta.artist }}}}</span><# }} #>\n\t</div>\n</script>\n<script type=\"text/html\" id=\"tmpl-wp-playlist-item\">\n\t<div class=\"wp-playlist-item\">\n\t\t<a class=\"wp-playlist-caption\" href=\"{{{{ data.src }}}}\">\n\t\t\t{{{{ data.index ? ( data.index + '. ' ) : '' }}}}\n\t\t\t<# if ( data.caption ) {{ #>\n\t\t\t\t{{{{ data.caption }}}}\n\t\t\t<# }} else {{ #>\n\t\t\t\t<# if ( data.artists && data.meta.artist ) {{ #>\n\t\t\t\t\t<span class=\"wp-playlist-item-title\">\n\t\t\t\t\t\t{}\t\t\t\t\t</span>\n\t\t\t\t\t<span class=\"wp-playlist-item-artist\"> &mdash; {{{{ data.meta.artist }}}}</span>\n\t\t\t\t<# }} else {{ #>\n\t\t\t\t\t<span class=\"wp-playlist-item-title\">{{{{{{ data.title }}}}}}</span>\n\t\t\t\t<# }} #>\n\t\t\t<# }} #>\n\t\t</a>\n\t\t<# if ( data.meta.length_formatted ) {{ #>\n\t\t<div class=\"wp-playlist-item-length\">{{{{ data.meta.length_formatted }}}}</div>\n\t\t<# }} #>\n\t</div>\n</script>\n\t",
        t("{{ data.title }}"),
        t("{{{ data.title }}}")
    )
}

/// `wp_playlist_scripts( $type )` (the `wp_playlist_scripts` action).
pub fn wp_playlist_scripts(ctx: &Ctx) {
    rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-mediaelement");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-playlist");
    for hook in ["wp_footer", "admin_footer"] {
        rf_core::hooks::add_action(ctx, hook, "wp_underscore_playlist_templates", 0, |ctx, _| {
            let t = wp_underscore_playlist_templates(ctx);
            ctx.echo(&t);
        });
    }
}

/// `wp_get_attachment_id3_keys( $attachment, $context )`.
pub fn wp_get_attachment_id3_keys(ctx: &Ctx, attachment: &Value, context: &str) -> Map<String, Value> {
    let mut f = Map::new();
    f.insert("artist".into(), json!(__(ctx, "Artist", "default")));
    f.insert("album".into(), json!(__(ctx, "Album", "default")));
    if context == "display" {
        f.insert("genre".into(), json!(__(ctx, "Genre", "default")));
        f.insert("year".into(), json!(__(ctx, "Year", "default")));
        f.insert("length_formatted".into(), json!(_x(ctx, "Length", "video or audio", "default")));
    } else if context == "js" {
        f.insert("bitrate".into(), json!(__(ctx, "Bitrate", "default")));
        f.insert("bitrate_mode".into(), json!(__(ctx, "Bitrate Mode", "default")));
    }
    apply_filters(ctx, "wp_get_attachment_id3_keys", Value::Object(f), &[attachment.clone(), json!(context)]).as_object().cloned().unwrap_or_default()
}

/// `wp_playlist_shortcode( $attr )`.
pub fn wp_playlist_shortcode(ctx: &Ctx, attr: &ShortcodeAttrs) -> RfResult<String> {
    let post_id = current_post_id(ctx).filter(|id| get_post(ctx, *id).is_some());
    let instance = with_state(ctx, |s| {
        s.playlist_instance += 1;
        s.playlist_instance
    });
    let mut attr = attr.clone();
    if attr.get("ids").is_some_and(|v| !v.is_empty() && v != "0") {
        if attr.get("orderby").is_none_or(|v| v.is_empty() || v == "0") {
            attr.insert("orderby", "post__in");
        }
        let ids = attr.get("ids").unwrap_or("").to_string();
        attr.insert("include", ids);
    }
    let out = apply_filters(ctx, "post_playlist", json!(""), &[attr.to_value(), json!(instance)]);
    if truthy(&out) {
        return Ok(to_php_string(&out));
    }
    let mut atts = shortcode_atts(
        ctx,
        &json!({
            "type": "audio", "order": "ASC", "orderby": "menu_order ID", "id": post_id.unwrap_or(0),
            "include": "", "exclude": "", "style": "light", "tracklist": true, "tracknumbers": true,
            "images": true, "artists": true,
        }),
        &attr,
        "playlist",
    );
    let id = value_intval(&atts["id"]);
    if s(&atts, "type") != "audio" {
        atts["type"] = json!("video");
    }
    let ty = s(&atts, "type");
    let (attachments, parent) = attachments_query(ctx, &atts, &ty, id.max(0) as u64)?;
    if parent.is_some_and(|p| p != 0) {
        match get_post(ctx, id as u64) {
            Some(pp) => {
                if !rf_models::capabilities::current_user_can(ctx, "read_post", &[json!(pp.id)]) || rf_models::posts::post_password_required(ctx, pp.id)? {
                    return Ok(String::new());
                }
            }
            None => return Ok(String::new()),
        }
    }
    if attachments.is_empty() {
        return Ok(String::new());
    }
    if is_feed(ctx) {
        let mut output = String::from("\n");
        for aid in attachments.keys() {
            output.push_str(&wp_get_attachment_link(ctx, *aid, &ImageSize::Named("thumbnail".into()), false, false, None, &json!(""))?);
            output.push('\n');
        }
        return Ok(output);
    }
    let outer = 22i64;
    let (dw, dh) = (640i64, 360i64);
    let cw = content_width(ctx);
    let theme_width: i64 = if cw == 0 { dw } else { cw - outer };
    let mut theme_height: Value = if cw == 0 { json!(dh) } else { json!(php::round((dh * theme_width) as f64 / dw as f64)) };
    let mut data = Map::new();
    data.insert("type".into(), json!(ty));
    for k in ["tracklist", "tracknumbers", "images", "artists"] {
        data.insert(k.into(), json!(wp_validate_boolean(&atts[k])));
    }
    let mime_types = rf_models::posts::counts::wp_get_mime_types(ctx);
    let mut tracks = Vec::new();
    for attachment in attachments.values() {
        let url = wp_get_attachment_url(ctx, attachment.id)?.unwrap_or_default();
        let (_, ftype) = rf_models::posts::counts::wp_check_filetype(ctx, &url, Some(&mime_types));
        let mut track = Map::new();
        track.insert("src".into(), json!(url));
        track.insert("type".into(), ftype.map(Value::from).unwrap_or(Value::Bool(false)));
        track.insert("title".into(), json!(attachment.post_title));
        track.insert("caption".into(), json!(attachment.post_excerpt));
        track.insert("description".into(), json!(attachment.post_content));
        let mut tmeta = Map::new();
        let meta = wp_get_attachment_metadata(ctx, attachment.id, false)?.unwrap_or_default();
        let mut dims = None;
        if !meta.is_empty() {
            for key in wp_get_attachment_id3_keys(ctx, &attachment.to_value(), "display").keys() {
                if let Some(v) = meta.get(key).filter(|v| truthy(v)) {
                    tmeta.insert(key.clone(), v.clone());
                }
            }
            if ty == "video" {
                let (w, h) = match (meta.get("width").filter(|v| truthy(v)), meta.get("height").filter(|v| truthy(v))) {
                    (Some(w), Some(h)) => {
                        theme_height = json!(php::round(php::floatval(h) * theme_width as f64 / php::floatval(w)));
                        (w.clone(), h.clone())
                    }
                    _ => (json!(dw), json!(dh)),
                };
                dims = Some(json!({"original": {"width": w, "height": h}, "resized": {"width": theme_width, "height": theme_height}}));
            }
        }
        track.insert("meta".into(), if tmeta.is_empty() { json!([]) } else { Value::Object(tmeta) });
        if let Some(d) = dims {
            track.insert("dimensions".into(), d);
        }
        if truthy(&atts["images"]) {
            match rf_models::attachments::get_post_thumbnail_id(ctx, attachment.id)?.filter(|t| *t > 0) {
                Some(thumb) => {
                    if let Some((src, w, h, _)) = rf_models::attachments::wp_get_attachment_image_src(ctx, thumb as u64, &ImageSize::Named("full".into()))? {
                        track.insert("image".into(), json!({"src": src, "width": w, "height": h}));
                    }
                    if let Some((src, w, h, _)) = rf_models::attachments::wp_get_attachment_image_src(ctx, thumb as u64, &ImageSize::Named("thumbnail".into()))? {
                        track.insert("thumb".into(), json!({"src": src, "width": w, "height": h}));
                    }
                }
                None => {
                    let src = rf_models::attachments::wp_mime_type_icon(ctx, &attachment.id.to_string(), ".svg")?.map(Value::from).unwrap_or(Value::Bool(false));
                    let v = json!({"src": src, "width": 48, "height": 64});
                    track.insert("image".into(), v.clone());
                    track.insert("thumb".into(), v);
                }
            }
        }
        tracks.push(Value::Object(track));
    }
    data.insert("tracks".into(), Value::Array(tracks));
    let safe_type = esc_attr(ctx, &ty);
    let safe_style = esc_attr(ctx, &s(&atts, "style"));
    let mut out = String::new();
    ctx.ob_start();
    if !with_state(ctx, |s| s.playlist_loaded) {
        do_action(ctx, "wp_playlist_scripts", &[json!(ty), atts["style"].clone()]);
        with_state(ctx, |s| s.playlist_loaded = true);
    }
    out.push_str(&ctx.ob_get_clean().unwrap_or_default());
    out.push_str(&format!("<div class=\"wp-playlist wp-{safe_type}-playlist wp-playlist-{safe_style}\">\n\t"));
    if ty == "audio" {
        out.push_str("\t\t<div class=\"wp-playlist-current-item\"></div>\n\t");
    }
    let th = php::floatval(&theme_height) as i64;
    out.push_str(&format!("\t<{safe_type} controls=\"controls\" preload=\"none\" width=\"{theme_width}\"\n\t\t"));
    if safe_type == "video" {
        out.push_str(&format!(" height=\"{th}\""));
    }
    out.push_str(&format!("\t></{safe_type}>\n\t<div class=\"wp-playlist-next\"></div>\n\t<div class=\"wp-playlist-prev\"></div>\n\t<noscript>\n\t<ol>\n\t\t"));
    for aid in attachments.keys() {
        out.push_str(&format!("<li>{}</li>", wp_get_attachment_link(ctx, *aid, &ImageSize::Named("thumbnail".into()), false, false, None, &json!(""))?));
    }
    let js = rf_core::util::php_json_encode(&Value::Object(data), rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() });
    out.push_str(&format!("\t</ol>\n\t</noscript>\n\t<script type=\"application/json\" class=\"wp-playlist-script\">{js}</script>\n</div>\n\t"));
    Ok(out)
}

/// `wp_mediaelement_fallback( $url )`.
pub fn wp_mediaelement_fallback(ctx: &Ctx, url: &str) -> String {
    let u = esc_url(ctx, url);
    to_php_string(&apply_filters(ctx, "wp_mediaelement_fallback", json!(format!("<a href=\"{u}\">{u}</a>")), &[json!(url)]))
}

fn media_atts_html(ctx: &Ctx, html_atts: &[(&str, Value)], video: bool) -> String {
    let mut strings = Vec::new();
    for (name, value) in html_atts {
        if ["loop", "autoplay", "muted"].contains(name) && *value == Value::Bool(true) {
            strings.push(esc_attr(ctx, name));
        } else if *name == "preload" && truthy(value) {
            let v = to_php_string(value);
            if ["none", "metadata", "auto"].contains(&v.as_str()) {
                strings.push(format!("{}=\"{}\"", esc_attr(ctx, name), esc_attr(ctx, &v)));
            }
        } else if !video || truthy(value) {
            strings.push(format!("{}=\"{}\"", esc_attr(ctx, name), esc_attr(ctx, &to_php_string(value))));
        }
    }
    strings.join(" ")
}

fn ext_of(ctx: &Ctx, url: &str) -> (String, Option<String>) {
    let mimes = rf_models::posts::counts::wp_get_mime_types(ctx);
    let (ext, ty) = rf_models::posts::counts::wp_check_filetype(ctx, url, Some(&mimes));
    (ext.unwrap_or_default().to_lowercase(), ty)
}

/// `get_attached_media( $type, $post )`.
pub fn get_attached_media(ctx: &Ctx, ty: &str, post_id: u64) -> RfResult<IndexMap<u64, Post>> {
    let Some(post) = get_post(ctx, if post_id == 0 { current_post_id(ctx).unwrap_or(0) } else { post_id }) else {
        return Ok(IndexMap::new());
    };
    let args = json!({"post_parent": post.id, "post_type": "attachment", "post_mime_type": ty, "posts_per_page": -1, "orderby": "menu_order", "order": "ASC"});
    let args = apply_filters(ctx, "get_attached_media_args", args, &[json!(ty), post.to_value()]);
    let children = rf_models::posts::get_children(ctx, &args)?;
    if !rf_core::hooks::has_filter(ctx, "get_attached_media") {
        return Ok(children);
    }
    let v = apply_filters(ctx, "get_attached_media", json!(children.values().map(|p| p.to_value()).collect::<Vec<_>>()), &[json!(ty), post.to_value()]);
    let mut out = IndexMap::new();
    for item in v.as_array().cloned().unwrap_or_default() {
        let id = value_intval(item.get("ID").unwrap_or(&Value::Null)) as u64;
        if let Some(p) = get_post(ctx, id) {
            out.insert(id, p);
        }
    }
    Ok(out)
}

fn type_defaults(base: &[(&str, Value)], exts: &[String]) -> Value {
    let mut m = Map::new();
    for (k, v) in base {
        m.insert(k.to_string(), v.clone());
    }
    for e in exts {
        m.insert(e.clone(), json!(""));
    }
    Value::Object(m)
}

/// `wp_audio_shortcode( $attr, $content )` — `None` for PHP `null`.
pub fn wp_audio_shortcode(ctx: &Ctx, attr: &ShortcodeAttrs, content: &str) -> RfResult<Option<String>> {
    let post_id = current_post_id(ctx).filter(|id| get_post(ctx, *id).is_some()).unwrap_or(0);
    let instance = with_state(ctx, |s| {
        s.audio_instance += 1;
        s.audio_instance
    });
    let ov = apply_filters(ctx, "wp_audio_shortcode_override", json!(""), &[attr.to_value(), json!(content), json!(instance)]);
    if ov != json!("") {
        return Ok(Some(to_php_string(&ov)));
    }
    let mut audio: Value = Value::Null;
    let mut default_types = rf_models::attachments::wp_get_audio_extensions(ctx);
    let defaults = type_defaults(
        &[
            ("src", json!("")),
            ("loop", json!("")),
            ("autoplay", json!("")),
            ("muted", json!("false")),
            ("preload", json!("none")),
            ("class", json!("wp-audio-shortcode")),
            ("style", json!("width: 100%;")),
        ],
        &default_types,
    );
    let mut atts = shortcode_atts(ctx, &defaults, attr, "audio");
    let mut primary = false;
    if !empty(&atts, "src") {
        let src = s(&atts, "src");
        let (ext, _) = ext_of(ctx, &src);
        if !default_types.contains(&ext) {
            return Ok(Some(format!("<a class=\"wp-embedded-audio\" href=\"{}\">{}</a>", esc_url(ctx, &src), esc_html(ctx, &src))));
        }
        primary = true;
        default_types.insert(0, "src".into());
    } else {
        for ext in &default_types {
            if !empty(&atts, ext) && ext_of(ctx, &s(&atts, ext)).0 == *ext {
                primary = true;
            }
        }
    }
    if !primary {
        let audios = get_attached_media(ctx, "audio", post_id)?;
        let Some((_, first)) = audios.first() else { return Ok(None) };
        audio = first.to_value();
        let src = wp_get_attachment_url(ctx, first.id)?.unwrap_or_default();
        if src.is_empty() {
            return Ok(None);
        }
        atts["src"] = json!(src);
        default_types.insert(0, "src".into());
    }
    let library = to_php_string(&apply_filters(ctx, "wp_audio_shortcode_library", json!("mediaelement"), &[]));
    if library == "mediaelement" && did_action(ctx, "init") > 0 {
        rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-mediaelement");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-mediaelement");
    }
    atts["class"] = apply_filters(ctx, "wp_audio_shortcode_class", atts["class"].clone(), &[atts.clone()]);
    let mut html_atts: Vec<(&str, Value)> = vec![
        ("class", atts["class"].clone()),
        ("id", json!(format!("audio-{post_id}-{instance}"))),
        ("loop", json!(wp_validate_boolean(&atts["loop"]))),
        ("autoplay", json!(wp_validate_boolean(&atts["autoplay"]))),
        ("muted", json!(wp_validate_boolean(&atts["muted"]))),
        ("preload", atts["preload"].clone()),
        ("style", atts["style"].clone()),
    ];
    html_atts.retain(|(k, v)| !(["loop", "autoplay", "preload", "muted"].contains(k) && !truthy(v)));
    let mut html = format!("<audio {} controls=\"controls\">", media_atts_html(ctx, &html_atts, false));
    let mut fileurl = String::new();
    for fb in &default_types {
        if !empty(&atts, fb) {
            let v = s(&atts, fb);
            if fileurl.is_empty() {
                fileurl = v.clone();
            }
            let (_, ty) = ext_of(ctx, &v);
            let url = rf_core::util::add_query_arg(&[("_", Some(&instance.to_string()))], &v);
            html.push_str(&format!("<source type=\"{}\" src=\"{}\" />", ty.unwrap_or_default(), esc_url(ctx, &url)));
        }
    }
    if library == "mediaelement" {
        html.push_str(&wp_mediaelement_fallback(ctx, &fileurl));
    }
    html.push_str("</audio>");
    Ok(Some(to_php_string(&apply_filters(ctx, "wp_audio_shortcode", json!(html), &[atts, audio, json!(post_id), json!(library)]))))
}

/// `wp_video_shortcode( $attr, $content )` — `None` for PHP `null`.
pub fn wp_video_shortcode(ctx: &Ctx, attr: &ShortcodeAttrs, content: &str) -> RfResult<Option<String>> {
    let post_id = current_post_id(ctx).filter(|id| get_post(ctx, *id).is_some()).unwrap_or(0);
    let instance = with_state(ctx, |s| {
        s.video_instance += 1;
        s.video_instance
    });
    let ov = apply_filters(ctx, "wp_video_shortcode_override", json!(""), &[attr.to_value(), json!(content), json!(instance)]);
    if ov != json!("") {
        return Ok(Some(to_php_string(&ov)));
    }
    let mut video: Value = Value::Null;
    let mut default_types = rf_models::attachments::wp_get_video_extensions(ctx);
    let defaults = type_defaults(
        &[
            ("src", json!("")),
            ("poster", json!("")),
            ("loop", json!("")),
            ("autoplay", json!("")),
            ("muted", json!("false")),
            ("preload", json!("metadata")),
            ("width", json!(640)),
            ("height", json!(360)),
            ("class", json!("wp-video-shortcode")),
        ],
        &default_types,
    );
    let mut atts = shortcode_atts(ctx, &defaults, attr, "video");
    let aw = php::floatval(&atts["width"]);
    if ctx.is_admin() {
        if aw > 640.0 {
            atts["height"] = php::num_value(php::round(php::floatval(&atts["height"]) * 640.0 / aw));
            atts["width"] = json!(640);
        }
    } else {
        let cw = content_width(ctx);
        if cw != 0 && aw > cw as f64 {
            atts["height"] = php::num_value(php::round(php::floatval(&atts["height"]) * cw as f64 / aw));
            atts["width"] = json!(cw);
        }
    }
    static YT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^https?://(?:www\.)?(?:youtube\.com/watch|youtu\.be/)").unwrap());
    static VIMEO: Lazy<Regex> = Lazy::new(|| Regex::new(r"^https?://(.+\.)?vimeo\.com/.*").unwrap());
    let mut is_vimeo = false;
    let mut is_youtube = false;
    let mut primary = false;
    if !empty(&atts, "src") {
        let src = s(&atts, "src");
        is_vimeo = VIMEO.is_match(&src);
        is_youtube = YT.is_match(&src);
        if !is_youtube && !is_vimeo {
            let (ext, _) = ext_of(ctx, &src);
            if !default_types.contains(&ext) {
                return Ok(Some(format!("<a class=\"wp-embedded-video\" href=\"{}\">{}</a>", esc_url(ctx, &src), esc_html(ctx, &src))));
            }
        }
        if is_vimeo {
            rf_assets::scripts::wp_enqueue_script_handle(ctx, "mediaelement-vimeo");
        }
        primary = true;
        default_types.insert(0, "src".into());
    } else {
        for ext in &default_types {
            if !empty(&atts, ext) && ext_of(ctx, &s(&atts, ext)).0 == *ext {
                primary = true;
            }
        }
    }
    if !primary {
        let videos = get_attached_media(ctx, "video", post_id)?;
        let Some((_, first)) = videos.first() else { return Ok(None) };
        video = first.to_value();
        let src = wp_get_attachment_url(ctx, first.id)?.unwrap_or_default();
        if src.is_empty() {
            return Ok(None);
        }
        atts["src"] = json!(src);
        default_types.insert(0, "src".into());
    }
    let library = to_php_string(&apply_filters(ctx, "wp_video_shortcode_library", json!("mediaelement"), &[]));
    if library == "mediaelement" && did_action(ctx, "init") > 0 {
        rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-mediaelement");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-mediaelement");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "mediaelement-vimeo");
    }
    if library == "mediaelement" {
        if is_youtube {
            let src = rf_core::util::remove_query_arg(&["feature"], &s(&atts, "src"));
            atts["src"] = json!(rf_core::links::set_url_scheme(ctx, &src, Some("https")));
        } else if is_vimeo {
            let p = rf_formatting::url::parse_url(&s(&atts, "src")).unwrap_or_default();
            let vimeo_src = format!("https://{}{}", p.host.unwrap_or_default(), p.path.unwrap_or_default());
            let lp = if truthy(&atts["loop"]) { "1" } else { "0" };
            atts["src"] = json!(rf_core::util::add_query_arg(&[("loop", Some(lp))], &vimeo_src));
        }
    }
    atts["class"] = apply_filters(ctx, "wp_video_shortcode_class", atts["class"].clone(), &[atts.clone()]);
    let mut html_atts: Vec<(&str, Value)> = vec![
        ("class", atts["class"].clone()),
        ("id", json!(format!("video-{post_id}-{instance}"))),
        ("width", json!(value_intval(&atts["width"]).abs())),
        ("height", json!(value_intval(&atts["height"]).abs())),
        ("poster", json!(esc_url(ctx, &s(&atts, "poster")))),
        ("loop", json!(wp_validate_boolean(&atts["loop"]))),
        ("autoplay", json!(wp_validate_boolean(&atts["autoplay"]))),
        ("muted", json!(wp_validate_boolean(&atts["muted"]))),
        ("preload", atts["preload"].clone()),
    ];
    html_atts.retain(|(k, v)| !(["poster", "loop", "autoplay", "preload", "muted"].contains(k) && !truthy(v)));
    let mut html = format!("<video {} controls=\"controls\">", media_atts_html(ctx, &html_atts, true));
    let mut fileurl = String::new();
    for fb in &default_types {
        if !empty(&atts, fb) {
            let v = s(&atts, fb);
            if fileurl.is_empty() {
                fileurl = v.clone();
            }
            let ty = if fb == "src" && is_youtube {
                "video/youtube".to_string()
            } else if fb == "src" && is_vimeo {
                "video/vimeo".to_string()
            } else {
                ext_of(ctx, &v).1.unwrap_or_default()
            };
            let url = rf_core::util::add_query_arg(&[("_", Some(&instance.to_string()))], &v);
            html.push_str(&format!("<source type=\"{ty}\" src=\"{}\" />", esc_url(ctx, &url)));
        }
    }
    if !content.is_empty() && content != "0" {
        let c = if content.contains('\n') { content.replace("\r\n", "").replace(['\n', '\t'], "") } else { content.to_string() };
        html.push_str(c.trim());
    }
    if library == "mediaelement" {
        html.push_str(&wp_mediaelement_fallback(ctx, &fileurl));
    }
    html.push_str("</video>");
    let width_rule = if truthy(&atts["width"]) { format!("width: {}px;", value_intval(&atts["width"])) } else { String::new() };
    let output = format!("<div style=\"{width_rule}\" class=\"wp-video\">{html}</div>");
    Ok(Some(to_php_string(&apply_filters(ctx, "wp_video_shortcode", json!(output), &[atts, video, json!(post_id), json!(library)]))))
}

/// `get_adjacent_image_link( $prev, $size, $text )`.
pub fn get_adjacent_image_link(ctx: &Ctx, prev: bool, size: &ImageSize, text: Option<&str>) -> RfResult<String> {
    let Some(post) = current_post_id(ctx).and_then(|id| get_post(ctx, id)) else { return Ok(String::new()) };
    let attachments: Vec<Post> = rf_models::posts::get_children(
        ctx,
        &json!({"post_parent": post.post_parent, "post_status": "inherit", "post_type": "attachment", "post_mime_type": "image", "order": "ASC", "orderby": "menu_order ID"}),
    )?
    .into_values()
    .collect();
    let mut k: i64 = 0;
    for (i, a) in attachments.iter().enumerate() {
        k = i as i64;
        if a.id == post.id {
            break;
        }
    }
    let mut output = String::new();
    let mut attachment_id = 0;
    if !attachments.is_empty() {
        let k = if prev { k - 1 } else { k + 1 };
        if k >= 0
            && let Some(a) = attachments.get(k as usize)
        {
            attachment_id = a.id;
            let attr = json!({"alt": crate::bridges::get_the_title(ctx, a.id)});
            output = wp_get_attachment_link(ctx, a.id, size, true, false, text, &attr)?;
        }
    }
    let adjacent = if prev { "previous" } else { "next" };
    Ok(to_php_string(&apply_filters(
        ctx,
        &format!("{adjacent}_image_link"),
        json!(output),
        &[json!(attachment_id), size_to_value(size), text.map(Value::from).unwrap_or(Value::Bool(false))],
    )))
}

/// `get_previous_image_link( $size, $text )`.
pub fn get_previous_image_link(ctx: &Ctx, size: &ImageSize, text: Option<&str>) -> RfResult<String> {
    get_adjacent_image_link(ctx, true, size, text)
}

/// `get_next_image_link( $size, $text )`.
pub fn get_next_image_link(ctx: &Ctx, size: &ImageSize, text: Option<&str>) -> RfResult<String> {
    get_adjacent_image_link(ctx, false, size, text)
}

/// `get_attachment_taxonomies( $attachment, 'names' )`.
pub fn get_attachment_taxonomies(ctx: &Ctx, attachment: &Post) -> RfResult<Vec<String>> {
    let file = get_attached_file(ctx, attachment.id, false)?.unwrap_or_default();
    let filename = php::wp_basename(&file, "");
    let mut objects = vec!["attachment".to_string()];
    if let Some(i) = filename.rfind('.') {
        objects.push(format!("attachment:{}", &filename[i + 1..]));
    }
    if !attachment.post_mime_type.is_empty() {
        objects.push(format!("attachment:{}", attachment.post_mime_type));
        if attachment.post_mime_type.contains('/') {
            for t in attachment.post_mime_type.split('/') {
                if !t.is_empty() && t != "0" {
                    objects.push(format!("attachment:{t}"));
                }
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for o in &objects {
        for t in rf_models::taxonomies::get_object_taxonomies(ctx, &[o.as_str()]) {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    Ok(out)
}

/// `get_taxonomies_for_attachments( 'names' )`.
pub fn get_taxonomies_for_attachments(ctx: &Ctx) -> Vec<String> {
    let names = rf_models::taxonomies::get_taxonomies(ctx, &json!({}), "and");
    let mut out = Vec::new();
    for name in names {
        if let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &name)
            && t.object_type.iter().any(|o| o == "attachment" || o.starts_with("attachment:"))
        {
            out.push(name);
        }
    }
    out
}

/// `get_media_embedded_in_content( $content, $types )`.
pub fn get_media_embedded_in_content(ctx: &Ctx, content: &str, types: Option<&[&str]>) -> Vec<String> {
    let allowed = apply_filters(ctx, "media_embedded_in_content_allowed_types", json!(["audio", "video", "object", "embed", "iframe"]), &[]);
    let mut allowed: Vec<String> = allowed.as_array().map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
    if let Some(t) = types.filter(|t| !t.is_empty()) {
        allowed.retain(|a| t.contains(&a.as_str()));
    }
    let tags = allowed.join("|");
    let Some(re) = crate::oembed::cached_fancy_regex(&format!(r"<(?P<tag>{tags})[^<]*?(?:>[\s\S]*?<\/(?P=tag)>|\s*\/>)")) else { return Vec::new() };
    re.find_iter(content).filter_map(|m| m.ok()).map(|m| m.as_str().to_string()).collect()
}

fn find_srcs(html: &str) -> Vec<String> {
    static SRC: Lazy<fancy_regex::Regex> = Lazy::new(|| fancy_regex::Regex::new(r#"(?is)src=(['"])(.+?)\1"#).unwrap());
    SRC.captures_iter(html).filter_map(|c| c.ok()).filter_map(|c| c.get(2).map(|m| m.as_str().to_string())).collect()
}

/// `get_post_galleries( $post, $html )` — HTML strings (`html`) or `{..attrs, src}` arrays.
pub fn get_post_galleries(ctx: &Ctx, post_id: u64, html: bool) -> RfResult<Vec<Value>> {
    let Some(post) = get_post(ctx, post_id) else { return Ok(Vec::new()) };
    let content = post.post_content.clone();
    let has_block = rf_blocks::serialize::has_block("gallery", &content);
    if !rf_formatting::shortcodes::has_shortcode(ctx, &content, "gallery") && !has_block {
        return Ok(Vec::new());
    }
    let mut galleries: Vec<Value> = Vec::new();
    let tagnames = rf_formatting::shortcodes::shortcode_tag_names(ctx);
    for mut m in rf_formatting::shortcodes::find_shortcodes(&content, &tagnames) {
        if m.tag != "gallery" {
            continue;
        }
        let parsed = rf_formatting::shortcodes::shortcode_parse_atts(&m.attrs);
        if !parsed.contains("id") {
            m.attrs.push_str(&format!(" id=\"{}\"", post.id));
        }
        let gallery = rf_formatting::shortcodes::do_shortcode_tag(ctx, &m);
        if html {
            galleries.push(json!(gallery));
        } else {
            let mut srcs: Vec<String> = Vec::new();
            for s in find_srcs(&gallery) {
                if !srcs.contains(&s) {
                    srcs.push(s);
                }
            }
            let mut v = parsed.to_value();
            if !v.is_object() {
                v = json!({});
            }
            v["src"] = json!(srcs);
            galleries.push(v);
        }
    }
    if has_block {
        let mut blocks: std::collections::VecDeque<rf_blocks::parser::ParsedBlock> = rf_blocks::parser::parse_blocks(&content).into();
        while let Some(block) = blocks.pop_front() {
            let has_inner = !block.inner_blocks.is_empty();
            let Some(name) = block.block_name.clone() else { continue };
            if name != "core/gallery" {
                if has_inner {
                    blocks.extend(block.inner_blocks);
                }
                continue;
            }
            if has_inner && html {
                let parts: Vec<String> = block.inner_blocks.iter().map(|b| b.inner_html.clone()).collect();
                galleries.push(json!(format!("<figure>{}</figure>", parts.join(" "))));
                continue;
            }
            let mut srcs: Vec<String> = Vec::new();
            let collect = |ids: &[Value], srcs: &mut Vec<String>| -> RfResult<()> {
                for id in ids {
                    if let Some(url) = wp_get_attachment_url(ctx, value_intval(id).max(0) as u64)?
                        && !srcs.contains(&url)
                    {
                        srcs.push(url);
                    }
                }
                Ok(())
            };
            let join = |ids: &[Value]| ids.iter().map(to_php_string).collect::<Vec<_>>().join(",");
            if has_inner {
                let ids: Vec<Value> = block.inner_blocks.iter().map(|b| b.attrs.get("id").cloned().unwrap_or(Value::Null)).collect();
                collect(&ids, &mut srcs)?;
                galleries.push(json!({"ids": join(&ids), "src": srcs}));
                continue;
            }
            if html {
                galleries.push(json!(block.inner_html));
                continue;
            }
            let ids: Vec<Value> = block.attrs.get("ids").and_then(Value::as_array).cloned().unwrap_or_default();
            if !ids.is_empty() {
                collect(&ids, &mut srcs)?;
                galleries.push(json!({"ids": join(&ids), "src": srcs}));
                continue;
            }
            for s in find_srcs(&block.inner_html) {
                if !srcs.contains(&s) {
                    srcs.push(s);
                }
            }
            galleries.push(json!({"src": srcs}));
        }
    }
    let v = apply_filters(ctx, "get_post_galleries", Value::Array(galleries), &[post.to_value()]);
    Ok(match v {
        Value::Array(a) => a,
        Value::Object(o) => o.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    })
}

/// `get_post_gallery( $post, $html )` — `None` for `false`.
pub fn get_post_gallery(ctx: &Ctx, post_id: u64, html: bool) -> RfResult<Option<Value>> {
    let galleries = get_post_galleries(ctx, post_id, html)?;
    let first = galleries.first().cloned().unwrap_or(Value::Bool(false));
    let post_v = get_post(ctx, post_id).map(|p| p.to_value()).unwrap_or(json!(post_id));
    let v = apply_filters(ctx, "get_post_gallery", first, &[post_v, Value::Array(galleries)]);
    Ok(truthy(&v).then_some(v))
}

/// `get_post_galleries_images( $post )`.
pub fn get_post_galleries_images(ctx: &Ctx, post_id: u64) -> RfResult<Vec<Value>> {
    Ok(get_post_galleries(ctx, post_id, false)?.into_iter().map(|g| g.get("src").cloned().unwrap_or(Value::Null)).collect())
}

/// `get_post_gallery_images( $post )`.
pub fn get_post_gallery_images(ctx: &Ctx, post_id: u64) -> RfResult<Vec<Value>> {
    Ok(get_post_gallery(ctx, post_id, false)?.and_then(|g| g.get("src").and_then(Value::as_array).cloned()).unwrap_or_default())
}

/// `attachment_url_to_postid( $url )`.
pub fn attachment_url_to_postid(ctx: &Ctx, url: &str) -> RfResult<i64> {
    let pre = apply_filters(ctx, "pre_attachment_url_to_postid", Value::Null, &[json!(url)]);
    if !pre.is_null() {
        return Ok(value_intval(&pre));
    }
    let dir = rf_models::attachments::wp_get_upload_dir(ctx);
    let mut path = url.to_string();
    let site = rf_formatting::url::parse_url(&dir.url).unwrap_or_default();
    let img = rf_formatting::url::parse_url(&path).unwrap_or_default();
    if let Some(is) = &img.scheme
        && Some(is) != site.scheme.as_ref()
    {
        path = path.replace(is.as_str(), site.scheme.as_deref().unwrap_or(""));
    }
    let prefix = format!("{}/", dir.baseurl);
    if let Some(rest) = path.strip_prefix(&prefix) {
        path = rest.to_string();
    }
    let db = ctx.db();
    let table = db.postmeta();
    let rows = db.get_results(
        &format!("SELECT post_id, meta_value FROM {table} WHERE meta_key = '_wp_attached_file' AND meta_value = ?"),
        rf_core::db::params(&[path.clone()]),
    )?;
    let mut post_id: Value = Value::Null;
    if let Some(first) = rows.first() {
        post_id = json!(first.s("post_id"));
        if rows.len() > 1 {
            for r in &rows {
                if r.s("meta_value") == path {
                    post_id = json!(r.s("post_id"));
                    break;
                }
            }
        }
    }
    Ok(value_intval(&apply_filters(ctx, "attachment_url_to_postid", post_id, &[json!(url)])))
}

/// `wpview_media_sandbox_styles()`.
pub fn wpview_media_sandbox_styles(ctx: &Ctx) -> Vec<String> {
    let version = format!("ver={}", rf_core::WP_VERSION);
    vec![
        rf_core::links::includes_url(ctx, &format!("js/mediaelement/mediaelementplayer-legacy.min.css?{version}")),
        rf_core::links::includes_url(ctx, &format!("js/mediaelement/wp-mediaelement.css?{version}")),
    ]
}

/// `wp_register_media_personal_data_exporter( $exporters )`.
pub fn wp_register_media_personal_data_exporter(ctx: &Ctx, mut exporters: Value) -> Value {
    if !exporters.is_object() {
        exporters = json!({});
    }
    exporters["wordpress-media"] = json!({"exporter_friendly_name": __(ctx, "WordPress Media", "default"), "callback": "wp_media_personal_data_exporter"});
    exporters
}

/// `wp_media_personal_data_exporter( $email_address, $page )`.
pub fn wp_media_personal_data_exporter(ctx: &Ctx, email: &str, page: i64) -> RfResult<Value> {
    let number = 50i64;
    let Some(user) = rf_models::users::get_user_by(ctx, "email", email)? else {
        return Ok(json!({"data": [], "done": true}));
    };
    let args = json!({"author": user.id, "posts_per_page": number, "paged": page, "post_type": "attachment", "post_status": "any", "orderby": "ID", "order": "ASC"});
    let mut q = rf_models::posts::PostQuery::new(args.clone());
    let posts = q.get_posts(ctx)?;
    let mut data = Vec::new();
    for p in &posts {
        if let Some(url) = wp_get_attachment_url(ctx, p.id)? {
            data.push(json!({
                "group_id": "media", "group_label": __(ctx, "Media", "default"),
                "group_description": __(ctx, "User&#8217;s media data.", "default"),
                "item_id": format!("post-{}", p.id),
                "data": [{"name": __(ctx, "URL", "default"), "value": url}],
            }));
        }
    }
    let mut all = args.clone();
    all["posts_per_page"] = json!(-1);
    all["fields"] = json!("ids");
    all.as_object_mut().map(|m| m.shift_remove("paged"));
    let total = rf_models::posts::PostQuery::new(all).get_posts(ctx)?.len() as i64;
    let max_num_pages = (total + number - 1) / number;
    let done = max_num_pages <= page;
    Ok(json!({"data": data, "done": done}))
}

/// The `[caption]` / `[gallery]` / `[playlist]` / `[audio]` / `[video]` callbacks.
pub(crate) fn register(b: &mut rf_core::AppBuilder) {
    use rf_formatting::shortcodes::register_shortcode;
    for tag in ["wp_caption", "caption"] {
        register_shortcode(b, tag, |ctx, attr, content, _| img_caption_shortcode(ctx, attr, content.unwrap_or("")));
    }
    register_shortcode(b, "gallery", |ctx, attr, _, _| gallery_shortcode(ctx, attr).unwrap_or_default());
    register_shortcode(b, "playlist", |ctx, attr, _, _| wp_playlist_shortcode(ctx, attr).unwrap_or_default());
    register_shortcode(b, "audio", |ctx, attr, content, _| wp_audio_shortcode(ctx, attr, content.unwrap_or("")).ok().flatten().unwrap_or_default());
    register_shortcode(b, "video", |ctx, attr, content, _| wp_video_shortcode(ctx, attr, content.unwrap_or("")).ok().flatten().unwrap_or_default());
}

#[doc(hidden)]
pub fn _size_value(v: &Value) -> ImageSize {
    size_from_value(v)
}
