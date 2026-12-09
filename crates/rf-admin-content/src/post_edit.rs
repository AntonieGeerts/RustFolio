//! Saving posts from the admin (wp-admin/includes/post.php): `_wp_translate_postdata()`,
//! `_wp_get_allowed_postdata()`, `edit_post()`, `bulk_edit_posts()`, `add_meta()`, and the
//! `inline-save` Ajax action (`wp_ajax_inline_save()`).
//!
//! The post data maps hold unslashed request values (RustFolio never adds magic quotes), so
//! the `wp_slash()` / `wp_unslash()` pairs of the PHP code cancel out.

use crate::util::*;
use rf_admin::bootstrap::die;
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::{absint, to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, WpError, json};
use rf_admin::util::_x;

type Data = Map<String, Value>;

fn s(d: &Data, k: &str) -> String {
    d.get(k).map(to_php_string).unwrap_or_default()
}

fn nonempty(d: &Data, k: &str) -> bool {
    d.get(k).is_some_and(truthy)
}

fn cap_of(ctx: &Ctx, post_type: &str, cap: &str) -> String {
    rf_models::post_types::get_post_type_object(ctx, post_type).and_then(|p| p.cap.get(cap).cloned()).unwrap_or_else(|| cap.to_string())
}

/// `_wp_translate_postdata( $update, $post_data )`.
pub fn wp_translate_postdata(ctx: &Ctx, update: bool, mut d: Data) -> RfResult<Result<Data, WpError>> {
    let pt = s(&d, "post_type");
    let is_page = pt == "page";
    let err = |create: bool| {
        let (code, msg) = match (is_page, create) {
            (true, false) => ("edit_others_pages", "Sorry, you are not allowed to edit pages as this user."),
            (false, false) => ("edit_others_posts", "Sorry, you are not allowed to edit posts as this user."),
            (true, true) => ("edit_others_pages", "Sorry, you are not allowed to create pages as this user."),
            (false, true) => ("edit_others_posts", "Sorry, you are not allowed to create posts as this user."),
        };
        WpError::new(code, __(ctx, msg))
    };
    if !update && nonempty(&d, "ID") {
        return Ok(Err(err(false)));
    }
    if update {
        d.insert("ID".into(), json!(value_intval(d.get("post_ID").unwrap_or(&Value::Null))));
    }
    let id = d.get("ID").map(absint).unwrap_or(0);
    if update && !can_id(ctx, "edit_post", id) {
        return Ok(Err(err(false)));
    } else if !update && !can(ctx, &cap_of(ctx, &pt, "create_posts")) {
        return Ok(Err(err(true)));
    }
    if let Some(v) = d.get("content").cloned() {
        d.insert("post_content".into(), v);
    }
    if let Some(v) = d.get("excerpt").cloned() {
        d.insert("post_excerpt".into(), v);
    }
    if let Some(v) = d.get("parent_id").cloned() {
        d.insert("post_parent".into(), json!(value_intval(&v)));
    }
    if let Some(v) = d.get("trackback_url").cloned() {
        d.insert("to_ping".into(), v);
    }
    let uid = current_user_id(ctx) as i64;
    d.insert("user_ID".into(), json!(uid));
    let author = if nonempty(&d, "post_author_override") {
        value_intval(&d["post_author_override"])
    } else if nonempty(&d, "post_author") {
        value_intval(&d["post_author"])
    } else {
        uid
    };
    d.insert("post_author".into(), json!(author));
    if author != uid && !can(ctx, &cap_of(ctx, &pt, "edit_others_posts")) {
        return Ok(Err(err(!update)));
    }
    if nonempty(&d, "post_status") {
        let mut st = sanitize_key(ctx, &s(&d, "post_status"));
        if st == "auto-draft" {
            st = "draft".into();
        }
        if rf_models::post_types::get_post_status_object(ctx, &st).is_some() {
            d.insert("post_status".into(), json!(st));
        } else {
            d.remove("post_status");
        }
    }
    let set = |d: &Data, k: &str| d.get(k).is_some_and(|v| !v.is_null() && !to_php_string(v).is_empty());
    if set(&d, "saveasdraft") {
        d.insert("post_status".into(), json!("draft"));
    }
    if set(&d, "saveasprivate") {
        d.insert("post_status".into(), json!("private"));
    }
    if set(&d, "publish") && d.get("post_status").is_none_or(|v| to_php_string(v) != "private") {
        d.insert("post_status".into(), json!("publish"));
    }
    if set(&d, "advanced") {
        d.insert("post_status".into(), json!("draft"));
    }
    if set(&d, "pending") {
        d.insert("post_status".into(), json!("pending"));
    }
    let previous_status = if id > 0 { rf_models::posts::get_post_field_str(ctx, "post_status", id, "raw").unwrap_or_default() } else { String::new() };
    let publish_cap = cap_of(ctx, &pt, "publish_posts");
    if d.get("post_status").is_some_and(|v| to_php_string(v) == "private") && !can(ctx, &publish_cap) {
        d.insert("post_status".into(), json!(if previous_status.is_empty() { "pending".to_string() } else { previous_status.clone() }));
    }
    let published = ["publish", "future"];
    if d.get("post_status").is_some_and(|v| published.contains(&to_php_string(v).as_str())) && !can(ctx, &publish_cap)
        && (!published.contains(&previous_status.as_str()) || !can_id(ctx, "edit_post", id)) {
            d.insert("post_status".into(), json!("pending"));
        }
    if d.get("post_status").is_none() {
        let v = if previous_status == "auto-draft" {
            json!("draft")
        } else if previous_status.is_empty() {
            json!(false)
        } else {
            json!(previous_status)
        };
        d.insert("post_status".into(), v);
    }
    if d.contains_key("post_password") && !can(ctx, &publish_cap) {
        d.remove("post_password");
    }
    if !d.contains_key("comment_status") {
        d.insert("comment_status".into(), json!("closed"));
    }
    if !d.contains_key("ping_status") {
        d.insert("ping_status".into(), json!("closed"));
    }
    for unit in ["aa", "mm", "jj", "hh", "mn"] {
        let hidden = format!("hidden_{unit}");
        if nonempty(&d, &hidden) && s(&d, &hidden) != s(&d, unit) {
            d.insert("edit_date".into(), json!("1"));
            break;
        }
    }
    if nonempty(&d, "edit_date") {
        let num = |k: &str| rf_core::php::intval(&s(&d, k));
        let gm = |f: &str| rf_l10n::date_i18n(ctx, f, None, true);
        let mut aa = num("aa");
        let mut mm = num("mm");
        let mut jj = num("jj");
        let mut hh = num("hh");
        let mut mn = num("mn");
        let mut ss = num("ss");
        if aa <= 0 {
            aa = rf_core::php::intval(&gm("Y"));
        }
        if mm <= 0 {
            mm = rf_core::php::intval(&gm("n"));
        }
        if jj > 31 {
            jj = 31;
        }
        if jj <= 0 {
            jj = rf_core::php::intval(&gm("j"));
        }
        if hh > 23 {
            hh -= 24;
        }
        if mn > 59 {
            mn -= 60;
        }
        if ss > 59 {
            ss -= 60;
        }
        let date = format!("{aa:04}-{mm:02}-{jj:02} {hh:02}:{mn:02}:{ss:02}");
        d.insert("post_date".into(), json!(date));
        if !rf_l10n::wp_checkdate(ctx, &mm.to_string(), &jj.to_string(), &aa.to_string(), &date) {
            return Ok(Err(WpError::new("invalid_date", __(ctx, "Invalid date."))));
        }
        let previous_date = if id > 0 { rf_models::posts::get_post_field_str(ctx, "post_date", id, "raw").unwrap_or_default() } else { String::new() };
        if !previous_date.is_empty() && previous_date != date {
            d.insert("edit_date".into(), json!(true));
            d.insert("post_date_gmt".into(), json!(rf_l10n::get_gmt_from_date(ctx, &date, "Y-m-d H:i:s")));
        } else {
            d.insert("edit_date".into(), json!(false));
            d.remove("post_date");
            d.remove("post_date_gmt");
        }
    }
    if d.contains_key("post_category") {
        let assign = rf_models::taxonomies::get_taxonomy(ctx, "category").and_then(|t| t.cap.get("assign_terms").cloned()).unwrap_or_default();
        if !can(ctx, &assign) {
            d.remove("post_category");
        }
    }
    Ok(Ok(d))
}

