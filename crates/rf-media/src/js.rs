//! The media modal glue: `wp_prepare_attachment_for_js()`, `wp_enqueue_media()`,
//! `wp_plupload_default_settings()` (wp-includes/media.php) and the wp-admin helpers they
//! call when the admin includes are loaded (`get_compat_media_markup()`,
//! `get_media_states()`).

use crate::bridges::{current_theme_supports, get_edit_post_link, get_edit_user_link};
use crate::php;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, did_action, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_formatting::escape::{esc_attr, esc_html, esc_url_raw};
use rf_l10n::{__, _x};
use rf_models::Post;
use rf_models::attachments::{ImageSize, get_attached_file, wp_get_attachment_metadata, wp_get_attachment_url};
use rf_models::capabilities::current_user_can;
use rf_models::meta::get_post_meta;

fn get_post(ctx: &Ctx, id: u64) -> Option<Post> {
    rf_models::posts::get_post(ctx, id).ok().flatten()
}

fn strtotime_ms(s: &str) -> Value {
    match rf_l10n::strtotime(s, ctx_now()) {
        Some(t) => json!(t * 1000),
        None => json!(0),
    }
}

fn ctx_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// `get_theme_mod( $name, $default )` (theme_mods_{stylesheet} option + `theme_mod_{$name}`).
fn get_theme_mod(ctx: &Ctx, name: &str) -> Value {
    let stylesheet = rf_core::options::get_option_str(ctx, "stylesheet");
    let mods = rf_core::options::get_option(ctx, &format!("theme_mods_{stylesheet}"));
    let v = mods.get(name).cloned().unwrap_or(Value::Bool(false));
    apply_filters(ctx, &format!("theme_mod_{name}"), v, &[])
}

/// `wp_is_mobile()`.
pub fn wp_is_mobile(ctx: &Ctx) -> bool {
    let is_mobile = if let Some(h) = ctx.req.header("sec-ch-ua-mobile") {
        h == "?1"
    } else {
        let ua = ctx.req.user_agent();
        !ua.is_empty()
            && ["Mobile", "Android", "Silk/", "Kindle", "BlackBerry", "Opera Mini", "Opera Mobi"].iter().any(|n| ua.contains(n))
    };
    apply_filters_bool(ctx, "wp_is_mobile", is_mobile, &[])
}

/// `_device_can_upload()`.
pub fn _device_can_upload(ctx: &Ctx) -> bool {
    if !wp_is_mobile(ctx) {
        return true;
    }
    let ua = ctx.req.user_agent();
    if ua.contains("iPhone") || ua.contains("iPad") || ua.contains("iPod") {
        static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"OS ([\d_]+) like Mac OS X").unwrap());
        return RE.captures(ua).is_some_and(|c| {
            let major = c[1].split(['_', '.']).next().and_then(|m| m.parse::<i64>().ok()).unwrap_or(0);
            major >= 6
        });
    }
    true
}

/// `wp_get_attachment_thumb_url( $post_id )` — `None` for `false`.
pub fn wp_get_attachment_thumb_url(ctx: &Ctx, post_id: u64) -> RfResult<Option<String>> {
    let url = rf_models::attachments::wp_get_attachment_image_url(ctx, post_id, &ImageSize::Named("thumbnail".into()))?;
    let Some(url) = url.filter(|u| !u.is_empty()) else { return Ok(None) };
    Ok(Some(apply_filters_str(ctx, "wp_get_attachment_thumb_url", url, &[json!(post_id)])))
}

/// `wp_required_field_indicator()`.
pub fn wp_required_field_indicator(ctx: &Ctx) -> String {
    let glyph = __(ctx, "*", "default");
    let indicator = format!("<span class=\"required\">{}</span>", esc_html(ctx, &glyph));
    apply_filters_str(ctx, "wp_required_field_indicator", indicator, &[])
}

/// `wp_required_field_message()`.
pub fn wp_required_field_message(ctx: &Ctx) -> String {
    let msg = format!(
        "<span class=\"required-field-message\">{}</span>",
        php::sprintf(&__(ctx, "Required fields are marked %s", "default"), &[&wp_required_field_indicator(ctx)])
    );
    apply_filters_str(ctx, "wp_required_field_message", msg, &[])
}

