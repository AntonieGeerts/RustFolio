//! `WP_Widget_Media` (class-wp-widget-media.php) and its four subclasses
//! (`WP_Widget_Media_Audio`, `_Image`, `_Gallery`, `_Video`).

use crate::util::{__, _x, arg, esc_attr, esc_html, esc_url, get, json_hex_tag_unescaped_slashes, s, sprintf, t, widget_title};
use crate::widget::{WidgetImpl, WpWidget};
use rf_core::hooks::apply_filters;
use rf_core::php::{truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use std::rc::Rc;
use std::sync::Arc;

/// Which media widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Audio,
    Image,
    Gallery,
    Video,
}

impl MediaKind {
    pub fn id_base(self) -> &'static str {
        match self {
            MediaKind::Audio => "media_audio",
            MediaKind::Image => "media_image",
            MediaKind::Gallery => "media_gallery",
            MediaKind::Video => "media_video",
        }
    }
    pub fn class(self) -> &'static str {
        match self {
            MediaKind::Audio => "WP_Widget_Media_Audio",
            MediaKind::Image => "WP_Widget_Media_Image",
            MediaKind::Gallery => "WP_Widget_Media_Gallery",
            MediaKind::Video => "WP_Widget_Media_Video",
        }
    }
    pub fn mime_type(self) -> &'static str {
        match self {
            MediaKind::Audio => "audio",
            MediaKind::Image | MediaKind::Gallery => "image",
            MediaKind::Video => "video",
        }
    }
}

/// A media widget class.
pub struct Media {
    pub kind: MediaKind,
}

fn make(ctx: &Ctx, kind: MediaKind) -> WpWidget {
    let (name, description) = match kind {
        MediaKind::Audio => (__(ctx, "Audio"), __(ctx, "Displays an audio player.")),
        MediaKind::Image => (__(ctx, "Image"), __(ctx, "Displays an image.")),
        MediaKind::Gallery => (__(ctx, "Gallery"), __(ctx, "Displays an image gallery.")),
        MediaKind::Video => (__(ctx, "Video"), __(ctx, "Displays a video from the media library or from YouTube, Vimeo, or another provider.")),
    };
    let ops = rf_core::util::wp_parse_args(
        &json!({"description": description, "mime_type": kind.mime_type()}),
        &json!({"description": __(ctx, "A media item."), "customize_selective_refresh": true, "show_instance_in_rest": true, "mime_type": ""}),
    );
    WpWidget::new(kind.class(), kind.id_base(), &name, ops, json!({}), Arc::new(Media { kind }))
}

/// `new WP_Widget_Media_Audio()`.
pub fn new_audio(ctx: &Ctx) -> WpWidget {
    make(ctx, MediaKind::Audio)
}
/// `new WP_Widget_Media_Image()`.
pub fn new_image(ctx: &Ctx) -> WpWidget {
    make(ctx, MediaKind::Image)
}
/// `new WP_Widget_Media_Gallery()`.
pub fn new_gallery(ctx: &Ctx) -> WpWidget {
    make(ctx, MediaKind::Gallery)
}
/// `new WP_Widget_Media_Video()`.
pub fn new_video(ctx: &Ctx) -> WpWidget {
    make(ctx, MediaKind::Video)
}

/// The media widget of a widget object, if it is one.
pub fn media_of(w: &WpWidget) -> Option<MediaKind> {
    w.imp.as_any().and_then(|a| a.downcast_ref::<Media>()).map(|m| m.kind)
}