/// `_wp_get_allowed_postdata( $post_data )`.
pub fn wp_get_allowed_postdata(mut d: Data) -> Data {
    for k in ["meta_input", "file", "guid"] {
        d.remove(k);
    }
    d
}

/// `add_meta( $post_id )` (reads `$_POST`).
pub fn add_meta(ctx: &Ctx, post_id: u64) -> RfResult<Option<u64>> {
    let select = post(ctx, "metakeyselect").map(|s| s.trim().to_string()).unwrap_or_default();
    let input = post(ctx, "metakeyinput").map(|s| s.trim().to_string()).unwrap_or_default();
    let value = match ctx.req.post.get("metavalue") {
        Some(Value::String(s)) => json!(s.trim()),
        Some(v) => v.clone(),
        None => json!(""),
    };
    if (select != "#NONE#" && !select.is_empty() && select != "0") || (!input.is_empty() && input != "0") {
        let mut key = String::new();
        if select != "#NONE#" {
            key = select;
        }
        if !input.is_empty() && input != "0" {
            key = input;
        }
        if rf_models::meta::is_protected_meta(ctx, &key, "post")
            || !rf_models::capabilities::current_user_can(ctx, "add_post_meta", &[json!(post_id), json!(key)])
        {
            return Ok(None);
        }
        return rf_models::meta::add_post_meta(ctx, post_id, &key, value, false);
    }
    Ok(None)
}