/// `get_media_states( $post )` (wp-admin/includes/template.php) for attachments. The
/// custom header / background parts use the `header_image` / `background_image` theme
/// mods (random headers are not detected).
pub fn get_media_states(ctx: &Ctx, post_id: u64) -> Vec<String> {
    let mut states: Vec<String> = Vec::new();
    let stylesheet = rf_core::options::get_option_str(ctx, "stylesheet");
    let url = wp_get_attachment_url(ctx, post_id).ok().flatten();
    if current_theme_supports(ctx, "custom-header", &[]) {
        let meta_header = get_post_meta(ctx, post_id, "_wp_attachment_is_custom_header", true).map(|v| to_php_string(&v)).unwrap_or_default();
        let header_image = get_theme_mod(ctx, "header_image");
        let header_image = if truthy(&header_image) && to_php_string(&header_image) != "remove-header" { Some(to_php_string(&header_image)) } else { None };
        if !meta_header.is_empty() && meta_header == stylesheet && url != header_image {
            states.push(__(ctx, "Header Image", "default"));
        }
        if header_image.is_some() && url == header_image {
            states.push(__(ctx, "Current Header Image", "default"));
        }
        let mods = rf_core::options::get_option(ctx, &format!("theme_mods_{stylesheet}"));
        if mods.get("header_video").is_some_and(|v| value_intval(v) as u64 == post_id && v.is_number()) {
            states.push(__(ctx, "Current Header Video", "default"));
        }
    }
    if current_theme_supports(ctx, "custom-background", &[]) {
        let meta_bg = get_post_meta(ctx, post_id, "_wp_attachment_is_custom_background", true).map(|v| to_php_string(&v)).unwrap_or_default();
        if !meta_bg.is_empty() && meta_bg == stylesheet {
            states.push(__(ctx, "Background Image", "default"));
            let bg = to_php_string(&get_theme_mod(ctx, "background_image"));
            if !bg.is_empty() && url.as_deref() == Some(bg.as_str()) {
                states.push(__(ctx, "Current Background Image", "default"));
            }
        }
    }
    if rf_core::php::intval(&rf_core::options::get_option_str(ctx, "site_icon")) as u64 == post_id {
        states.push(__(ctx, "Site Icon", "default"));
    }
    if value_intval(&get_theme_mod(ctx, "custom_logo")) as u64 == post_id {
        states.push(__(ctx, "Logo", "default"));
    }
    let post = get_post(ctx, post_id).map(|p| p.to_value()).unwrap_or(Value::Null);
    let v = apply_filters(ctx, "display_media_states", json!(states), &[post]);
    match v {
        Value::Array(a) => a.iter().map(to_php_string).collect(),
        Value::Object(m) => m.values().map(to_php_string).collect(),
        _ => Vec::new(),
    }
}

/// `get_compat_media_markup( $attachment_id, $args )` (wp-admin/includes/media.php) →
/// `array( 'item' => ..., 'meta' => ... )`.
pub fn get_compat_media_markup(ctx: &Ctx, attachment_id: u64, args: &Value) -> RfResult<Value> {
    let Some(post) = get_post(ctx, attachment_id) else { return Ok(json!({"item": "", "meta": ""})) };
    let user_can_edit = current_user_can(ctx, "edit_post", &[json!(attachment_id)]);
    let args = rf_core::util::wp_parse_args(args, &json!({"errors": null, "in_modal": false}));
    let args = apply_filters(ctx, "get_media_item_args", args, &[]);
    let in_modal = args.get("in_modal").is_some_and(truthy);
    let mut form_fields: Map<String, Value> = Map::new();
    if in_modal {
        for taxonomy in crate::shortcodes::get_attachment_taxonomies(ctx, &post)? {
            let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy) else { continue };
            if !t.public || !t.show_ui {
                continue;
            }
            let label = if t.label.is_empty() { taxonomy.clone() } else { t.label.clone() };
            let terms = rf_models::terms::wp_get_object_terms_list(ctx, post.id, &taxonomy, &json!({}))?;
            let values: Vec<String> = terms.iter().map(|t| t.slug.clone()).collect();
            form_fields.insert(
                taxonomy.clone(),
                json!({"name": taxonomy, "label": label, "public": t.public, "show_ui": t.show_ui, "hierarchical": t.hierarchical, "value": values.join(", "), "taxonomy": true}),
            );
        }
    }
    if let Some(Value::Object(errs)) = args.get("errors") {
        for (k, v) in errs {
            match form_fields.get_mut(k) {
                Some(Value::Object(f)) => {
                    if let Value::Object(vm) = v {
                        for (kk, vv) in vm {
                            f.insert(kk.clone(), vv.clone());
                        }
                    }
                }
                _ => {
                    form_fields.insert(k.clone(), v.clone());
                }
            }
        }
    }
    let filtered = apply_filters(ctx, "attachment_fields_to_edit", Value::Object(form_fields), &[post.to_value()]);
    let mut form_fields = match filtered {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    for k in ["image-size", "align", "image_alt", "post_title", "post_excerpt", "post_content", "url", "menu_order", "image_url"] {
        form_fields.shift_remove(k);
    }
    let media_meta = apply_filters(ctx, "media_meta", json!(""), &[post.to_value()]);
    let mut hidden: IndexMap<String, String> = IndexMap::new();
    let mut item = String::new();
    for (id, field) in &form_fields {
        if id.starts_with('_') {
            continue;
        }
        let name = format!("attachments[{attachment_id}][{id}]");
        let id_attr = format!("attachments-{attachment_id}-{id}");
        if let Some(tr) = field.get("tr").filter(|v| !php::empty(Some(v))) {
            item.push_str(&to_php_string(tr));
            continue;
        }
        let mut f = json!({"input": "text", "required": false, "value": "", "extra_rows": [], "show_in_edit": true, "show_in_modal": true});
        if let Value::Object(m) = field {
            for (k, v) in m {
                f[k.as_str()] = v.clone();
            }
        }
        let fb = |k: &str| f.get(k).is_some_and(truthy);
        if (!fb("show_in_edit") && !in_modal) || (!fb("show_in_modal") && in_modal) {
            continue;
        }
        let input = to_php_string(&f["input"]);
        if input == "hidden" {
            hidden.insert(name, to_php_string(&f["value"]));
            continue;
        }
        let readonly = if !user_can_edit && fb("taxonomy") { " readonly='readonly' " } else { "" };
        let required = if fb("required") { format!(" {}", wp_required_field_indicator(ctx)) } else { String::new() };
        let required_attr = if fb("required") { " required" } else { "" };
        let mut class = format!("compat-field-{id}");
        if fb("required") {
            class.push_str(" form-required");
        }
        item.push_str(&format!("\t\t<tr class='{class}'>"));
        item.push_str(&format!(
            "\t\t\t<th scope='row' class='label'><label for='{id_attr}'><span class='alignleft'>{}</span>{required}<br class='clear' /></label>",
            f.get("label").map(to_php_string).unwrap_or_default()
        ));
        item.push_str("</th>\n\t\t\t<td class='field'>");
        if let Some(custom) = f.get(input.as_str()).filter(|v| !php::empty(Some(v))) {
            item.push_str(&to_php_string(custom));
        } else if input == "textarea" {
            let mut value = to_php_string(&f["value"]);
            if id == "post_content" && rf_models::posts::user_can_richedit(ctx) {
                value = rf_formatting::escape::esc_textarea(ctx, &value);
            }
            item.push_str(&format!("<textarea id='{id_attr}' name='{name}'{required_attr}>{value}</textarea>"));
        } else {
            item.push_str(&format!(
                "<input type='text' class='text' id='{id_attr}' name='{name}' value='{}' {readonly}{required_attr} />",
                esc_attr(ctx, &to_php_string(&f["value"]))
            ));
        }
        if let Some(h) = f.get("helps").filter(|v| !php::empty(Some(v))) {
            let mut helps: Vec<String> = match h {
                Value::Array(a) => a.iter().map(to_php_string).collect(),
                other => vec![to_php_string(other)],
            };
            let mut seen = std::collections::HashSet::new();
            helps.retain(|x| seen.insert(x.clone()));
            item.push_str(&format!("<p class='help'>{}</p>", helps.join("</p>\n<p class='help'>")));
        }
        item.push_str("</td>\n\t\t</tr>\n");
        let mut extra: IndexMap<String, Vec<String>> = IndexMap::new();
        if let Some(e) = f.get("errors").filter(|v| !php::empty(Some(v))) {
            let list: Vec<String> = match e {
                Value::Array(a) => a.iter().map(to_php_string).collect(),
                other => vec![to_php_string(other)],
            };
            let mut seen = std::collections::HashSet::new();
            for x in list {
                if seen.insert(x.clone()) {
                    extra.entry("error".into()).or_default().push(x);
                }
            }
        }
        if let Some(Value::Object(rows)) = f.get("extra_rows") {
            for (class, rows) in rows {
                let list: Vec<String> = match rows {
                    Value::Array(a) => a.iter().map(to_php_string).collect(),
                    other => vec![to_php_string(other)],
                };
                extra.entry(class.clone()).or_default().extend(list);
            }
        }
        for (class, rows) in extra {
            for html in rows {
                item.push_str(&format!("\t\t<tr><td></td><td class='{class}'>{html}</td></tr>\n"));
            }
        }
    }
    if let Some(fin) = form_fields.get("_final").filter(|v| !php::empty(Some(v))) {
        item.push_str(&format!("\t\t<tr class='final'><td colspan='2'>{}</td></tr>\n", to_php_string(fin)));
    }
    if !item.is_empty() {
        item = format!(
            "<p class=\"media-types media-types-required-info\">{}</p><table class=\"compat-attachment-fields\">{item}</table>",
            wp_required_field_message(ctx)
        );
    }
    for (n, v) in hidden {
        item.push_str(&format!("<input type=\"hidden\" name=\"{}\" value=\"{}\" />\n", esc_attr(ctx, &n), esc_attr(ctx, &v)));
    }
    if !item.is_empty() {
        item = format!(
            "<input type=\"hidden\" name=\"attachments[{attachment_id}][menu_order]\" value=\"{}\" />{item}",
            esc_attr(ctx, &post.menu_order.to_string())
        );
    }
    Ok(json!({"item": item, "meta": media_meta}))
}