/// `WP_Widget_Media::get_l10n_defaults()` merged with the subclass labels (`$this->l10n`).
pub fn l10n(ctx: &Ctx, kind: MediaKind) -> Map<String, Value> {
    let upload = esc_url(ctx, &rf_core::links::admin_url(ctx, "upload.php"));
    let noop = |s: &str, p: &str| json!({"0": s, "1": p, "singular": s, "plural": p, "context": null, "domain": null});
    let mut m = Map::new();
    m.insert("no_media_selected".into(), json!(__(ctx, "No media selected")));
    m.insert("add_media".into(), json!(_x(ctx, "Add Media", "label for button in the media widget")));
    m.insert("replace_media".into(), json!(_x(ctx, "Replace Media", "label for button in the media widget; should preferably not be longer than ~13 characters long")));
    m.insert("edit_media".into(), json!(_x(ctx, "Edit Media", "label for button in the media widget; should preferably not be longer than ~13 characters long")));
    m.insert("add_to_widget".into(), json!(__(ctx, "Add to Widget")));
    m.insert("missing_attachment".into(), json!(sprintf(&__(ctx, "That file cannot be found. Check your <a href=\"%s\">media library</a> and make sure it was not deleted."), &[&upload])));
    m.insert("media_library_state_multi".into(), noop("Media Widget (%d)", "Media Widget (%d)"));
    m.insert("media_library_state_single".into(), json!(__(ctx, "Media Widget")));
    m.insert("unsupported_file_type".into(), json!(__(ctx, "Looks like this is not the correct kind of file. Please link to an appropriate file instead.")));
    let lb = |what: &str| format!("label for button in the {what} widget; should preferably not be longer than ~13 characters long");
    let missing = |text: &str| json!(sprintf(&__(ctx, text), &[&upload]));
    let sub: Vec<(&str, Value)> = match kind {
        MediaKind::Audio => vec![
            ("no_media_selected", json!(__(ctx, "No audio selected"))),
            ("add_media", json!(_x(ctx, "Add Audio", "label for button in the audio widget"))),
            ("replace_media", json!(_x(ctx, "Replace Audio", &lb("audio")))),
            ("edit_media", json!(_x(ctx, "Edit Audio", &lb("audio")))),
            ("missing_attachment", missing("That audio file cannot be found. Check your <a href=\"%s\">media library</a> and make sure it was not deleted.")),
            ("media_library_state_multi", noop("Audio Widget (%d)", "Audio Widget (%d)")),
            ("media_library_state_single", json!(__(ctx, "Audio Widget"))),
            ("unsupported_file_type", json!(__(ctx, "Looks like this is not the correct kind of file. Please link to an audio file instead."))),
        ],
        MediaKind::Image => vec![
            ("no_media_selected", json!(__(ctx, "No image selected"))),
            ("add_media", json!(_x(ctx, "Add Image", "label for button in the image widget"))),
            ("replace_media", json!(_x(ctx, "Replace Image", &lb("image")))),
            ("edit_media", json!(_x(ctx, "Edit Image", &lb("image")))),
            ("missing_attachment", missing("That image cannot be found. Check your <a href=\"%s\">media library</a> and make sure it was not deleted.")),
            ("media_library_state_multi", noop("Image Widget (%d)", "Image Widget (%d)")),
            ("media_library_state_single", json!(__(ctx, "Image Widget"))),
        ],
        MediaKind::Gallery => vec![
            ("no_media_selected", json!(__(ctx, "No images selected"))),
            ("add_media", json!(_x(ctx, "Add Images", "label for button in the gallery widget; should not be longer than ~13 characters long"))),
            ("replace_media", json!("")),
            ("edit_media", json!(_x(ctx, "Edit Gallery", "label for button in the gallery widget; should not be longer than ~13 characters long"))),
        ],
        MediaKind::Video => {
            let exts: Vec<String> = rf_models::attachments::wp_get_video_extensions(ctx);
            vec![
                ("no_media_selected", json!(__(ctx, "No video selected"))),
                ("add_media", json!(_x(ctx, "Add Video", "label for button in the video widget"))),
                ("replace_media", json!(_x(ctx, "Replace Video", &lb("video")))),
                ("edit_media", json!(_x(ctx, "Edit Video", &lb("video")))),
                ("missing_attachment", missing("That video cannot be found. Check your <a href=\"%s\">media library</a> and make sure it was not deleted.")),
                ("media_library_state_multi", noop("Video Widget (%d)", "Video Widget (%d)")),
                ("media_library_state_single", json!(__(ctx, "Video Widget"))),
                (
                    "unsupported_file_type",
                    json!(sprintf(
                        &__(ctx, "Sorry, the video at the supplied URL cannot be loaded. Please check that the URL is for a supported video file (%s) or stream (e.g. YouTube and Vimeo)."),
                        &[&format!("<code>.{}</code>", exts.join("</code>, <code>."))]
                    )),
                ),
            ]
        }
    };
    for (k, v) in sub {
        m.insert(k.into(), v);
    }
    m
}