/// `edit_post( $post_data )`. `wp_die()`s become `Err(Halt)`.
pub fn edit_post(ctx: &Ctx, mut d: Data) -> RfResult<u64> {
    d.remove("filter");
    let post_id = value_intval(d.get("post_ID").unwrap_or(&Value::Null)).max(0) as u64;
    let Some(post) = get_post(ctx, post_id) else { return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit this post."))) };
    d.insert("post_type".into(), json!(post.post_type));
    d.insert("post_mime_type".into(), json!(post.post_mime_type));
    if nonempty(&d, "post_status") {
        let st = sanitize_key(ctx, &s(&d, "post_status"));
        if st == "inherit" {
            d.remove("post_status");
        } else {
            d.insert("post_status".into(), json!(st));
        }
    }
    let pt = post.post_type.clone();
    if !can_id(ctx, "edit_post", post_id) {
        let m = if pt == "page" { "Sorry, you are not allowed to edit this page." } else { "Sorry, you are not allowed to edit this post." };
        return Err(die(ctx, &__(ctx, m)));
    }
    if rf_models::post_types::post_type_supports(ctx, &pt, "revisions") {
        let first = rf_models::revisions::wp_get_post_revisions(ctx, post_id, &json!({"order": "ASC", "posts_per_page": 1}))?;
        if let Some(rev) = first.values().next()
            && wp_get_post_revision_version(&rev.post_name) < 1
        {
            let all: Vec<rf_models::types::Post> = rf_models::revisions::wp_get_post_revisions(ctx, post_id, &json!({}))?.into_values().collect();
            wp_upgrade_revisions_of_post(ctx, &post, &all)?;
        }
    }
    if let Some(v) = d.get("visibility").map(to_php_string) {
        match v.as_str() {
            "public" => {
                d.insert("post_password".into(), json!(""));
            }
            "password" => {
                d.remove("sticky");
            }
            "private" => {
                d.insert("post_status".into(), json!("private"));
                d.insert("post_password".into(), json!(""));
                d.remove("sticky");
            }
            _ => {}
        }
    }
    let d = match wp_translate_postdata(ctx, true, d)? {
        Ok(d) => d,
        Err(e) => return Err(die(ctx, e.get_error_message())),
    };
    let mut translated = wp_get_allowed_postdata(d.clone());
    if d.contains_key("post_format") {
        let _ = rf_models::posts::formats::set_post_format(ctx, post_id, &s(&d, "post_format"))?;
    }
    for f in ["url", "link_url", "quote_source_url"] {
        let k = format!("_format_{f}");
        if d.contains_key(&k) {
            let v = rf_formatting::escape::esc_url_raw(ctx, &s(&d, &k), None);
            rf_models::meta::update_post_meta(ctx, post_id, &k, json!(v), &Value::Null)?;
        }
    }
    for f in ["quote", "quote_source_name", "image", "gallery", "audio_embed", "video_embed"] {
        let k = format!("_format_{f}");
        if d.contains_key(&k) {
            let v = if can(ctx, "unfiltered_html") { s(&d, &k) } else { rf_formatting::kses::wp_kses_post(ctx, &s(&d, &k)) };
            rf_models::meta::update_post_meta(ctx, post_id, &k, json!(v), &Value::Null)?;
        }
    }
    if pt == "attachment" && (post.post_mime_type.starts_with("audio/") || post.post_mime_type.starts_with("video/")) {
        let mut id3data = rf_models::attachments::wp_get_attachment_metadata(ctx, post_id, false)?.unwrap_or_default();
        for key in rf_media::shortcodes::wp_get_attachment_id3_keys(ctx, &post.to_value(), "edit").keys() {
            if let Some(v) = d.get(&format!("id3_{key}")) {
                id3data.insert(key.clone(), json!(rf_formatting::sanitize::sanitize_text_field(ctx, &to_php_string(v))));
            }
        }
        rf_models::attachments::wp_update_attachment_metadata(ctx, post_id, Value::Object(id3data))?;
    }
    if let Some(Value::Object(meta)) = d.get("meta").filter(|v| truthy(v)) {
        for (mid, value) in meta {
            let Some(row) = rf_models::meta::get_metadata_by_mid(ctx, "post", rf_core::php::intval(mid).max(0) as u64)? else { continue };
            if row.object_id != post_id {
                continue;
            }
            let key = value.get("key").map(to_php_string).unwrap_or_default();
            if rf_models::meta::is_protected_meta(ctx, &row.meta_key, "post")
                || !rf_models::capabilities::current_user_can(ctx, "edit_post_meta", &[json!(post_id), json!(row.meta_key)])
                || rf_models::meta::is_protected_meta(ctx, &key, "post")
                || !rf_models::capabilities::current_user_can(ctx, "edit_post_meta", &[json!(post_id), json!(key)])
            {
                continue;
            }
            let val = value.get("value").cloned().unwrap_or(json!(""));
            rf_models::meta::update_metadata_by_mid(ctx, "post", row.meta_id, val, Some(&key))?;
        }
    }
    if let Some(Value::Object(del)) = d.get("deletemeta").filter(|v| truthy(v)) {
        for mid in del.keys() {
            let Some(row) = rf_models::meta::get_metadata_by_mid(ctx, "post", rf_core::php::intval(mid).max(0) as u64)? else { continue };
            if row.object_id != post_id
                || rf_models::meta::is_protected_meta(ctx, &row.meta_key, "post")
                || !rf_models::capabilities::current_user_can(ctx, "delete_post_meta", &[json!(post_id), json!(row.meta_key)])
            {
                continue;
            }
            rf_models::meta::delete_metadata_by_mid(ctx, "post", row.meta_id)?;
        }
    }
    if pt == "attachment" {
        if d.contains_key("_wp_attachment_image_alt") {
            let alt = s(&d, "_wp_attachment_image_alt");
            if rf_models::meta::get_post_meta_str(ctx, post_id, "_wp_attachment_image_alt").unwrap_or_default() != alt {
                let alt = rf_formatting::text::wp_strip_all_tags(&alt, true);
                rf_models::meta::update_post_meta(ctx, post_id, "_wp_attachment_image_alt", json!(alt), &Value::Null)?;
            }
        }
        let attachment_data = d.get("attachments").and_then(|a| a.get(post_id.to_string())).cloned().unwrap_or(json!({}));
        if let Value::Object(m) = apply_filters(ctx, "attachment_fields_to_save", Value::Object(translated.clone()), &[attachment_data]) {
            translated = m;
        }
    }
    if let Some(tax_input) = d.get("tax_input") {
        let entries: Vec<(String, Value)> = match tax_input {
            Value::Object(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v.clone())).collect(),
            v => vec![("0".to_string(), v.clone())],
        };
        for (taxonomy, terms) in entries {
            let Some(tax) = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy) else { continue };
            let cb = tax.args.get("meta_box_sanitize_cb").map(to_php_string).unwrap_or_default();
            let clean = match cb.as_str() {
                "taxonomy_meta_box_sanitize_cb_checkboxes" => taxonomy_meta_box_sanitize_cb_checkboxes(&terms),
                "taxonomy_meta_box_sanitize_cb_input" => taxonomy_meta_box_sanitize_cb_input(ctx, &taxonomy, &terms)?,
                _ => continue,
            };
            let ti = translated.entry("tax_input").or_insert_with(|| json!({}));
            if !ti.is_object() {
                *ti = json!({});
            }
            ti[taxonomy.as_str()] = clean;
        }
    }
    add_meta(ctx, post_id)?;
    rf_models::meta::update_post_meta(ctx, post_id, "_edit_last", json!(current_user_id(ctx)), &Value::Null)?;
    // The `strip_invalid_text_for_column()` retry of a failed update is not needed: the
    // posts table is utf8mb4 and RustFolio's update never fails on invalid text.
    let _ = rf_models::posts::insert::wp_update_post(ctx, &Value::Object(translated), true)?;
    _fix_attachment_links(ctx, post_id)?;
    crate::post_helpers::wp_set_post_lock(ctx, post_id);
    if can(ctx, &cap_of(ctx, &pt, "edit_others_posts")) && can(ctx, &cap_of(ctx, &pt, "publish_posts")) {
        if nonempty(&d, "sticky") {
            rf_models::posts::stick_post(ctx, post_id)?;
        } else {
            rf_models::posts::unstick_post(ctx, post_id)?;
        }
    }
    Ok(post_id)
}