fn orientation(h: &Value, w: &Value) -> &'static str {
    if php::floatval(h) > php::floatval(w) { "portrait" } else { "landscape" }
}

/// `wp_prepare_attachment_for_js( $attachment )` — `None` for `null`.
///
/// The `compat` / `mediaStates` keys are only produced in admin requests (in PHP they
/// depend on wp-admin/includes being loaded).
pub fn wp_prepare_attachment_for_js(ctx: &Ctx, attachment_id: u64) -> RfResult<Option<Value>> {
    let Some(att) = get_post(ctx, attachment_id) else { return Ok(None) };
    if att.post_type != "attachment" {
        return Ok(None);
    }
    let meta = wp_get_attachment_metadata(ctx, att.id, false)?;
    let meta_truthy = meta.as_ref().is_some_and(|m| !m.is_empty());
    let meta_v = meta.clone().map(Value::Object).unwrap_or(Value::Bool(false));
    let (ty, subtype) = match att.post_mime_type.split_once('/') {
        Some((a, b)) => (a.to_string(), b.split('/').next().unwrap_or("").to_string()),
        None => (att.post_mime_type.clone(), String::new()),
    };
    let attachment_url = wp_get_attachment_url(ctx, att.id)?.unwrap_or_default();
    let base_url = attachment_url.replace(&php::wp_basename(&attachment_url, ""), "");
    let attached_file = get_attached_file(ctx, att.id, false)?;
    let icon = rf_models::attachments::wp_mime_type_icon(ctx, &att.id.to_string(), ".svg")?;
    let mut r = json!({
        "id": att.id,
        "title": att.post_title,
        "filename": php::wp_basename(attached_file.as_deref().unwrap_or(""), ""),
        "url": esc_url_raw(ctx, &attachment_url, None),
        "link": rf_models::posts::get_permalink(ctx, &att)?,
        "alt": get_post_meta(ctx, att.id, "_wp_attachment_image_alt", true)?,
        "author": att.post_author.to_string(),
        "description": att.post_content,
        "caption": att.post_excerpt,
        "name": att.post_name,
        "status": att.post_status,
        "uploadedTo": att.post_parent,
        "date": strtotime_ms(&att.post_date_gmt),
        "modified": strtotime_ms(&att.post_modified_gmt),
        "menuOrder": att.menu_order,
        "mime": att.post_mime_type,
        "type": ty,
        "subtype": subtype,
        "icon": icon.map(Value::from).unwrap_or(Value::Bool(false)),
        "dateFormatted": rf_l10n::date::mysql2date(ctx, &__(ctx, "F j, Y", "default"), &att.post_date, true).map(Value::from).unwrap_or(Value::Bool(false)),
        "nonces": {"update": false, "delete": false, "edit": false},
        "editLink": false,
        "meta": false,
    });
    let author = rf_models::users::get_userdata(ctx, att.post_author)?;
    if let Some(a) = author {
        let name = if a.display_name.is_empty() {
            rf_models::users::get_user_option(ctx, "nickname", a.id).as_str().map(str::to_string).unwrap_or_default()
        } else {
            a.display_name.clone()
        };
        r["authorName"] = json!(rf_assets::scripts::html_entity_decode(&name));
        r["authorLink"] = json!(get_edit_user_link(ctx, a.id));
    } else {
        r["authorName"] = json!(__(ctx, "(no author)", "default"));
    }
    if att.post_parent > 0
        && let Some(parent) = get_post(ctx, att.post_parent)
        && current_user_can(ctx, "read_post", &[json!(att.post_parent)])
    {
        r["uploadedToTitle"] = json!(if parent.post_title.is_empty() { __(ctx, "(no title)", "default") } else { parent.post_title.clone() });
        r["uploadedToLink"] = get_edit_post_link(ctx, att.post_parent, "raw").map(Value::from).unwrap_or(Value::Null);
    }
    let fs = meta.as_ref().and_then(|m| m.get("filesize")).filter(|v| php::is_numeric(v) && value_intval(v) > 0).map(value_intval);
    let bytes = match fs {
        Some(b) => b,
        None => match attached_file.as_deref() {
            Some(f) if !f.is_empty() && std::fs::File::open(f).is_ok() => crate::upload::wp_filesize(ctx, f),
            _ => 0,
        },
    };
    if bytes != 0 {
        r["filesizeInBytes"] = json!(bytes);
        r["filesizeHumanReadable"] = rf_l10n::number::size_format(ctx, bytes as f64, 0).map(Value::from).unwrap_or(Value::Bool(false));
    }
    let context = get_post_meta(ctx, att.id, "_wp_attachment_context", true)?;
    r["context"] = if truthy(&context) { context } else { json!("") };
    if current_user_can(ctx, "edit_post", &[json!(att.id)]) {
        r["nonces"]["update"] = json!(rf_auth::nonces::wp_create_nonce(ctx, &format!("update-post_{}", att.id)));
        r["nonces"]["edit"] = json!(rf_auth::nonces::wp_create_nonce(ctx, &format!("image_editor-{}", att.id)));
        r["editLink"] = get_edit_post_link(ctx, att.id, "raw").map(Value::from).unwrap_or(Value::Null);
    }
    if current_user_can(ctx, "delete_post", &[json!(att.id)]) {
        r["nonces"]["delete"] = json!(rf_auth::nonces::wp_create_nonce(ctx, &format!("delete-post_{}", att.id)));
    }
    let m = meta.clone().unwrap_or_default();
    let meta_sizes = m.get("sizes").cloned().unwrap_or(Value::Null);
    if meta_truthy && (ty == "image" || !php::empty(Some(&meta_sizes))) {
        let mut sizes = Map::new();
        let possible = apply_filters(
            ctx,
            "image_size_names_choose",
            json!({
                "thumbnail": __(ctx, "Thumbnail", "default"),
                "medium": __(ctx, "Medium", "default"),
                "large": __(ctx, "Large", "default"),
                "full": __(ctx, "Full Size", "default"),
            }),
            &[],
        );
        let mut possible = possible.as_object().cloned().unwrap_or_default();
        possible.shift_remove("full");
        for (size, _) in possible {
            let downsize = apply_filters(ctx, "image_downsize", Value::Bool(false), &[json!(att.id), json!(size)]);
            if truthy(&downsize) {
                if php::empty(downsize.get(3)) {
                    continue;
                }
                let (u, w, h) = (downsize.get(0).cloned().unwrap_or_default(), downsize.get(1).cloned().unwrap_or_default(), downsize.get(2).cloned().unwrap_or_default());
                let o = orientation(&h, &w);
                sizes.insert(size, json!({"height": h, "width": w, "url": esc_url_raw(ctx, &to_php_string(&u), None), "orientation": o}));
            } else if let Some(sm) = meta_sizes.get(&size) {
                let (w, h) = crate::sizes::image_constrain_size_for_editor(
                    ctx,
                    sm.get("width").map(value_intval).unwrap_or(0),
                    sm.get("height").map(value_intval).unwrap_or(0),
                    &ImageSize::Named(size.clone()),
                    Some("edit"),
                );
                let file = sm.get("file").map(to_php_string).unwrap_or_default();
                sizes.insert(
                    size,
                    json!({"height": h, "width": w, "url": esc_url_raw(ctx, &format!("{base_url}{file}"), None), "orientation": if h > w { "portrait" } else { "landscape" }}),
                );
            }
        }
        if ty == "image" {
            if !php::empty(m.get("original_image")) {
                let ou = crate::admin_image::wp_get_original_image_url(ctx, att.id)?;
                r["originalImageURL"] = json!(ou.map(|u| esc_url_raw(ctx, &u, None)).unwrap_or_default());
                let op = crate::admin_image::wp_get_original_image_path(ctx, att.id, false)?;
                r["originalImageName"] = json!(php::wp_basename(op.as_deref().unwrap_or(""), ""));
            }
            let mut full = json!({"url": esc_url_raw(ctx, &attachment_url, None)});
            if let (Some(h), Some(w)) = (m.get("height").filter(|v| !v.is_null()), m.get("width").filter(|v| !v.is_null())) {
                full["height"] = h.clone();
                full["width"] = w.clone();
                full["orientation"] = json!(orientation(h, w));
            }
            if let Value::Object(fm) = &full {
                for (k, v) in fm {
                    r[k.as_str()] = v.clone();
                }
            }
            sizes.insert("full".into(), full);
        } else if let Some(fs) = meta_sizes.get("full")
            && !php::empty(fs.get("file"))
            && fs.get("width").is_some_and(|v| !v.is_null())
            && fs.get("height").is_some_and(|v| !v.is_null())
        {
            sizes.insert(
                "full".into(),
                json!({
                    "url": esc_url_raw(ctx, &format!("{base_url}{}", to_php_string(&fs["file"])), None),
                    "height": fs["height"],
                    "width": fs["width"],
                    "orientation": orientation(&fs["height"], &fs["width"]),
                }),
            );
        }
        r["sizes"] = if sizes.is_empty() { json!([]) } else { Value::Object(sizes) };
    }
    if meta_truthy && ty == "video" {
        if let Some(w) = m.get("width").filter(|v| !v.is_null()) {
            r["width"] = json!(value_intval(w));
        }
        if let Some(h) = m.get("height").filter(|v| !v.is_null()) {
            r["height"] = json!(value_intval(h));
        }
    }
    if meta_truthy && (ty == "audio" || ty == "video") {
        if let Some(l) = m.get("length_formatted").filter(|v| !v.is_null()) {
            r["fileLength"] = l.clone();
            r["fileLengthHumanReadable"] = rf_l10n::number::human_readable_duration(ctx, &to_php_string(l)).map(Value::from).unwrap_or(Value::Bool(false));
        }
        let mut rm = Map::new();
        for (key, _) in crate::shortcodes::wp_get_attachment_id3_keys(ctx, &att.to_value(), "js") {
            let v = m.get(&key).filter(|v| !php::empty(Some(v))).cloned().unwrap_or(Value::Bool(false));
            rm.insert(key, v);
        }
        r["meta"] = if rm.is_empty() { json!([]) } else { Value::Object(rm) };
        let thumb = rf_models::attachments::get_post_thumbnail_id(ctx, att.id)?.filter(|t| *t > 0);
        if let Some(tid) = thumb {
            if let Some((u, w, h, _)) = rf_models::attachments::wp_get_attachment_image_src(ctx, tid as u64, &ImageSize::Named("full".into()))? {
                r["image"] = json!({"src": esc_url_raw(ctx, &u, None), "width": w, "height": h});
            }
            if let Some((u, w, h, _)) = rf_models::attachments::wp_get_attachment_image_src(ctx, tid as u64, &ImageSize::Named("thumbnail".into()))? {
                r["thumb"] = json!({"src": esc_url_raw(ctx, &u, None), "width": w, "height": h});
            }
        } else {
            let src = rf_models::attachments::wp_mime_type_icon(ctx, &att.id.to_string(), ".svg")?.map(Value::from).unwrap_or(Value::Bool(false));
            r["image"] = json!({"src": src, "width": 48, "height": 64});
            r["thumb"] = json!({"src": src, "width": 48, "height": 64});
        }
    }
    if ctx.is_admin() {
        r["compat"] = get_compat_media_markup(ctx, att.id, &json!({"in_modal": true}))?;
        let states = crate::bridges::get_media_states(ctx, att.id);
        if !states.is_empty() {
            r["mediaStates"] = json!(states.join(", "));
        }
    }
    Ok(Some(apply_filters(ctx, "wp_prepare_attachment_for_js", r, &[att.to_value(), meta_v])))
}