fn field(pairs: &[(&str, Value)]) -> Value {
    Value::Object(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
}

/// `WP_Widget_Media::get_instance_schema()` (the shared part, through the
/// `widget_{$id_base}_instance_schema` filter).
fn base_schema(ctx: &Ctx, w: &WpWidget) -> Map<String, Value> {
    let schema = json!({
        "attachment_id": {"type": "integer", "default": 0, "minimum": 0, "description": __(ctx, "Attachment post ID"), "media_prop": "id"},
        "url": {"type": "string", "default": "", "format": "uri", "description": __(ctx, "URL to the media file")},
        "title": {"type": "string", "default": "", "sanitize_callback": "sanitize_text_field", "description": __(ctx, "Title for the widget"), "should_preview_update": false},
    });
    crate::util::to_map(&apply_filters(ctx, &format!("widget_{}_instance_schema", w.id_base), schema, &[w.to_value()]))
}

/// `get_instance_schema()` of a media widget.
pub fn get_instance_schema(ctx: &Ctx, w: &WpWidget, kind: MediaKind) -> Map<String, Value> {
    let mut schema = Map::new();
    let mut put = |k: &str, v: Value| {
        schema.insert(k.to_string(), v);
    };
    match kind {
        MediaKind::Audio | MediaKind::Video => {
            let video = kind == MediaKind::Video;
            if video {
                put("preload", field(&[("type", json!("string")), ("enum", json!(["none", "auto", "metadata"])), ("default", json!("metadata")), ("description", json!(__(ctx, "Preload"))), ("should_preview_update", json!(false))]));
                put("loop", field(&[("type", json!("boolean")), ("default", json!(false)), ("description", json!(__(ctx, "Loop"))), ("should_preview_update", json!(false))]));
                put(
                    "content",
                    field(&[
                        ("type", json!("string")),
                        ("default", json!("")),
                        ("sanitize_callback", json!("wp_kses_post")),
                        ("description", json!(__(ctx, "Tracks (subtitles, captions, descriptions, chapters, or metadata)"))),
                        ("should_preview_update", json!(false)),
                    ]),
                );
            } else {
                put("preload", field(&[("type", json!("string")), ("enum", json!(["none", "auto", "metadata"])), ("default", json!("none")), ("description", json!(__(ctx, "Preload")))]));
                put("loop", field(&[("type", json!("boolean")), ("default", json!(false)), ("description", json!(__(ctx, "Loop")))]));
            }
            let (exts, text) = if video {
                (rf_models::attachments::wp_get_video_extensions(ctx), "URL to the %s video source file")
            } else {
                (rf_models::attachments::wp_get_audio_extensions(ctx), "URL to the %s audio source file")
            };
            for ext in exts {
                put(&ext, field(&[("type", json!("string")), ("default", json!("")), ("format", json!("uri")), ("description", json!(sprintf(&__(ctx, text), &[&ext])))]));
            }
            schema.extend(base_schema(ctx, w));
            schema
        }
        MediaKind::Image => {
            let mut sizes = rf_models::attachments::get_intermediate_image_sizes(ctx);
            sizes.push("full".into());
            sizes.push("custom".into());
            put("size", field(&[("type", json!("string")), ("enum", json!(sizes)), ("default", json!("medium")), ("description", json!(__(ctx, "Size")))]));
            put("width", field(&[("type", json!("integer")), ("minimum", json!(0)), ("default", json!(0)), ("description", json!(__(ctx, "Width")))]));
            put("height", field(&[("type", json!("integer")), ("minimum", json!(0)), ("default", json!(0)), ("description", json!(__(ctx, "Height")))]));
            put("caption", field(&[("type", json!("string")), ("default", json!("")), ("sanitize_callback", json!("wp_kses_post")), ("description", json!(__(ctx, "Caption"))), ("should_preview_update", json!(false))]));
            put("alt", field(&[("type", json!("string")), ("default", json!("")), ("sanitize_callback", json!("sanitize_text_field")), ("description", json!(__(ctx, "Alternative Text")))]));
            put(
                "link_type",
                field(&[("type", json!("string")), ("enum", json!(["none", "file", "post", "custom"])), ("default", json!("custom")), ("media_prop", json!("link")), ("description", json!(__(ctx, "Link To"))), ("should_preview_update", json!(true))]),
            );
            put("link_url", field(&[("type", json!("string")), ("default", json!("")), ("format", json!("uri")), ("media_prop", json!("linkUrl")), ("description", json!(__(ctx, "URL"))), ("should_preview_update", json!(true))]));
            let token = json!("WP_Widget_Media::sanitize_token_list");
            put("image_classes", field(&[("type", json!("string")), ("default", json!("")), ("sanitize_callback", token.clone()), ("media_prop", json!("extraClasses")), ("description", json!(__(ctx, "Image CSS Class"))), ("should_preview_update", json!(false))]));
            put("link_classes", field(&[("type", json!("string")), ("default", json!("")), ("sanitize_callback", token.clone()), ("media_prop", json!("linkClassName")), ("should_preview_update", json!(false)), ("description", json!(__(ctx, "Link CSS Class")))]));
            put("link_rel", field(&[("type", json!("string")), ("default", json!("")), ("sanitize_callback", token), ("media_prop", json!("linkRel")), ("description", json!(__(ctx, "Link Rel"))), ("should_preview_update", json!(false))]));
            put("link_target_blank", field(&[("type", json!("boolean")), ("default", json!(false)), ("media_prop", json!("linkTargetBlank")), ("description", json!(__(ctx, "Open link in a new tab"))), ("should_preview_update", json!(false))]));
            put(
                "image_title",
                field(&[("type", json!("string")), ("default", json!("")), ("sanitize_callback", json!("sanitize_text_field")), ("media_prop", json!("title")), ("description", json!(__(ctx, "Image Title Attribute"))), ("should_preview_update", json!(false))]),
            );
            for (k, v) in base_schema(ctx, w) {
                schema.insert(k, v);
            }
            schema
        }
        MediaKind::Gallery => {
            let mut sizes = rf_models::attachments::get_intermediate_image_sizes(ctx);
            sizes.push("full".into());
            sizes.push("custom".into());
            let s = json!({
                "title": {"type": "string", "default": "", "sanitize_callback": "sanitize_text_field", "description": __(ctx, "Title for the widget"), "should_preview_update": false},
                "ids": {"type": "array", "items": {"type": "integer"}, "default": [], "sanitize_callback": "wp_parse_id_list"},
                "columns": {"type": "integer", "default": 3, "minimum": 1, "maximum": 9},
                "size": {"type": "string", "enum": sizes, "default": "thumbnail"},
                "link_type": {"type": "string", "enum": ["post", "file", "none"], "default": "post", "media_prop": "link", "should_preview_update": false},
                "orderby_random": {"type": "boolean", "default": false, "media_prop": "_orderbyRandom", "should_preview_update": false},
            });
            crate::util::to_map(&apply_filters(ctx, &format!("widget_{}_instance_schema", w.id_base), s, &[w.to_value()]))
        }
    }
}

/// `wp_list_pluck( $schema, 'default' )`.
fn defaults(schema: &Map<String, Value>) -> Map<String, Value> {
    schema.iter().filter_map(|(k, v)| v.get("default").map(|d| (k.clone(), d.clone()))).collect()
}

/// `array_merge( $a, $b )` of string-keyed arrays.
fn merge(mut a: Map<String, Value>, b: &Value) -> Map<String, Value> {
    for (k, v) in crate::util::to_map(b) {
        a.insert(k, v);
    }
    a
}

/// `WP_Widget_Media::sanitize_token_list( $tokens )`.
pub fn sanitize_token_list(ctx: &Ctx, tokens: &Value) -> String {
    let list: Vec<String> = match tokens {
        Value::String(sv) => crate::util::trim(sv).split(|c: char| c.is_ascii_whitespace() || c == '\x0B' || c == '\x0C').filter(|x| !x.is_empty()).map(String::from).collect(),
        other => crate::util::values(other).iter().map(s).collect(),
    };
    list.iter().map(|t| rf_formatting::sanitize::sanitize_html_class(ctx, t, "")).filter(|t| !t.is_empty() && t != "0").collect::<Vec<_>>().join(" ")
}

/// `WP_Widget_Media::is_attachment_with_mime_type( $attachment, $mime_type )`.
pub fn is_attachment_with_mime_type(ctx: &Ctx, attachment: &Value, mime_type: &str) -> Option<rf_models::Post> {
    if !truthy(attachment) {
        return None;
    }
    let id = value_intval(attachment);
    if id <= 0 {
        return None;
    }
    let post = rf_models::posts::get_post(ctx, id as u64).ok().flatten()?;
    if post.post_type != "attachment" {
        return None;
    }
    if rf_models::attachments::wp_attachment_is(ctx, mime_type, post.id).unwrap_or(false) { Some(post) } else { None }
}

fn post_type_of(ctx: &Ctx, id: i64) -> String {
    if id <= 0 {
        return String::new();
    }
    rf_models::posts::get_post(ctx, id as u64).ok().flatten().map(|p| p.post_type).unwrap_or_default()
}

/// `has_content( $instance )`.
fn has_content(ctx: &Ctx, kind: MediaKind, instance: &Value) -> bool {
    if kind == MediaKind::Gallery {
        if crate::util::not_empty(instance, "ids") {
            let ids = rf_models::posts::formatting::wp_parse_id_list(get(instance, "ids"));
            let _ = rf_models::posts::_prime_post_caches(ctx, &ids, false);
            return ids.iter().all(|id| post_type_of(ctx, *id as i64) == "attachment");
        }
        return false;
    }
    (truthy(get(instance, "attachment_id")) && post_type_of(ctx, value_intval(get(instance, "attachment_id"))) == "attachment") || truthy(get(instance, "url"))
}

fn shortcode_attrs(m: &Map<String, Value>) -> rf_formatting::shortcodes::ShortcodeAttrs {
    let mut a = rf_formatting::shortcodes::ShortcodeAttrs::new();
    for (k, v) in m {
        let sv = match v {
            Value::Array(_) | Value::Object(_) => crate::util::values(v).iter().map(s).collect::<Vec<_>>().join(","),
            other => s(other),
        };
        a.insert(k, sv);
    }
    a
}

/// `render_media( $instance )`.
pub fn render_media(ctx: &Ctx, w: &WpWidget, kind: MediaKind, instance: &Value) {
    let schema = get_instance_schema(ctx, w, kind);
    let mut inst = merge(defaults(&schema), instance);
    match kind {
        MediaKind::Gallery => {
            let mut atts = inst.clone();
            atts.insert("link".into(), inst["link_type"].clone());
            if truthy(&inst["orderby_random"]) {
                atts.insert("orderby".into(), json!("rand"));
            }
            ctx.echo(&rf_media::shortcodes::gallery_shortcode(ctx, &shortcode_attrs(&atts)).unwrap_or_default());
        }
        MediaKind::Audio | MediaKind::Video => {
            let attachment = is_attachment_with_mime_type(ctx, &inst["attachment_id"], kind.mime_type());
            let mut src = s(&inst["url"]);
            if let Some(a) = &attachment {
                src = rf_models::attachments::wp_get_attachment_url(ctx, a.id).ok().flatten().unwrap_or_default();
            }
            let mut atts = inst.clone();
            atts.insert("src".into(), json!(src));
            if kind == MediaKind::Audio {
                ctx.echo(&rf_media::shortcodes::wp_audio_shortcode(ctx, &shortcode_attrs(&atts), "").ok().flatten().unwrap_or_default());
                return;
            }
            if src.is_empty() || src == "0" {
                return;
            }
            static YT: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^https?://(?:www\.)?(?:youtube\.com/watch|youtu\.be/)").unwrap());
            static VIMEO: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^https?://(.+\.)?vimeo\.com/.*").unwrap());
            if attachment.is_some() || YT.is_match(&src) || VIMEO.is_match(&src) {
                rf_core::hooks::add_filter(ctx, "wp_video_shortcode", "WP_Widget_Media_Video::inject_video_max_width_style", 10, |_ctx, v, _| json!(super::text::inject_video_max_width_style(&s(&v))));
                let html = rf_media::shortcodes::wp_video_shortcode(ctx, &shortcode_attrs(&atts), &s(&inst["content"])).ok().flatten().unwrap_or_default();
                ctx.echo(&html);
                rf_core::hooks::remove_filter(ctx, "wp_video_shortcode", "WP_Widget_Media_Video::inject_video_max_width_style", Some(10));
            } else {
                let html = rf_media::embed::wp_oembed_get(ctx, &src, &json!({})).unwrap_or_default();
                ctx.echo(&super::text::inject_video_max_width_style(&html));
            }
        }
        MediaKind::Image => {
            if !inst.contains_key("size") || inst["size"].is_null() {
                inst.insert("size".into(), json!("thumbnail"));
            }
            let attachment = is_attachment_with_mime_type(ctx, &inst["attachment_id"], kind.mime_type());
            let caption;
            let width: Value;
            let mut image;
            if let Some(att) = &attachment {
                caption = if !inst.contains_key("caption") || inst["caption"].is_null() {
                    att.post_excerpt.clone()
                } else if !crate::util::trim(&s(&inst["caption"])).is_empty() && crate::util::trim(&s(&inst["caption"])) != "0" {
                    s(&inst["caption"])
                } else {
                    String::new()
                };
                let mut attrs = Map::new();
                attrs.insert("class".into(), json!(format!("image wp-image-{} {}", att.id, s(&inst["image_classes"]))));
                attrs.insert("style".into(), json!("max-width: 100%; height: auto;"));
                if truthy(&inst["image_title"]) {
                    attrs.insert("title".into(), inst["image_title"].clone());
                }
                if truthy(&inst["alt"]) {
                    attrs.insert("alt".into(), inst["alt"].clone());
                }
                let size_name = s(&inst["size"]);
                let mut named = rf_models::attachments::get_intermediate_image_sizes(ctx);
                named.push("full".into());
                let size = if size_name == "custom" || !named.contains(&size_name) {
                    width = inst["width"].clone();
                    rf_models::attachments::ImageSize::Dims(value_intval(&inst["width"]), value_intval(&inst["height"]))
                } else {
                    let meta = rf_models::attachments::wp_get_attachment_metadata(ctx, att.id, false).ok().flatten().unwrap_or_default();
                    let cs = rf_media::sizes::_wp_get_image_size_from_meta(&size_name, &meta);
                    width = json!(cs.map(|c| c.0).filter(|w| *w != 0).unwrap_or(0));
                    rf_models::attachments::ImageSize::Named(size_name.clone())
                };
                let size_label = match &size {
                    rf_models::attachments::ImageSize::Dims(_, _) => format!("{}x{}", s(&inst["width"]), s(&inst["height"])),
                    rf_models::attachments::ImageSize::Named(n) => n.clone(),
                };
                let cls = format!("{} attachment-{size_label} size-{size_label}", s(&attrs["class"]));
                attrs.insert("class".into(), json!(cls));
                image = rf_media::img::wp_get_attachment_image(ctx, att.id, &size, false, &Value::Object(attrs)).unwrap_or_default();
            } else {
                if !truthy(&inst["url"]) {
                    return;
                }
                inst.insert("size".into(), json!("custom"));
                caption = s(&inst["caption"]);
                width = inst["width"].clone();
                let classes = format!("image {}", s(&inst["image_classes"]));
                if inst["width"] == json!(0) {
                    inst.insert("width".into(), json!(""));
                }
                if inst["height"] == json!(0) {
                    inst.insert("height".into(), json!(""));
                }
                let mut attr = Map::new();
                attr.insert("class".into(), json!(classes));
                attr.insert("src".into(), inst["url"].clone());
                attr.insert("alt".into(), inst["alt"].clone());
                attr.insert("width".into(), inst["width"].clone());
                attr.insert("height".into(), inst["height"].clone());
                let lo = rf_media::img::wp_get_loading_optimization_attributes(ctx, "img", &Value::Object(attr.clone()), "widget_media_image");
                for (k, v) in crate::util::to_map(&lo) {
                    attr.insert(k, v);
                }
                image = String::from("<img");
                for (name, value) in &attr {
                    image.push_str(&format!(" {}=\"{}\"", name, esc_attr(ctx, &s(value))));
                }
                image.push_str(" />");
            }
            let link_type = s(&inst["link_type"]);
            let url = if link_type == "file" {
                match &attachment {
                    Some(a) => rf_models::attachments::wp_get_attachment_url(ctx, a.id).ok().flatten().unwrap_or_default(),
                    None => s(&inst["url"]),
                }
            } else if attachment.is_some() && link_type == "post" {
                rf_rewrite::links::get_attachment_link(ctx, rf_rewrite::links::PostArg::Id(attachment.as_ref().map(|a| a.id).unwrap_or(0)), false)
            } else if link_type == "custom" && truthy(&inst["link_url"]) {
                s(&inst["link_url"])
            } else {
                String::new()
            };
            if !url.is_empty() && url != "0" {
                let mut link = format!("<a href=\"{}\"", esc_url(ctx, &url));
                if truthy(&inst["link_classes"]) {
                    link.push_str(&format!(" class=\"{}\"", esc_attr(ctx, &s(&inst["link_classes"]))));
                }
                if truthy(&inst["link_rel"]) {
                    link.push_str(&format!(" rel=\"{}\"", esc_attr(ctx, &s(&inst["link_rel"]))));
                }
                if truthy(&inst["link_target_blank"]) {
                    link.push_str(" target=\"_blank\"");
                }
                link.push('>');
                link.push_str(&image);
                link.push_str("</a>");
                image = link;
            }
            if !caption.is_empty() && caption != "0" {
                let mut a = rf_formatting::shortcodes::ShortcodeAttrs::new();
                a.insert("width", s(&width));
                a.insert("caption", caption);
                image = rf_media::shortcodes::img_caption_shortcode(ctx, &a, &image);
            }
            ctx.echo(&image);
        }
    }
}

/// `WP_Widget_Media::display_media_state( $states, $post )`.
pub fn display_media_state(ctx: &Ctx, w: &WpWidget, kind: MediaKind, mut states: Vec<Value>, post_id: u64) -> Vec<Value> {
    let mut use_count = 0;
    for (_, instance) in w.get_settings(ctx) {
        if get(&instance, "attachment_id") == &json!(post_id) {
            use_count += 1;
        }
    }
    let l = l10n(ctx, kind);
    if use_count == 1 {
        states.push(l["media_library_state_single"].clone());
    } else if use_count > 0 {
        let multi = &l["media_library_state_multi"];
        let nooped = rf_l10n::l10n::_n_noop(&s(&multi["singular"]), &s(&multi["plural"]), None);
        let label = rf_l10n::l10n::translate_nooped_plural(ctx, &nooped, use_count, "default");
        states.push(json!(sprintf(&label, &[&rf_l10n::number::number_format_i18n(ctx, use_count as f64, 0)])));
    }
    states
}

/// `enqueue_admin_scripts()` of a media widget.
pub fn enqueue_admin_scripts(ctx: &Ctx, w: &WpWidget, kind: MediaKind) {
    let _ = rf_media::js::wp_enqueue_media(ctx, None);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "media-widgets");
    if kind == MediaKind::Audio {
        rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-mediaelement");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-mediaelement");
    }
    let handle = format!("{}-widget", w.id_base.replace('_', "-"));
    rf_assets::scripts::wp_enqueue_script_handle(ctx, &handle);
    let mut keys = vec!["type", "default", "enum", "minimum", "format", "media_prop", "should_preview_update"];
    if kind == MediaKind::Gallery {
        keys.push("items");
    }
    let mut exported = Map::new();
    for (f, fs) in get_instance_schema(ctx, w, kind) {
        let slice: Map<String, Value> = keys.iter().filter_map(|k| fs.get(*k).filter(|v| !v.is_null()).map(|v| (k.to_string(), v.clone()))).collect();
        exported.insert(f, crate::util::map_to_php(slice));
    }
    let id = json_hex_tag_unescaped_slashes(&json!(w.id_base));
    rf_assets::scripts::wp_add_inline_script(ctx, &handle, &format!("wp.mediaWidgets.modelConstructors[ {id} ].prototype.schema = {};", json_hex_tag_unescaped_slashes(&Value::Object(exported))), "after");
    let mime = json_hex_tag_unescaped_slashes(&json!(kind.mime_type()));
    let l = json_hex_tag_unescaped_slashes(&Value::Object(l10n(ctx, kind)));
    let js = if kind == MediaKind::Gallery {
        format!("\n\t\t\t\t\twp.mediaWidgets.controlConstructors[ {id} ].prototype.mime_type = {mime};\n\t\t\t\t\t_.extend( wp.mediaWidgets.controlConstructors[ {id} ].prototype.l10n, {l} );\n\t\t\t\t")
    } else {
        format!("\n\t\t\t\t\twp.mediaWidgets.controlConstructors[ {id} ].prototype.mime_type = {mime};\n\t\t\t\t\twp.mediaWidgets.controlConstructors[ {id} ].prototype.l10n = _.extend( {{}}, wp.mediaWidgets.controlConstructors[ {id} ].prototype.l10n, {l} );\n\t\t\t\t")
    };
    rf_assets::scripts::wp_add_inline_script(ctx, &handle, &js, "after");
}