/// `taxonomy_meta_box_sanitize_cb_checkboxes( $taxonomy, $terms )`.
pub fn taxonomy_meta_box_sanitize_cb_checkboxes(terms: &Value) -> Value {
    match terms {
        Value::Array(a) => Value::Array(a.iter().map(|v| json!(value_intval(v))).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), json!(value_intval(v)))).collect()),
        v => v.clone(),
    }
}

/// `taxonomy_meta_box_sanitize_cb_input( $taxonomy, $terms )`.
pub fn taxonomy_meta_box_sanitize_cb_input(ctx: &Ctx, taxonomy: &str, terms: &Value) -> RfResult<Value> {
    let list: Vec<Value> = match terms {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        v => {
            let comma = _x(ctx, ",", "tag delimiter");
            let mut t = to_php_string(v);
            if comma != "," {
                t = t.replace(&comma, ",");
            }
            t.trim_matches([' ', '\n', '\t', '\r', '\0', '\x0B', ',']).split(',').map(|s| json!(s)).collect()
        }
    };
    let mut clean = Vec::new();
    for term in list {
        if !truthy(&term) {
            continue;
        }
        let ids = match rf_models::terms::query::get_terms(ctx, &json!({"taxonomy": taxonomy, "name": term, "fields": "ids", "hide_empty": false}))? {
            Ok(rf_models::terms::query::TermsResult::Ids(ids)) => ids,
            _ => Vec::new(),
        };
        match ids.first() {
            Some(id) => clean.push(json!(id)),
            None => clean.push(term),
        }
    }
    Ok(Value::Array(clean))
}

/// `_wp_get_post_revision_version( $revision )` (by `post_name`).
pub fn wp_get_post_revision_version(post_name: &str) -> i64 {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^\d+-(?:autosave|revision)-v(\d+)$").expect("regex"));
    RE.captures(post_name).map(|c| rf_core::php::intval(&c[1])).unwrap_or(0)
}