/// `wp_plupload_default_settings()`: adds `_wpPluploadSettings` to the `wp-plupload` script.
pub fn wp_plupload_default_settings(ctx: &Ctx) {
    let data = rf_assets::scripts::with_scripts(ctx, None, |s| s.get_data("wp-plupload", "data").map(to_php_string));
    if data.as_deref().is_some_and(|d| !d.is_empty() && d.contains("_wpPluploadSettings")) {
        return;
    }
    let max = crate::upload::wp_max_upload_size(ctx);
    let mut extensions: Vec<String> = Vec::new();
    for ext in rf_models::posts::counts::get_allowed_mime_types(ctx, None).keys() {
        extensions.extend(ext.split('|').map(str::to_string));
    }
    let mut defaults = json!({
        "file_data_name": "async-upload",
        "url": rf_core::links::admin_url_scheme(ctx, "async-upload.php", "relative"),
        "filters": {
            "max_file_size": format!("{max}b"),
            "mime_types": [{"extensions": extensions.join(",")}],
        },
    });
    let ua = ctx.req.user_agent().to_string();
    if wp_is_mobile(ctx) && ua.contains("OS 7_") && ua.contains("like Mac OS X") {
        defaults["multi_selection"] = json!(false);
    }
    let supports = |mime: &str| {
        let mut a = Map::new();
        a.insert("mime_type".into(), json!(mime));
        crate::editor::wp_image_editor_supports(ctx, &a)
    };
    if !supports("image/webp") {
        defaults["webp_upload_error"] = json!(true);
    }
    if !supports("image/avif") {
        defaults["avif_upload_error"] = json!(true);
    }
    if !supports("image/heic") {
        defaults["heic_upload_error"] = json!(true);
    }
    let mut defaults = apply_filters(ctx, "plupload_default_settings", defaults, &[]);
    let mut params = apply_filters(ctx, "plupload_default_params", json!({"action": "upload-attachment"}), &[]);
    if !params.is_object() {
        params = json!({});
    }
    params["_wpnonce"] = json!(rf_auth::nonces::wp_create_nonce(ctx, "media-form"));
    if defaults.is_object() {
        defaults["multipart_params"] = params;
    }
    let settings = json!({
        "defaults": defaults,
        "browser": {"mobile": wp_is_mobile(ctx), "supported": _device_can_upload(ctx)},
        "limitExceeded": false,
    });
    let enc = rf_core::util::php_json_encode(&settings, rf_core::util::JsonFlags { hex_tag: true, unescaped_slashes: true, ..Default::default() });
    let mut script = format!("var _wpPluploadSettings = {enc};");
    if let Some(d) = data.filter(|d| !d.is_empty()) {
        script = format!("{d}\n{script}");
    }
    rf_assets::scripts::wp_script_add_data(ctx, "wp-plupload", "data", json!(script));
}