/// `enqueue_preview_scripts()` of a media widget.
pub fn enqueue_preview_scripts(ctx: &Ctx, kind: MediaKind) {
    let lib = |tag: &str| s(&apply_filters(ctx, tag, json!("mediaelement"), &[])) == "mediaelement";
    match kind {
        MediaKind::Audio if lib("wp_audio_shortcode_library") => {
            rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-mediaelement");
            rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-mediaelement");
        }
        MediaKind::Video if lib("wp_video_shortcode_library") => {
            rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-mediaelement");
            rf_assets::scripts::wp_enqueue_script_handle(ctx, "mediaelement-vimeo");
            rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-mediaelement");
        }
        _ => {}
    }
}

fn notice(ctx: &Ctx, msg: &str, classes: &[&str]) {
    rf_formatting::notices::wp_admin_notice(ctx, msg, &json!({"type": "error", "additional_classes": classes}));
}

/// `render_control_template_scripts()` of a media widget.
pub fn render_control_template_scripts(ctx: &Ctx, w: &WpWidget, kind: MediaKind) {
    let l = l10n(ctx, kind);
    let ls = |k: &str| s(l.get(k).unwrap_or(&Value::Null));
    let idb = esc_attr(ctx, &w.id_base);
    ctx.echo(&t(
        "\t\t<script type=\"text/html\" id=\"tmpl-widget-media-@@-control\">\n\t\t\t<# var elementIdPrefix = 'el' + String( Math.random() ) + '_' #>\n\t\t\t<p>\n\t\t\t\t<label for=\"{{ elementIdPrefix }}title\">@@</label>\n\t\t\t\t<input id=\"{{ elementIdPrefix }}title\" type=\"text\" class=\"widefat title\">\n\t\t\t</p>\n\t\t\t<div class=\"media-widget-preview @@\">\n\t\t\t\t<div class=\"attachment-media-view\">\n\t\t\t\t\t<button type=\"button\" class=\"select-media button-add-media not-selected\">\n\t\t\t\t\t\t@@\t\t\t\t\t</button>\n\t\t\t\t</div>\n\t\t\t</div>\n\t\t\t<p class=\"media-widget-buttons\">\n\t\t\t\t<button type=\"button\" class=\"button edit-media selected\">\n\t\t\t\t\t@@\t\t\t\t</button>\n\t\t\t",
        &[&idb, &esc_html(ctx, &__(ctx, "Title:")), &idb, &esc_html(ctx, &ls("add_media")), &esc_html(ctx, &ls("edit_media"))],
    ));
    if !ls("replace_media").is_empty() {
        ctx.echo(&t("\t\t\t\t<button type=\"button\" class=\"button change-media select-media selected\">\n\t\t\t\t\t@@\t\t\t\t</button>\n\t\t\t", &[&esc_html(ctx, &ls("replace_media"))]));
    }
    ctx.echo("\t\t\t</p>\n\t\t\t<div class=\"media-widget-fields\">\n\t\t\t</div>\n\t\t</script>\n\t\t");
    let unknown = __(ctx, "Unable to preview media due to an unknown error.");
    match kind {
        MediaKind::Image => {
            ctx.echo(&t(
                "\t\t<script type=\"text/html\" id=\"tmpl-wp-media-widget-image-fields\">\n\t\t\t<# var elementIdPrefix = 'el' + String( Math.random() ) + '_'; #>\n\t\t\t<# if ( data.url ) { #>\n\t\t\t<p class=\"media-widget-image-link\">\n\t\t\t\t<label for=\"{{ elementIdPrefix }}linkUrl\">@@</label>\n\t\t\t\t<input id=\"{{ elementIdPrefix }}linkUrl\" type=\"text\" class=\"widefat link\" value=\"{{ data.link_url }}\" placeholder=\"https://\" pattern=\"((\\w+:)?\\/\\/\\w.*|\\w+:(?!\\/\\/$)|\\/|\\?|#).*\">\n\t\t\t</p>\n\t\t\t<# } #>\n\t\t</script>\n\t\t<script type=\"text/html\" id=\"tmpl-wp-media-widget-image-preview\">\n\t\t\t<# if ( data.error && 'missing_attachment' === data.error ) { #>\n\t\t\t\t",
                &[&esc_html(ctx, &__(ctx, "Link to:"))],
            ));
            notice(ctx, &ls("missing_attachment"), &["notice-alt", "notice-missing-attachment"]);
            ctx.echo("\t\t\t<# } else if ( data.error ) { #>\n\t\t\t\t");
            notice(ctx, &unknown, &["notice-alt"]);
            ctx.echo(&t(
                "\t\t\t<# } else if ( data.url ) { #>\n\t\t\t\t<img class=\"attachment-thumb\" src=\"{{ data.url }}\" draggable=\"false\" alt=\"{{ data.alt }}\"\n\t\t\t\t\t<# if ( ! data.alt && data.currentFilename ) { #>\n\t\t\t\t\t\taria-label=\"\n\t\t\t\t\t\t@@\t\t\t\t\t\t\"\n\t\t\t\t\t<# } #>\n\t\t\t\t/>\n\t\t\t<# } #>\n\t\t</script>\n\t\t",
                &[&esc_attr(ctx, &sprintf(&__(ctx, "The current image has no alternative text. The file name is: %s"), &["{{ data.currentFilename }}"]))],
            ));
        }
        MediaKind::Gallery => {
            ctx.echo(&t(
                "\t\t<script type=\"text/html\" id=\"tmpl-wp-media-widget-gallery-preview\">\n\t\t\t<#\n\t\t\tvar ids = _.filter( data.ids, function( id ) {\n\t\t\t\treturn ( id in data.attachments );\n\t\t\t} );\n\t\t\t#>\n\t\t\t<# if ( ids.length ) { #>\n\t\t\t\t<ul class=\"gallery media-widget-gallery-preview\" role=\"list\">\n\t\t\t\t\t<# _.each( ids, function( id, index ) { #>\n\t\t\t\t\t\t<# var attachment = data.attachments[ id ]; #>\n\t\t\t\t\t\t<# if ( index < 6 ) { #>\n\t\t\t\t\t\t\t<li class=\"gallery-item\">\n\t\t\t\t\t\t\t\t<div class=\"gallery-icon\">\n\t\t\t\t\t\t\t\t\t<img alt=\"{{ attachment.alt }}\"\n\t\t\t\t\t\t\t\t\t\t<# if ( index === 5 && data.ids.length > 6 ) { #> aria-hidden=\"true\" <# } #>\n\t\t\t\t\t\t\t\t\t\t<# if ( attachment.sizes.thumbnail ) { #>\n\t\t\t\t\t\t\t\t\t\t\tsrc=\"{{ attachment.sizes.thumbnail.url }}\" width=\"{{ attachment.sizes.thumbnail.width }}\" height=\"{{ attachment.sizes.thumbnail.height }}\"\n\t\t\t\t\t\t\t\t\t\t<# } else { #>\n\t\t\t\t\t\t\t\t\t\t\tsrc=\"{{ attachment.url }}\"\n\t\t\t\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t\t\t\t\t<# if ( ! attachment.alt && attachment.filename ) { #>\n\t\t\t\t\t\t\t\t\t\t\taria-label=\"\n\t\t\t\t\t\t\t\t\t\t\t@@\t\t\t\t\t\t\t\t\t\t\t\"\n\t\t\t\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t\t\t\t/>\n\t\t\t\t\t\t\t\t\t<# if ( index === 5 && data.ids.length > 6 ) { #>\n\t\t\t\t\t\t\t\t\t<div class=\"gallery-icon-placeholder\">\n\t\t\t\t\t\t\t\t\t\t<p class=\"gallery-icon-placeholder-text\" aria-label=\"\n\t\t\t\t\t\t\t\t\t\t@@\t\t\t\t\t\t\t\t\t\t\">+{{ data.ids.length - 5 }}</p>\n\t\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t\t\t<# } #>\n\t\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t\t</li>\n\t\t\t\t\t\t<# } #>\n\t\t\t\t\t<# } ); #>\n\t\t\t\t</ul>\n\t\t\t<# } else { #>\n\t\t\t\t<div class=\"attachment-media-view\">\n\t\t\t\t\t<button type=\"button\" class=\"placeholder button-add-media\">@@</button>\n\t\t\t\t</div>\n\t\t\t<# } #>\n\t\t</script>\n\t\t",
                &[
                    &esc_attr(ctx, &sprintf(&__(ctx, "The current image has no alternative text. The file name is: %s"), &["{{ attachment.filename }}"])),
                    &sprintf(&__(ctx, "Additional images added to this gallery: %s"), &["{{ data.ids.length - 5 }}"]),
                    &esc_html(ctx, &ls("add_media")),
                ],
            ));
        }
        MediaKind::Audio => {
            ctx.echo("\t\t<script type=\"text/html\" id=\"tmpl-wp-media-widget-audio-preview\">\n\t\t\t<# if ( data.error && 'missing_attachment' === data.error ) { #>\n\t\t\t\t");
            notice(ctx, &ls("missing_attachment"), &["notice-alt", "notice-missing-attachment"]);
            ctx.echo("\t\t\t<# } else if ( data.error ) { #>\n\t\t\t\t");
            notice(ctx, &unknown, &["notice-alt"]);
            ctx.echo("\t\t\t<# } else if ( data.model && data.model.src ) { #>\n\t\t\t\t");
            rf_media::templates::wp_underscore_audio_template(ctx);
            ctx.echo("\t\t\t<# } #>\n\t\t</script>\n\t\t");
        }
        MediaKind::Video => {
            ctx.echo("\t\t<script type=\"text/html\" id=\"tmpl-wp-media-widget-video-preview\">\n\t\t\t<# if ( data.error && 'missing_attachment' === data.error ) { #>\n\t\t\t\t");
            notice(ctx, &ls("missing_attachment"), &["notice-alt", "notice-missing-attachment"]);
            ctx.echo("\t\t\t<# } else if ( data.error && 'unsupported_file_type' === data.error ) { #>\n\t\t\t\t");
            notice(ctx, &ls("unsupported_file_type"), &["notice-alt", "notice-missing-attachment"]);
            ctx.echo("\t\t\t<# } else if ( data.error ) { #>\n\t\t\t\t");
            notice(ctx, &unknown, &["notice-alt"]);
            ctx.echo("\t\t\t<# } else if ( data.is_oembed && data.model.poster ) { #>\n\t\t\t\t<a href=\"{{ data.model.src }}\" target=\"_blank\" class=\"media-widget-video-link\">\n\t\t\t\t\t<img src=\"{{ data.model.poster }}\" />\n\t\t\t\t</a>\n\t\t\t<# } else if ( data.is_oembed ) { #>\n\t\t\t\t<a href=\"{{ data.model.src }}\" target=\"_blank\" class=\"media-widget-video-link no-poster\">\n\t\t\t\t\t<span class=\"dashicons dashicons-format-video\"></span>\n\t\t\t\t</a>\n\t\t\t<# } else if ( data.model.src ) { #>\n\t\t\t\t");
            rf_media::templates::wp_underscore_video_template(ctx);
            ctx.echo("\t\t\t<# } #>\n\t\t</script>\n\t\t");
        }
    }
}