/// `_wp_upgrade_revisions_of_post( $post, $revisions )` (wp-includes/revision.php).
pub fn wp_upgrade_revisions_of_post(ctx: &Ctx, post: &rf_models::types::Post, revisions: &[rf_models::types::Post]) -> RfResult<bool> {
    let lock = format!("revision-upgrade-{}", post.id);
    let now = ctx.time();
    let db = ctx.db();
    let inserted = db.query(
        &format!("INSERT IGNORE INTO `{}` (`option_name`, `option_value`, `autoload`) VALUES (?, ?, 'off') /* LOCK */", db.options()),
        (lock.clone(), now.to_string()),
    )?;
    if inserted == 0 {
        let locked = value_intval(&rf_core::options::get_option(ctx, &lock));
        if locked == 0 || locked > now - 3600 {
            return Ok(false);
        }
    }
    rf_core::options::update_option(ctx, &lock, json!(now), None)?;
    let mut add_last = true;
    let re = regex::Regex::new(r"^(\d+-(?:autosave|revision))[\d-]*$").expect("regex");
    for (i, this) in revisions.iter().enumerate() {
        let prev = revisions.get(i + 1);
        if wp_get_post_revision_version(&this.post_name) > 0 {
            add_last = false;
            continue;
        }
        let name = re.replace(&this.post_name, "${1}-v1").into_owned();
        let n = match prev.filter(|p| wp_get_post_revision_version(&p.post_name) < 1) {
            Some(p) => db.query(&format!("UPDATE `{}` SET `post_name` = ?, `post_author` = ? WHERE `ID` = ?", db.posts()), (name, p.post_author, this.id))?,
            None => db.query(&format!("UPDATE `{}` SET `post_name` = ? WHERE `ID` = ?", db.posts()), (name, this.id))?,
        };
        if n > 0 {
            rf_models::posts::clean_post_cache(ctx, this.id)?;
        }
    }
    rf_core::options::delete_option(ctx, &lock)?;
    if add_last {
        rf_models::revisions::wp_save_post_revision(ctx, post.id)?;
    }
    Ok(true)
}