/// `wp_enqueue_media( $args )`.
pub fn wp_enqueue_media(ctx: &Ctx, post_id: Option<u64>) -> RfResult<()> {
    if did_action(ctx, "wp_enqueue_media") > 0 {
        return Ok(());
    }
    let tabs = apply_filters(ctx, "media_upload_tabs", json!({"type": "", "type_url": "", "gallery": "", "library": ""}), &[]);
    let mut tabs = tabs.as_object().cloned().unwrap_or_default();
    for k in ["type", "type_url", "gallery", "library"] {
        tabs.shift_remove(k);
    }
    let props = json!({
        "link": rf_core::options::get_option(ctx, "image_default_link_type"),
        "align": rf_core::options::get_option(ctx, "image_default_align"),
        "size": rf_core::options::get_option(ctx, "image_default_size"),
    });
    let mut exts = rf_models::attachments::wp_get_audio_extensions(ctx);
    exts.extend(rf_models::attachments::wp_get_video_extensions(ctx));
    let mimes = rf_models::posts::counts::get_allowed_mime_types(ctx, None);
    let mut ext_mimes = Map::new();
    // preg_match( '#' . $ext . '#i', $ext_preg ): the extensions are plain alphanumerics.
    for ext in &exts {
        let needle = ext.to_lowercase();
        if let Some((_, mime)) = mimes.iter().find(|(ext_preg, _)| ext_preg.to_lowercase().contains(&needle)) {
            ext_mimes.insert(ext.clone(), json!(mime));
        }
    }
    let db = ctx.db();
    let posts = db.t("posts");
    let playlist = |kind: &str| -> RfResult<bool> {
        let v = apply_filters(ctx, &format!("media_library_show_{kind}_playlist"), json!(true), &[]);
        if v.is_null() {
            let rows = db.get_results(
                &format!("SELECT ID FROM {posts} WHERE post_type = 'attachment' AND post_mime_type LIKE '{kind}%' LIMIT 1"),
                rf_core::db::params(&[] as &[String]),
            )?;
            return Ok(!rows.is_empty());
        }
        Ok(truthy(&v))
    };
    let show_audio = playlist("audio")?;
    let show_video = playlist("video")?;
    let months = apply_filters(ctx, "media_library_months_with_files", Value::Null, &[]);
    let mut months: Vec<Value> = match months {
        Value::Array(a) => a,
        _ => db
            .get_results(
                &format!("SELECT DISTINCT YEAR( post_date ) AS year, MONTH( post_date ) AS month FROM {posts} WHERE post_type = ? ORDER BY post_date DESC"),
                rf_core::db::params(&["attachment".to_string()]),
            )?
            .iter()
            .map(|r| json!({"year": r.s("year"), "month": r.s("month")}))
            .collect(),
    };
    let locale = rf_l10n::locale::wp_locale(ctx);
    for m in months.iter_mut() {
        let month = m.get("month").map(to_php_string).unwrap_or_default();
        let year = m.get("year").map(value_intval).unwrap_or(0);
        let text = php::sprintf(&__(ctx, "%1$s %2$d", "default"), &[locale.get_month(&month), &year.to_string()]);
        if let Value::Object(o) = m {
            o.insert("text".into(), json!(text));
        }
    }
    let mut infinite = true;
    if rf_models::users::get_user_option(ctx, "infinite_scrolling", ctx.current_user_id()) == json!("false") {
        infinite = false;
    }
    let infinite = apply_filters_bool(ctx, "media_library_infinite_scrolling", infinite, &[]);
    let mime_types: Map<String, Value> = rf_models::posts::counts::get_post_mime_types(ctx)
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.get(0).cloned().unwrap_or(Value::Null))).collect())
        .unwrap_or_default();
    let cw = crate::bridges::content_width(ctx);
    let mut settings = json!({
        "tabs": if tabs.is_empty() { json!([]) } else { Value::Object(tabs) },
        "tabUrl": rf_core::util::add_query_arg(&[("chromeless", Some("1"))], &rf_core::links::admin_url(ctx, "media-upload.php")),
        "mimeTypes": mime_types,
        "captions": !truthy(&apply_filters(ctx, "disable_captions", json!(""), &[])),
        "nonce": {
            "sendToEditor": rf_auth::nonces::wp_create_nonce(ctx, "media-send-to-editor"),
            "setAttachmentThumbnail": rf_auth::nonces::wp_create_nonce(ctx, "set-attachment-thumbnail"),
        },
        "post": {"id": 0},
        "defaultProps": props,
        "attachmentCounts": {"audio": if show_audio { 1 } else { 0 }, "video": if show_video { 1 } else { 0 }},
        "oEmbedProxyUrl": rf_core::links::rest_url(ctx, "oembed/1.0/proxy"),
        "embedExts": exts,
        "embedMimes": ext_mimes,
        "contentWidth": if cw > 0 { json!(cw) } else { Value::Null },
        "months": months,
        "mediaTrash": if ctx.cfg().constant_bool("MEDIA_TRASH", false) { 1 } else { 0 },
        "infiniteScrolling": if infinite { 1 } else { 0 },
    });
    let post = post_id.and_then(|id| get_post(ctx, id));
    if let Some(p) = &post {
        settings["post"] = json!({"id": p.id, "nonce": rf_auth::nonces::wp_create_nonce(ctx, &format!("update-post_{}", p.id))});
        let mut thumb = current_theme_supports(ctx, "post-thumbnails", &[json!(p.post_type)])
            && rf_models::post_types::post_type_supports(ctx, &p.post_type, "thumbnail");
        if !thumb && p.post_type == "attachment" && !p.post_mime_type.is_empty() {
            if rf_models::attachments::wp_attachment_is(ctx, "audio", p.id)? {
                thumb = rf_models::post_types::post_type_supports(ctx, "attachment:audio", "thumbnail")
                    || current_theme_supports(ctx, "post-thumbnails", &[json!("attachment:audio")]);
            } else if rf_models::attachments::wp_attachment_is(ctx, "video", p.id)? {
                thumb = rf_models::post_types::post_type_supports(ctx, "attachment:video", "thumbnail")
                    || current_theme_supports(ctx, "post-thumbnails", &[json!("attachment:video")]);
            }
        }
        if thumb {
            let f = get_post_meta(ctx, p.id, "_thumbnail_id", true)?;
            settings["post"]["featuredImageId"] = if truthy(&f) { f } else { json!(-1) };
        }
    }
    let pto_name = post.as_ref().map(|p| p.post_type.clone()).unwrap_or_else(|| "post".into());
    let label = |k: &str| -> String {
        rf_models::post_types::get_post_type_object(ctx, &pto_name).and_then(|o| o.labels.get(k).cloned()).unwrap_or_default()
    };
    let t = |s: &str| __(ctx, s, "default");
    let mut strings = Map::new();
    macro_rules! s {
        ($k:expr, $v:expr) => {
            strings.insert($k.to_string(), json!($v));
        };
    }
    s!("mediaFrameDefaultTitle", t("Media"));
    s!("url", t("URL"));
    s!("addMedia", t("Add media"));
    s!("search", t("Search"));
    s!("select", t("Select"));
    s!("cancel", t("Cancel"));
    s!("update", t("Update"));
    s!("replace", t("Replace"));
    s!("remove", t("Remove"));
    s!("back", t("Back"));
    s!("selected", t("%d selected"));
    s!("dragInfo", t("Drag and drop to reorder media files."));
    s!("uploadFilesTitle", t("Upload files"));
    s!("uploadImagesTitle", t("Upload images"));
    s!("mediaLibraryTitle", t("Media Library"));
    s!("insertMediaTitle", t("Add media"));
    s!("createNewGallery", t("Create a new gallery"));
    s!("createNewPlaylist", t("Create a new playlist"));
    s!("createNewVideoPlaylist", t("Create a new video playlist"));
    s!("returnToLibrary", t("&#8592; Go to library"));
    s!("allMediaItems", t("All media items"));
    s!("allDates", t("All dates"));
    s!("noItemsFound", t("No items found."));
    s!("insertIntoPost", label("insert_into_item"));
    s!("unattached", _x(ctx, "Unattached", "media items", "default"));
    s!("mine", _x(ctx, "Mine", "media items", "default"));
    s!("trash", _x(ctx, "Trash", "noun", "default"));
    s!("uploadedToThisPost", label("uploaded_to_this_item"));
    s!("warnDelete", t("You are about to permanently delete this item from your site.\nThis action cannot be undone.\n 'Cancel' to stop, 'OK' to delete."));
    s!("warnBulkDelete", t("You are about to permanently delete these items from your site.\nThis action cannot be undone.\n 'Cancel' to stop, 'OK' to delete."));
    s!("warnBulkTrash", t("You are about to trash these items.\n  'Cancel' to stop, 'OK' to delete."));
    s!("bulkSelect", t("Bulk select"));
    s!("trashSelected", t("Move to Trash"));
    s!("restoreSelected", t("Restore from Trash"));
    s!("deletePermanently", t("Delete permanently"));
    s!("errorDeleting", t("Error in deleting the attachment."));
    s!("apply", t("Apply"));
    s!("filterByDate", t("Filter by date"));
    s!("filterByType", t("Filter by type"));
    s!("searchLabel", t("Search media"));
    s!("searchMediaLabel", t("Search media"));
    s!("searchMediaPlaceholder", t("Search media items..."));
    s!("mediaFound", t("Number of media items found: %d"));
    s!("noMedia", t("No media items found."));
    s!("noMediaTryNewSearch", t("No media items found. Try a different search."));
    s!("mediaItemViewed", t("Viewing media item: %s"));
    s!("attachmentDetails", t("Attachment details"));
    s!("insertFromUrlTitle", t("Insert from URL"));
    s!("setFeaturedImageTitle", label("featured_image"));
    s!("setFeaturedImage", label("set_featured_image"));
    s!("createGalleryTitle", t("Create gallery"));
    s!("editGalleryTitle", t("Edit gallery"));
    s!("cancelGalleryTitle", t("&#8592; Cancel gallery"));
    s!("insertGallery", t("Insert gallery"));
    s!("updateGallery", t("Update gallery"));
    s!("addToGallery", t("Add to gallery"));
    s!("addToGalleryTitle", t("Add to gallery"));
    s!("reverseOrder", t("Reverse order"));
    s!("imageDetailsTitle", t("Image details"));
    s!("imageReplaceTitle", t("Replace image"));
    s!("imageDetailsCancel", t("Cancel edit"));
    s!("editImage", t("Edit image"));
    s!("chooseImage", t("Choose image"));
    s!("selectAndCrop", t("Select and crop"));
    s!("skipCropping", t("Skip cropping"));
    s!("cropImage", t("Crop image"));
    s!("cropYourImage", t("Crop your image"));
    s!("cropping", t("Cropping&hellip;"));
    s!("suggestedDimensions", t("Suggested image dimensions: %1$s by %2$s pixels."));
    s!("cropError", t("There has been an error cropping your image."));
    s!("audioDetailsTitle", t("Audio details"));
    s!("audioReplaceTitle", t("Replace audio"));
    s!("audioAddSourceTitle", t("Add audio source"));
    s!("audioDetailsCancel", t("Cancel edit"));
    s!("videoDetailsTitle", t("Video details"));
    s!("videoReplaceTitle", t("Replace video"));
    s!("videoAddSourceTitle", t("Add video source"));
    s!("videoDetailsCancel", t("Cancel edit"));
    s!("videoSelectPosterImageTitle", t("Select poster image"));
    s!("videoAddTrackTitle", t("Add subtitles"));
    s!("playlistDragInfo", t("Drag and drop to reorder tracks."));
    s!("createPlaylistTitle", t("Create audio playlist"));
    s!("editPlaylistTitle", t("Edit audio playlist"));
    s!("cancelPlaylistTitle", t("&#8592; Cancel audio playlist"));
    s!("insertPlaylist", t("Insert audio playlist"));
    s!("updatePlaylist", t("Update audio playlist"));
    s!("addToPlaylist", t("Add to audio playlist"));
    s!("addToPlaylistTitle", t("Add to Audio Playlist"));
    s!("videoPlaylistDragInfo", t("Drag and drop to reorder videos."));
    s!("createVideoPlaylistTitle", t("Create video playlist"));
    s!("editVideoPlaylistTitle", t("Edit video playlist"));
    s!("cancelVideoPlaylistTitle", t("&#8592; Cancel video playlist"));
    s!("insertVideoPlaylist", t("Insert video playlist"));
    s!("updateVideoPlaylist", t("Update video playlist"));
    s!("addToVideoPlaylist", t("Add to video playlist"));
    s!("addToVideoPlaylistTitle", t("Add to video Playlist"));
    s!("filterAttachments", t("Filter media"));
    s!("attachmentsList", t("Media list"));
    let post_v = post.as_ref().map(|p| p.to_value()).unwrap_or(Value::Null);
    let settings = apply_filters(ctx, "media_view_settings", settings, std::slice::from_ref(&post_v));
    let mut strings = apply_filters(ctx, "media_view_strings", Value::Object(strings), &[post_v]);
    if strings.is_object() {
        strings["settings"] = settings;
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "media-editor");
    rf_assets::scripts::wp_localize_script(ctx, "media-views", "_wpMediaViewsL10n", strings);
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "media-audiovideo");
    rf_assets::styles::wp_enqueue_style_handle(ctx, "media-views");
    if ctx.is_admin() {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "mce-view");
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "image-edit");
    }
    rf_assets::styles::wp_enqueue_style_handle(ctx, "imgareaselect");
    wp_plupload_default_settings(ctx);
    for tag in ["admin_footer", "wp_footer", "customize_controls_print_footer_scripts"] {
        rf_core::hooks::add_action(ctx, tag, "wp_print_media_templates", 10, |ctx, _| {
            let out = crate::bridges::print_media_templates(ctx);
            ctx.echo(&out);
        });
    }
    do_action(ctx, "wp_enqueue_media", &[]);
    Ok(())
}