impl WidgetImpl for Media {
    fn register_once(&self, ctx: &Ctx, w: &Rc<WpWidget>) {
        let kind = self.kind;
        let class = w.class.clone();
        let id_base = w.id_base.clone();
        let ib = id_base.clone();
        rf_core::hooks::add_action(ctx, "admin_print_scripts-widgets.php", &format!("{class}::enqueue_admin_scripts"), 10, move |ctx, _| {
            if let Some(w) = crate::widget::get_widget_object(ctx, &ib) {
                enqueue_admin_scripts(ctx, &w, kind);
            }
        });
        if w.is_preview(ctx) {
            rf_core::hooks::add_action(ctx, "wp_enqueue_scripts", &format!("{class}::enqueue_preview_scripts"), 10, move |ctx, _| enqueue_preview_scripts(ctx, kind));
        }
        let ib = id_base.clone();
        rf_core::hooks::add_action(ctx, "admin_footer-widgets.php", &format!("{class}::render_control_template_scripts"), 10, move |ctx, _| {
            if let Some(w) = crate::widget::get_widget_object(ctx, &ib) {
                render_control_template_scripts(ctx, &w, kind);
            }
        });
        rf_core::hooks::add_filter(ctx, "display_media_states", &format!("{class}::display_media_state"), 10, move |ctx, states, a| {
            let Some(w) = crate::widget::get_widget_object(ctx, &id_base) else {
                return states;
            };
            let post_id = match a.first() {
                Some(p) if truthy(p) => value_intval(get(p, "ID")).max(value_intval(p)).max(0) as u64,
                _ => rf_query::state::global_post(ctx).map(|p| p.id).unwrap_or(0),
            };
            json!(display_media_state(ctx, &w, kind, crate::util::values(&states), post_id))
        });
    }