/// `_fix_attachment_links( $post )`.
pub fn _fix_attachment_links(ctx: &Ctx, post_id: u64) -> RfResult<()> {
    let Some(p) = get_post(ctx, post_id) else { return Ok(()) };
    let mut content = p.post_content.clone();
    if !truthy(&rf_core::options::get_option(ctx, "permalink_structure")) || !["publish", "future", "private"].contains(&p.post_status.as_str()) {
        return Ok(());
    }
    if content.find("?attachment_id=").is_none_or(|i| i == 0) {
        return Ok(());
    }
    let links: Vec<(String, String)> = regex::Regex::new(r"<a ([^>]+)>[\s\S]+?</a>")
        .expect("regex")
        .captures_iter(&p.post_content)
        .map(|c| (c[0].to_string(), c[1].to_string()))
        .collect();
    if links.is_empty() {
        return Ok(());
    }
    let site_url = rf_core::links::home_url(ctx, "");
    let site_url = site_url[site_url.find("://").unwrap_or(0)..].to_string();
    let url_res = [
        regex::Regex::new(r#"href=(")[^"']*\?attachment_id=(\d+)[^"']*""#).expect("regex"),
        regex::Regex::new(r#"href=(')[^"']*\?attachment_id=(\d+)[^"']*'"#).expect("regex"),
    ];
    let rel_re = regex::Regex::new(r#"rel=["'][^"']*wp-att-(\d+)"#).expect("regex");
    let mut replace = String::new();
    for (link, attrs) in links {
        let pos = |needle: &str| attrs.find(needle).is_some_and(|i| i > 0);
        if !pos("?attachment_id=") || !pos("wp-att-") {
            continue;
        }
        let Some(url_match) = url_res.iter().filter_map(|r| r.captures(&attrs)).min_by_key(|c| c.get(0).map(|m| m.start()).unwrap_or(usize::MAX)) else { continue };
        let Some(rel_match) = rel_re.captures(&attrs) else { continue };
        let quote = url_match[1].to_string();
        let url_id = rf_core::php::intval(&url_match[2]);
        let rel_id = rf_core::php::intval(&rel_match[1]);
        if url_id == 0 || rel_id == 0 || url_id != rel_id || !url_match[0].contains(&site_url) {
            continue;
        }
        let href = format!("href={quote}{}{quote}", rf_rewrite::links::get_attachment_link(ctx, rf_rewrite::links::PostArg::Id(url_id as u64), false));
        replace = link.replace(&url_match[0], &href);
        content = content.replace(&link, &replace);
    }
    if !replace.is_empty() {
        let mut v = p.to_value();
        v["post_content"] = json!(content);
        if let Err(err) = rf_models::posts::insert::wp_update_post(ctx, &v, true)? {
            tracing::debug!("_fix_attachment_links: {}", err.get_error_message());
        }
    }
    Ok(())
}

/// `wp_write_post()` (reads `$_POST`).
pub fn wp_write_post(ctx: &Ctx, mut d: Data) -> RfResult<Result<u64, WpError>> {
    let pt = if d.contains_key("post_type") { s(&d, "post_type") } else { "post".to_string() };
    let ptype = rf_models::post_types::get_post_type_object(ctx, &pt).cloned();
    let edit_posts = ptype.as_ref().and_then(|p| p.cap.get("edit_posts").cloned()).unwrap_or_default();
    if !can(ctx, &edit_posts) {
        return Ok(Err(if ptype.as_ref().is_some_and(|p| p.name == "page") {
            WpError::new("edit_pages", __(ctx, "Sorry, you are not allowed to create pages on this site."))
        } else {
            WpError::new("edit_posts", __(ctx, "Sorry, you are not allowed to create posts or drafts on this site."))
        }));
    }
    d.insert("post_mime_type".into(), json!(""));
    d.remove("filter");
    if d.contains_key("post_ID") {
        return Ok(Ok(edit_post(ctx, d)?));
    }
    match s(&d, "visibility").as_str() {
        "public" if d.contains_key("visibility") => {
            d.insert("post_password".into(), json!(""));
        }
        "password" => {
            d.remove("sticky");
        }
        "private" => {
            d.insert("post_status".into(), json!("private"));
            d.insert("post_password".into(), json!(""));
            d.remove("sticky");
        }
        _ => {}
    }
    let translated = match wp_translate_postdata(ctx, false, d)? {
        Ok(t) => t,
        Err(e) => return Ok(Err(e)),
    };
    let translated = wp_get_allowed_postdata(translated);
    let post_id = match rf_models::posts::insert::wp_insert_post(ctx, &Value::Object(translated), true)? {
        Ok(id) => id,
        Err(e) => return Ok(Err(e)),
    };
    if post_id == 0 {
        return Ok(Ok(0));
    }
    add_meta(ctx, post_id)?;
    rf_models::meta::add_post_meta(ctx, post_id, "_edit_last", json!(current_user_id(ctx)), false)?;
    _fix_attachment_links(ctx, post_id)?;
    crate::post_helpers::wp_set_post_lock(ctx, post_id);
    Ok(Ok(post_id))
}

/// `write_post()`: [`wp_write_post`], `wp_die()` on error.
pub fn write_post(ctx: &Ctx, d: Data) -> RfResult<u64> {
    match wp_write_post(ctx, d)? {
        Ok(id) => Ok(id),
        Err(e) => Err(die(ctx, e.get_error_message())),
    }
}

/// The result of [`bulk_edit_posts`].
#[derive(Default, Debug)]
pub struct BulkEditResult {
    pub updated: Vec<u64>,
    pub skipped: Vec<u64>,
    pub locked: Vec<u64>,
}

fn as_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        Value::Null => Vec::new(),
        v => vec![v.clone()],
    }
}

/// `bulk_edit_posts( $post_data )`.
pub fn bulk_edit_posts(ctx: &Ctx, data: &Data) -> RfResult<BulkEditResult> {
    let mut d = data.clone();
    let pt = d.get("post_type").map(to_php_string).unwrap_or_else(|| "post".into());
    let Some(ptype) = rf_models::post_types::get_post_type_object(ctx, &pt).cloned() else {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit posts.")));
    };
    let pcap = |c: &str| ptype.cap.get(c).cloned().unwrap_or_else(|| c.to_string());
    if !can(ctx, &pcap("edit_posts")) {
        let m = if ptype.name == "page" { "Sorry, you are not allowed to edit pages." } else { "Sorry, you are not allowed to edit posts." };
        return Err(die(ctx, &__(ctx, m)));
    }
    if s(&d, "_status") == "-1" {
        d.remove("post_status");
    } else {
        d.insert("post_status".into(), d.get("_status").cloned().unwrap_or(Value::Null));
    }
    d.remove("_status");
    if nonempty(&d, "post_status") {
        let st = sanitize_key(ctx, &s(&d, "post_status"));
        if st == "inherit" {
            d.remove("post_status");
        } else {
            d.insert("post_status".into(), json!(st));
        }
    }
    let post_ids: Vec<i64> = as_list(d.get("post").unwrap_or(&Value::Null)).iter().map(value_intval).collect();
    for f in ["post_author", "post_status", "post_password", "post_parent", "page_template", "comment_status", "ping_status", "keep_private", "tax_input", "post_category", "sticky", "post_format"] {
        if let Some(Value::String(v)) = d.get(f)
            && (v.is_empty() || v == "-1")
        {
            d.remove(f);
        }
    }
    let mut new_cats: Option<Vec<u64>> = None;
    if let Some(v) = d.get("post_category").cloned() {
        match v {
            Value::Array(a) if !a.is_empty() => new_cats = Some(a.iter().map(absint).collect()),
            Value::Object(m) if !m.is_empty() => new_cats = Some(m.values().map(absint).collect()),
            _ => {
                d.remove("post_category");
            }
        }
    }
    let mut tax_input: Map<String, Value> = Map::new();
    if let Some(Value::Object(ti)) = d.get("tax_input") {
        for (tax, terms) in ti {
            if !truthy(terms) {
                continue;
            }
            if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, tax) {
                tax_input.insert(tax.clone(), json!(as_list(terms).iter().map(absint).collect::<Vec<_>>()));
            } else {
                let mut t = to_php_string(terms);
                let comma = _x(ctx, ",", "tag delimiter");
                if comma != "," {
                    t = t.replace(&comma, ",");
                }
                let trimmed = t.trim_matches(|c: char| " \n\t\r\0\x0B,".contains(c));
                tax_input.insert(tax.clone(), json!(trimmed.split(',').collect::<Vec<_>>()));
            }
        }
    }
    let mut children: Option<Vec<i64>> = None;
    if d.get("post_parent").is_some_and(|v| value_intval(v) != 0) {
        let mut parent = value_intval(&d["post_parent"]);
        let rows = ctx.db().get_results(&format!("SELECT ID, post_parent FROM {}posts WHERE post_type = 'page'", ctx.db().prefix), ())?;
        let mut ch = Vec::new();
        let mut i = 0;
        while i < 50 && parent > 0 {
            ch.push(parent);
            for r in &rows {
                if r.i64("ID") == parent {
                    parent = r.i64("post_parent");
                    break;
                }
            }
            i += 1;
        }
        children = Some(ch);
    }
    let mut res = BulkEditResult::default();
    let shared = d.clone();
    for pid in post_ids {
        let mut pd = shared.clone();
        let post_id = pid.max(0) as u64;
        let ptype_of = rf_models::posts::get_post_type(ctx, post_id)?.and_then(|t| rf_models::post_types::get_post_type_object(ctx, &t).cloned());
        if ptype_of.is_none() || children.as_ref().is_some_and(|c| c.contains(&pid)) || !can_id(ctx, "edit_post", post_id) {
            res.skipped.push(post_id);
            continue;
        }
        if rf_models::posts::extras::wp_check_post_lock(ctx, post_id)?.is_some() {
            res.locked.push(post_id);
            continue;
        }
        let Some(post) = get_post(ctx, post_id) else { continue };
        let tax_names = rf_models::taxonomies::get_object_taxonomies(ctx, &[&post.post_type]);
        let mut pd_tax: Map<String, Value> = pd.get("tax_input").and_then(|v| v.as_object().cloned()).unwrap_or_default();
        for tn in &tax_names {
            let Some(tax) = rf_models::taxonomies::get_taxonomy(ctx, tn) else { continue };
            if !tax.show_in_quick_edit {
                continue;
            }
            let new_terms: Vec<Value> = match tax_input.get(tn) {
                Some(v) if can(ctx, &tax.cap.get("assign_terms").cloned().unwrap_or_default()) => as_list(v),
                _ => Vec::new(),
            };
            let fields = if tax.hierarchical { "ids" } else { "names" };
            let mut current: Vec<Value> = match rf_models::terms::wp_get_object_terms(ctx, &[post_id], &[tn], &json!({"fields": fields}))? {
                Ok(rf_models::terms::query::TermsResult::Ids(i)) => i.into_iter().map(|x| json!(x)).collect(),
                Ok(rf_models::terms::query::TermsResult::Strings(i)) => i.into_iter().map(|x| json!(x)).collect(),
                _ => Vec::new(),
            };
            current.extend(new_terms);
            pd_tax.insert(tn.clone(), Value::Array(current));
        }
        if let Some(nc) = &new_cats
            && tax_names.iter().any(|t| t == "category")
        {
            let cats: Vec<u64> = match rf_models::terms::wp_get_post_categories(ctx, post_id, &json!({}))? {
                Ok(rf_models::terms::query::TermsResult::Ids(i)) => i,
                _ => Vec::new(),
            };
            let indeterminate: Vec<u64> = match pd.get("indeterminate_post_category") {
                Some(Value::Array(a)) => a.iter().map(absint).collect(),
                Some(Value::Object(m)) => m.values().map(absint).collect(),
                _ => Vec::new(),
            };
            let mut merged: Vec<u64> = cats.iter().filter(|c| indeterminate.contains(c)).copied().collect();
            merged.extend(nc.iter().filter(|c| !indeterminate.contains(c)).copied());
            let mut uniq: Vec<u64> = Vec::new();
            for c in merged {
                if !uniq.contains(&c) {
                    uniq.push(c);
                }
            }
            pd.insert("post_category".into(), json!(uniq));
            pd_tax.remove("category");
        }
        if !pd_tax.is_empty() || pd.contains_key("tax_input") {
            pd.insert("tax_input".into(), Value::Object(pd_tax));
        }
        pd.insert("post_ID".into(), json!(post_id));
        pd.insert("post_type".into(), json!(post.post_type));
        pd.insert("post_mime_type".into(), json!(post.post_mime_type));
        for f in ["comment_status", "ping_status", "post_author"] {
            if !pd.contains_key(f) {
                let v = match f {
                    "comment_status" => json!(post.comment_status),
                    "ping_status" => json!(post.ping_status),
                    _ => json!(post.post_author),
                };
                pd.insert(f.into(), v);
            }
        }
        let mut pd = match wp_translate_postdata(ctx, true, pd)? {
            Ok(p) => wp_get_allowed_postdata(p),
            Err(_) => {
                res.skipped.push(post_id);
                continue;
            }
        };
        if shared.contains_key("post_format") {
            let _ = rf_models::posts::formats::set_post_format(ctx, post_id, &s(&shared, "post_format"))?;
        }
        if let Some(Value::Object(t)) = pd.get_mut("tax_input") {
            t.remove("post_format");
        }
        if ["future", "draft"].contains(&post.post_status.as_str()) && s(&pd, "post_status") == "publish" {
            pd.insert("post_date".into(), json!(rf_l10n::current_time(ctx, "mysql", false)));
            pd.insert("post_date_gmt".into(), json!(""));
        }
        let new_id = rf_models::posts::insert::wp_update_post(ctx, &Value::Object(pd.clone()), true)?.unwrap_or(0);
        rf_models::meta::update_post_meta(ctx, new_id, "_edit_last", json!(current_user_id(ctx)), &Value::Null)?;
        res.updated.push(new_id);
        if pd.contains_key("sticky") && can(ctx, &pcap("edit_others_posts")) {
            if s(&pd, "sticky") == "sticky" {
                rf_models::posts::stick_post(ctx, new_id)?;
            } else {
                rf_models::posts::unstick_post(ctx, new_id)?;
            }
        }
    }
    do_action(ctx, "bulk_edit_posts", &[json!(res.updated), Value::Object(shared)]);
    Ok(res)
}