    fn widget(&self, ctx: &Ctx, w: &WpWidget, args: &Map<String, Value>, instance: &Value) {
        let schema = get_instance_schema(ctx, w, self.kind);
        let instance = Value::Object(crate::util::parse_args(instance, &Value::Object(defaults(&schema))));
        if !has_content(ctx, self.kind, &instance) {
            return;
        }
        ctx.echo(&arg(args, "before_widget"));
        let title = widget_title(ctx, &s(get(&instance, "title")), &instance, &w.id_base);
        if truthy(&json!(title)) {
            ctx.echo(&format!("{}{}{}", arg(args, "before_title"), title, arg(args, "after_title")));
        }
        let instance = apply_filters(ctx, &format!("widget_{}_instance", w.id_base), instance, &[Value::Object(args.clone()), w.to_value()]);
        render_media(ctx, w, self.kind, &instance);
        ctx.echo(&arg(args, "after_widget"));
    }

    fn update(&self, ctx: &Ctx, w: &WpWidget, new: &Value, old: &Value) -> Value {
        let schema = get_instance_schema(ctx, w, self.kind);
        let new_m = crate::util::to_map(new);
        let mut old_m = crate::util::to_map(old);
        for (field, fs) in &schema {
            let Some(value) = new_m.get(field) else {
                continue;
            };
            let mut value = value.clone();
            if get(fs, "type") == &json!("boolean") && value == json!("") {
                value = json!(false);
            }
            if rf_rest::schema::rest_validate_value_from_schema(ctx, &value, fs, field).is_err() {
                continue;
            }
            let Ok(mut value) = rf_rest::schema::rest_sanitize_value_from_schema(ctx, &value, fs, field) else {
                continue;
            };
            match s(get(fs, "sanitize_callback")).as_str() {
                "sanitize_text_field" => value = json!(crate::util::sanitize_text_field(ctx, &s(&value))),
                "wp_kses_post" => value = json!(rf_formatting::kses::wp_kses_post(ctx, &s(&value))),
                "wp_parse_id_list" => value = json!(rf_models::posts::formatting::wp_parse_id_list(&value)),
                "WP_Widget_Media::sanitize_token_list" => value = json!(sanitize_token_list(ctx, &value)),
                _ => {}
            }
            old_m.insert(field.clone(), value);
        }
        Value::Object(old_m)
    }

    fn form(&self, ctx: &Ctx, w: &WpWidget, instance: &Value) -> Value {
        let schema = get_instance_schema(ctx, w, self.kind);
        let parsed = crate::util::parse_args(instance, &Value::Object(defaults(&schema)));
        let mut out = String::new();
        for name in schema.keys() {
            let Some(value) = parsed.get(name).filter(|v| !v.is_null()) else {
                continue;
            };
            let v = match value {
                Value::Array(_) | Value::Object(_) => crate::util::values(value).iter().map(s).collect::<Vec<_>>().join(","),
                other => s(other),
            };
            out.push_str(&t(
                "\t\t\t<input\n\t\t\t\ttype=\"hidden\"\n\t\t\t\tdata-property=\"@@\"\n\t\t\t\tclass=\"media-widget-instance-property\"\n\t\t\t\tname=\"@@\"\n\t\t\t\tid=\"@@\"\n\t\t\t\tvalue=\"@@\"\n\t\t\t/>\n\t\t\t",
                &[&esc_attr(ctx, name), &esc_attr(ctx, &w.get_field_name(name)), &esc_attr(ctx, &w.get_field_id(name)), &esc_attr(ctx, &v)],
            ));
        }
        ctx.echo(&out);
        Value::Null
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