/// `wp_ajax_inline_save()`.
pub fn wp_ajax_inline_save(ctx: &Ctx) -> RfResult<()> {
    rf_auth::nonces::check_ajax_referer(ctx, "inlineeditnonce", Some("_inline_edit"), true)?;
    let ajax_die = |ctx: &Ctx, m: &str| rf_auth::die::wp_die(ctx, m, "", rf_auth::die::DieArgs::default());
    let pid = post(ctx, "post_ID").map(|v| rf_core::php::intval(&v)).unwrap_or(0);
    if pid == 0 {
        return Err(ajax_die(ctx, ""));
    }
    let post_id = pid.max(0) as u64;
    let is_page = post(ctx, "post_type").as_deref() == Some("page");
    if is_page {
        if !can_id(ctx, "edit_page", post_id) {
            return Err(ajax_die(ctx, &__(ctx, "Sorry, you are not allowed to edit this page.")));
        }
    } else if !can_id(ctx, "edit_post", post_id) {
        return Err(ajax_die(ctx, &__(ctx, "Sorry, you are not allowed to edit this post.")));
    }
    if let Some(last) = rf_models::posts::extras::wp_check_post_lock(ctx, post_id)? {
        let name = rf_models::users::get_userdata(ctx, last)?.map(|u| u.display_name).unwrap_or_else(|| __(ctx, "Someone"));
        let tpl = if is_page {
            __(ctx, "Saving is disabled: %s is currently editing this page.")
        } else {
            __(ctx, "Saving is disabled: %s is currently editing this post.")
        };
        ctx.echo(&sprintf(&tpl, &[&esc_html(ctx, &name)]));
        return Err(ajax_die(ctx, ""));
    }
    let mut data: Data = ctx.req.post.as_object().cloned().unwrap_or_default();
    let Some(p) = get_post(ctx, post_id) else { return Err(ajax_die(ctx, "")) };
    data.insert("content".into(), json!(p.post_content));
    data.insert("excerpt".into(), json!(p.post_excerpt));
    data.insert("user_ID".into(), json!(current_user_id(ctx)));
    if let Some(v) = data.get("post_parent").cloned() {
        data.insert("parent_id".into(), v);
    }
    if s(&data, "keep_private") == "private" {
        data.insert("visibility".into(), json!("private"));
        data.insert("post_status".into(), json!("private"));
    } else if let Some(v) = data.get("_status").cloned() {
        data.insert("post_status".into(), v);
    }
    if !nonempty(&data, "comment_status") {
        data.insert("comment_status".into(), json!("closed"));
    }
    if !nonempty(&data, "ping_status") {
        data.insert("ping_status".into(), json!("closed"));
    }
    if let Some(Value::Object(ti)) = data.get("tax_input").cloned().filter(truthy) {
        let mut ti2 = ti.clone();
        for tax in ti.keys() {
            let show = rf_models::taxonomies::get_taxonomy(ctx, tax).is_some_and(|t| t.show_in_quick_edit);
            if !truthy(&apply_filters(ctx, "quick_edit_show_taxonomy", json!(show), &[json!(tax), json!(p.post_type)])) {
                ti2.remove(tax);
            }
        }
        data.insert("tax_input".into(), Value::Object(ti2));
    }
    if nonempty(&data, "post_name") && ["draft", "pending"].contains(&p.post_status.as_str()) {
        let slug = rf_models::posts::insert::wp_unique_post_slug(ctx, &s(&data, "post_name"), p.id, "publish", &p.post_type, p.post_parent)?;
        data.insert("post_name".into(), json!(slug));
    }
    edit_post(ctx, data)?;
    let screen = post(ctx, "screen").unwrap_or_default();
    let mut table = crate::posts_list::WpPostsListTable::new(ctx, Some(&screen))?;
    let mode = if post(ctx, "post_view").as_deref() == Some("excerpt") { "excerpt" } else { "list" };
    crate::state::with_state(ctx, |s| s.mode = mode.to_string());
    let mut level = 0;
    if rf_models::post_types::is_post_type_hierarchical(ctx, &table.post_type) {
        let mut parent = get_post(ctx, post_id).map(|p| p.post_parent).unwrap_or(0);
        while parent > 0 {
            parent = get_post(ctx, parent).map(|p| p.post_parent).unwrap_or(0);
            level += 1;
        }
    }
    table.display_given_rows(ctx, post_id, level);
    Err(ajax_die(ctx, ""))
}
