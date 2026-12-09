//! Content Ajax actions of `wp-admin/includes/ajax-actions.php`: `menu-quick-search`,
//! `dashboard-widgets`, `parse-embed`, `set-post-thumbnail`, `get-post-thumbnail-html` and
//! `save-attachment`, plus `_wp_post_thumbnail_html()` / `get_upload_iframe_src()`.

use crate::slots::ContentSlots;
use crate::util::*;
use rf_admin::ajax::{wp_send_json_error, wp_send_json_success};
use rf_auth::die::{DieArgs, wp_die};
use rf_auth::nonces::check_ajax_referer;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{absint, intval, to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfError, RfResult, Value, json};
use rf_models::types::{Post, Term};

fn ajax_die(ctx: &Ctx, m: &str) -> RfError {
    wp_die(ctx, m, "", DieArgs::default())
}

fn slots(ctx: &Ctx) -> Option<&ContentSlots> {
    ctx.reg::<ContentSlots>()
}

// ---------------------------------------------------------------------------------------
// menu-quick-search
// ---------------------------------------------------------------------------------------

/// `wp_setup_nav_menu_item( $menu_item )` through the `setup_nav_menu_item` slot; the
/// fallback handles the plain post / term objects the admin passes in.
pub fn wp_setup_nav_menu_item(ctx: &Ctx, item: Value) -> Value {
    if let Some(f) = slots(ctx).and_then(|s| s.setup_nav_menu_item.clone()) {
        return f(ctx, item);
    }
    let mut m = item.as_object().cloned().unwrap_or_default();
    let gs = |m: &Map<String, Value>, k: &str| m.get(k).map(to_php_string).unwrap_or_default();
    if m.get("post_type").is_some_and(|v| !v.is_null()) {
        let id = value_intval(m.get("ID").unwrap_or(&Value::Null));
        m.insert("db_id".into(), json!(0));
        m.insert("menu_item_parent".into(), json!(0));
        m.insert("object_id".into(), json!(id));
        m.insert("type".into(), json!("post_type"));
        let pt = gs(&m, "post_type");
        let obj = rf_models::post_types::get_post_type_object(ctx, &pt);
        m.insert("object".into(), json!(obj.map(|o| o.name.clone()).unwrap_or_default()));
        m.insert("type_label".into(), json!(obj.and_then(|o| o.labels.get("singular_name").cloned()).unwrap_or_default()));
        if gs(&m, "post_title").is_empty() {
            m.insert("post_title".into(), json!(sprintf(&__(ctx, "#%d (no title)"), &[&id.to_string()])));
        }
        m.insert("title".into(), m.get("post_title").cloned().unwrap_or_default());
        m.insert("url".into(), json!(get_permalink(ctx, id.max(0) as u64)));
        m.insert("target".into(), json!(""));
        m.insert("attr_title".into(), apply_filters(ctx, "nav_menu_attr_title", json!(""), &[]));
        m.insert("description".into(), apply_filters(ctx, "nav_menu_description", json!(""), &[]));
        m.insert("classes".into(), json!([]));
        m.insert("xfn".into(), json!(""));
    } else if m.get("taxonomy").is_some_and(|v| !v.is_null()) {
        let term_id = value_intval(m.get("term_id").unwrap_or(&Value::Null));
        let tax = gs(&m, "taxonomy");
        m.insert("ID".into(), json!(term_id));
        m.insert("db_id".into(), json!(0));
        m.insert("menu_item_parent".into(), json!(0));
        m.insert("object_id".into(), json!(term_id));
        m.insert("post_parent".into(), json!(value_intval(m.get("parent").unwrap_or(&Value::Null))));
        m.insert("type".into(), json!("taxonomy"));
        let obj = rf_models::taxonomies::get_taxonomy(ctx, &tax);
        m.insert("object".into(), json!(obj.as_ref().map(|o| o.name.clone()).unwrap_or_default()));
        m.insert("type_label".into(), json!(obj.as_ref().and_then(|o| o.labels.get("singular_name").cloned()).unwrap_or_default()));
        m.insert("title".into(), m.get("name").cloned().unwrap_or_default());
        let url = rf_rewrite::links::get_term_link(ctx, rf_rewrite::links::TermArg::Id(term_id.max(0) as u64), &tax).unwrap_or_default();
        m.insert("url".into(), json!(url));
        m.insert("target".into(), json!(""));
        m.insert("attr_title".into(), json!(""));
        let desc = rf_models::terms::get_term_field(ctx, "description", term_id.max(0) as u64, &tax, "display").unwrap_or_default();
        m.insert("description".into(), desc);
        m.insert("classes".into(), json!([]));
        m.insert("xfn".into(), json!(""));
    }
    apply_filters(ctx, "wp_setup_nav_menu_item", Value::Object(m), &[])
}

fn hsc(s: &str) -> String {
    rf_formatting::phpfn::htmlspecialchars(s, rf_formatting::phpfn::Quotes::Both, rf_formatting::phpfn::DocType::Html401, true)
}

/// `Walker_Nav_Menu_Checklist::start_el()` + `Walker_Nav_Menu::end_el()` for one top-level
/// item (`walk_nav_menu_tree( array( $item ), 0, $args )`).
fn checklist_item(ctx: &Ctx, placeholder: &mut i64, item: &Value, post: Option<&Post>) -> String {
    let gs = |k: &str| item.get(k).map(to_php_string).unwrap_or_default();
    *placeholder = if *placeholder < 0 { *placeholder - 1 } else { -1 };
    let possible_object_id = if gs("post_type") == "nav_menu_item" { value_intval(item.get("object_id").unwrap_or(&Value::Null)) } else { *placeholder };
    let id = value_intval(item.get("ID").unwrap_or(&Value::Null));
    let possible_db_id = if id != 0 && possible_object_id > 0 { id } else { 0 };
    let mut o = String::from("<li><label class=\"menu-item-title\"><input type=\"checkbox\" class=\"menu-item-checkbox");
    if item.get("front_or_home").is_some_and(truthy) {
        o.push_str(" add-to-top");
    }
    o.push_str(&format!("\" name=\"menu-item[{possible_object_id}][menu-item-object-id]\" value=\"{}\" /> ", esc_attr(ctx, &gs("object_id"))));
    let label = gs("label");
    let has_post_type = item.get("post_type").is_some_and(|v| !v.is_null());
    let title = if !label.is_empty() {
        label.clone()
    } else if has_post_type {
        apply_filters_str(ctx, "the_title", gs("post_title"), &[json!(id)])
    } else {
        gs("title")
    };
    o.push_str(&esc_html(ctx, &title));
    if label.is_empty() && gs("post_type") == "page"
        && let Some(p) = post {
            o.push_str(&crate::post_helpers::post_states_html(ctx, p));
        }
    o.push_str("</label>");
    let field = |class: &str, name: &str, v: String| format!("<input type=\"hidden\" class=\"menu-item-{class}\" name=\"menu-item[{possible_object_id}][menu-item-{name}]\" value=\"{v}\" />");
    o.push_str(&field("db-id", "db-id", possible_db_id.to_string()));
    o.push_str(&field("object", "object", esc_attr(ctx, &gs("object"))));
    o.push_str(&field("parent-id", "parent-id", esc_attr(ctx, &gs("menu_item_parent"))));
    o.push_str(&field("type", "type", esc_attr(ctx, &gs("type"))));
    o.push_str(&field("title", "title", hsc(&gs("title"))));
    o.push_str(&field("url", "url", esc_url(ctx, &gs("url"))));
    o.push_str(&field("target", "target", esc_attr(ctx, &gs("target"))));
    o.push_str(&field("attr-title", "attr-title", hsc(&gs("attr_title"))));
    let classes: Vec<String> = item.get("classes").and_then(Value::as_array).map(|a| a.iter().map(to_php_string).collect()).unwrap_or_default();
    o.push_str(&field("classes", "classes", hsc(&classes.join(" "))));
    o.push_str(&field("xfn", "xfn", hsc(&gs("xfn"))));
    o.push_str("</li>\n");
    o
}

fn term_value(t: &Term) -> Value {
    serde_json::to_value(t).unwrap_or_default()
}

/// `_wp_ajax_menu_quick_search( $request )`.
pub fn wp_ajax_menu_quick_search_inner(ctx: &Ctx, request: &Map<String, Value>) -> RfResult<()> {
    let rs = |k: &str| request.get(k).map(to_php_string).unwrap_or_default();
    let ty = rs("type");
    let object_type = rs("object_type");
    let query = rs("q");
    let mut format = rs("response-format");
    if format != "json" && format != "markup" {
        format = "json".into();
    }
    let markup = format == "markup";
    let mut placeholder = 0i64;
    let echo_post = |ctx: &Ctx, placeholder: &mut i64, p: &Post, pt_label: &str| {
        if markup {
            let item = wp_setup_nav_menu_item(ctx, p.to_value());
            ctx.echo(&checklist_item(ctx, placeholder, &item, Some(p)));
        } else {
            let v = json!({"ID": p.id, "post_title": get_the_title(ctx, p.id), "post_type": pt_label});
            ctx.echo(&rf_core::util::wp_json_encode(&v));
            ctx.echo("\n");
        }
    };
    let echo_term = |ctx: &Ctx, placeholder: &mut i64, t: &Term, tax: &str| {
        if markup {
            let item = wp_setup_nav_menu_item(ctx, term_value(t));
            ctx.echo(&checklist_item(ctx, placeholder, &item, None));
        } else {
            let v = json!({"ID": t.term_id, "post_title": t.name, "post_type": tax});
            ctx.echo(&rf_core::util::wp_json_encode(&v));
            ctx.echo("\n");
        }
    };
    if ty == "get-post-item" {
        let Some(idv) = request.get("ID") else { return Ok(()) };
        let object_id = value_intval(idv).max(0) as u64;
        if rf_models::post_types::post_type_exists(ctx, &object_type) {
            if let Some(p) = get_post(ctx, object_id) {
                let pt = rf_models::posts::get_post_type(ctx, object_id)?.unwrap_or_default();
                echo_post(ctx, &mut placeholder, &p, &pt);
            }
        } else if rf_models::taxonomies::taxonomy_exists(ctx, &object_type)
            && let Some(t) = rf_models::terms::get_term(ctx, object_id, &object_type)? {
                echo_term(ctx, &mut placeholder, &t, &object_type);
            }
        return Ok(());
    }
    let re = regex::Regex::new(r"quick-search-(posttype|taxonomy)-([a-zA-Z0-9_-]*)\b").unwrap();
    let Some(c) = re.captures(&ty) else { return Ok(()) };
    let (kind, name) = (c[1].to_string(), c[2].to_string());
    if kind == "posttype" {
        let Some(_obj) = rf_models::post_types::get_post_type_object(ctx, &name) else { return Ok(()) };
        let qa = json!({
            "no_found_rows": true,
            "update_post_meta_cache": false,
            "update_post_term_cache": false,
            "posts_per_page": 10,
            "post_type": name,
            "s": query,
            "search_columns": ["post_title"],
        });
        let mut args = apply_filters(ctx, "wp_ajax_menu_quick_search_args", qa, &[]).as_object().cloned().unwrap_or_default();
        // `_wp_nav_menu_meta_box_object()`'s `_default_query`.
        match name.as_str() {
            "page" => {
                args.insert("orderby".into(), json!("menu_order title"));
                args.insert("post_status".into(), json!("publish"));
            }
            _ => {
                args.insert("post_status".into(), json!("publish"));
            }
        }
        let q = rf_query::query::WpQuery::new(ctx, &Value::Object(args));
        for p in q.posts() {
            let p = get_post(ctx, p.id).unwrap_or(p);
            echo_post(ctx, &mut placeholder, &p, &name);
        }
    } else {
        let r = rf_models::terms::query::get_terms(ctx, &json!({"taxonomy": name, "name__like": query, "number": 10, "hide_empty": false}))?;
        if let Ok(rf_models::terms::query::TermsResult::Terms(terms)) = r {
            for t in &terms {
                echo_term(ctx, &mut placeholder, t, &name);
            }
        }
    }
    Ok(())
}

/// `wp_ajax_menu_quick_search()`.
pub fn wp_ajax_menu_quick_search(ctx: &Ctx) -> RfResult<()> {
    if !can(ctx, "edit_theme_options") {
        return Err(ajax_die(ctx, "-1"));
    }
    let request = ctx.req.post.as_object().cloned().unwrap_or_default();
    wp_ajax_menu_quick_search_inner(ctx, &request)?;
    Err(ajax_die(ctx, ""))
}

// ---------------------------------------------------------------------------------------
// dashboard-widgets
// ---------------------------------------------------------------------------------------

/// `wp_widget_rss_output( $url, $args )` through the `rss_output` slot. Fallback: the
/// `fetch_feed()` HTTP request; a transport error prints the "RSS Error" paragraph (as PHP),
/// a fetched feed prints the "feed is down" list (no feed parser in the fallback).
pub fn wp_widget_rss_output(ctx: &Ctx, url: &str, args: &Value) {
    if let Some(f) = slots(ctx).and_then(|s| s.rss_output.clone()) {
        return f(ctx, url, args);
    }
    let http = rf_core::http_api::HttpArgs { timeout: Some(10.0), ..Default::default() };
    let err = match rf_core::http_api::wp_safe_remote_get(ctx, url, http) {
        Err(e) => Some(format!("WP HTTP Error: {}", e.get_error_message())),
        Ok(r) if !(200..300).contains(&r.code) => Some(format!("WP HTTP Error: {}", r.message)),
        Ok(_) => None,
    };
    match err {
        Some(msg) => {
            if ctx.is_admin() || can(ctx, "manage_options") {
                ctx.echo(&format!("<p><strong>{}</strong> {}</p>", __(ctx, "RSS Error:"), esc_html(ctx, &msg)));
            }
        }
        None => ctx.echo(&format!("<ul><li>{}</li></ul>", __(ctx, "An error has occurred, which probably means the feed is down. Try again later."))),
    }
}

/// `wp_dashboard_primary()` (Ajax path of `wp_dashboard_cached_rss_widget()`).
pub fn wp_dashboard_primary(ctx: &Ctx) -> RfResult<()> {
    let news = json!({
        "link": apply_filters(ctx, "dashboard_primary_link", json!(__(ctx, "https://wordpress.org/news/")), &[]),
        "url": apply_filters(ctx, "dashboard_primary_feed", json!(__(ctx, "https://wordpress.org/news/feed/")), &[]),
        "title": apply_filters(ctx, "dashboard_primary_title", json!(__(ctx, "WordPress Blog")), &[]),
        "items": 2, "show_summary": 0, "show_author": 0, "show_date": 0,
    });
    let planet = json!({
        "link": apply_filters(ctx, "dashboard_secondary_link", json!(__(ctx, "https://planet.wordpress.org/")), &[]),
        "url": apply_filters(ctx, "dashboard_secondary_feed", json!(__(ctx, "https://planet.wordpress.org/feed/")), &[]),
        "title": apply_filters(ctx, "dashboard_secondary_title", json!(__(ctx, "Other WordPress News")), &[]),
        "items": apply_filters(ctx, "dashboard_secondary_items", json!(3), &[]),
        "show_summary": 0, "show_author": 0, "show_date": 0,
    });
    let locale = rf_l10n::l10n::get_user_locale(ctx, current_user_id(ctx));
    let cache_key = format!("dash_v2_{}", rf_core::util::md5_hex(format!("dashboard_primary_{locale}").as_bytes()));
    let cached = rf_core::options::get_transient(ctx, &cache_key);
    if cached != Value::Bool(false) {
        ctx.echo(&to_php_string(&cached));
        return Ok(());
    }
    let out = ctx.capture(|| {
        for (ty, mut args) in [("news", news), ("planet", planet)] {
            if let Some(m) = args.as_object_mut() {
                m.insert("type".into(), json!(ty));
            }
            ctx.echo("<div class=\"rss-widget\">");
            let url = args.get("url").map(to_php_string).unwrap_or_default();
            wp_widget_rss_output(ctx, &url, &args);
            ctx.echo("</div>");
        }
    });
    ctx.echo(&out);
    rf_core::options::set_transient(ctx, &cache_key, json!(out), 12 * 3600)?;
    Ok(())
}

/// `wp_ajax_dashboard_widgets()`.
pub fn wp_ajax_dashboard_widgets(ctx: &Ctx) -> RfResult<()> {
    if get(ctx, "widget").as_deref() == Some("dashboard_primary") {
        wp_dashboard_primary(ctx)?;
    }
    Err(ajax_die(ctx, ""))
}

// ---------------------------------------------------------------------------------------
// parse-embed
// ---------------------------------------------------------------------------------------

/// `wp_ajax_parse_embed()`.
pub fn wp_ajax_parse_embed(ctx: &Ctx) -> RfResult<()> {
    let shortcode = post(ctx, "shortcode").unwrap_or_default();
    if shortcode.is_empty() || shortcode == "0" {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let post_id = post(ctx, "post_ID").map(|v| intval(&v)).unwrap_or(0);
    if post_id > 0 {
        let Some(p) = get_post(ctx, post_id as u64) else { return Err(wp_send_json_error(ctx, None, None)) };
        if !can_id(ctx, "edit_post", p.id) {
            return Err(wp_send_json_error(ctx, None, None));
        }
        rf_query::state::set_global_post(ctx, Some(p.clone()));
        rf_query::conditionals::setup_postdata(ctx, &p);
    } else if !can(ctx, "edit_posts") {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let names = rf_formatting::shortcodes::shortcode_tag_names(ctx);
    let first = rf_formatting::shortcodes::find_shortcodes(&shortcode, &names).into_iter().next();
    let atts = rf_formatting::shortcodes::shortcode_parse_atts(first.as_ref().map(|m| m.attrs.as_str()).unwrap_or(""));
    let url = match first.as_ref().and_then(|m| m.content.clone()).filter(|c| !c.is_empty() && c != "0") {
        Some(c) => c,
        None => atts.get("src").filter(|s| !s.is_empty() && *s != "0").unwrap_or("").to_string(),
    };
    rf_media::embed::with_embed(ctx, |e| {
        e.return_false_on_fail = true;
        if post_id == 0 {
            e.usecache = false;
        }
    });
    let ssl = rf_core::links::is_ssl(ctx);
    let mut parsed = String::new();
    let mut no_ssl_support = false;
    if ssl && url.starts_with("http://") {
        let re = regex::Regex::new(r"(?i)^(\[embed[^\]]*\])http://").unwrap();
        let ssl_sc = re.replace(&shortcode, "${1}https://").into_owned();
        parsed = rf_media::embed::run_shortcode(ctx, &ssl_sc);
        if parsed.is_empty() {
            no_ssl_support = true;
        }
    }
    if !url.is_empty() && parsed.is_empty() {
        parsed = rf_media::embed::run_shortcode(ctx, &shortcode);
    }
    if parsed.is_empty() {
        let msg = sprintf(&__(ctx, "%s failed to embed."), &[&format!("<code>{}</code>", esc_html(ctx, &url))]);
        return Err(wp_send_json_error(ctx, Some(json!({"type": "not-embeddable", "message": msg})), None));
    }
    if rf_formatting::shortcodes::has_shortcode(ctx, &parsed, "audio") || rf_formatting::shortcodes::has_shortcode(ctx, &parsed, "video") {
        let styles: String = rf_media::shortcodes::wpview_media_sandbox_styles(ctx).iter().map(|s| format!("<link rel=\"stylesheet\" href=\"{s}\" />")).collect();
        let html = rf_formatting::shortcodes::do_shortcode(ctx, &parsed, false);
        rf_assets::scripts::wp_scripts(ctx).borrow_mut().deps.done.clear();
        let scripts = ctx.capture(|| {
            rf_assets::scripts::wp_print_scripts(ctx, Some(vec!["mediaelement-vimeo".to_string(), "wp-mediaelement".to_string()]));
        });
        parsed = format!("{styles}{html}{scripts}");
    }
    let insecure = regex::Regex::new(r#"<(iframe|script|embed) [^>]*src="http://"#).unwrap().is_match(&parsed)
        || regex::Regex::new(r#"<link [^>]*href="http://"#).unwrap().is_match(&parsed);
    if no_ssl_support || (ssl && insecure) {
        return Err(wp_send_json_error(ctx, Some(json!({"type": "not-ssl", "message": __(ctx, "This preview is unavailable in the editor.")})), None));
    }
    let last_attr = rf_media::embed::with_embed(ctx, |e| e.last_attr.clone());
    let mut ret = json!({"body": parsed, "attr": last_attr});
    if parsed.contains("class=\"wp-embedded-content") {
        let script_debug = ctx.constant("SCRIPT_DEBUG").is_some_and(|v| truthy(&v));
        let src = rf_core::links::includes_url(ctx, if script_debug { "js/wp-embed.js" } else { "js/wp-embed.min.js" });
        ret["head"] = json!(format!("<script src=\"{src}\"></script>"));
        ret["sandbox"] = json!(true);
    }
    Err(wp_send_json_success(ctx, Some(ret), None))
}

// ---------------------------------------------------------------------------------------
// Featured image
// ---------------------------------------------------------------------------------------

/// `get_upload_iframe_src( $type, $post_id, $tab )`.
pub fn get_upload_iframe_src(ctx: &Ctx, ty: &str, post_id: u64, tab: &str) -> String {
    let mut src = rf_core::util::add_query_arg(&[("post_id", Some(&post_id.to_string()))], &admin_url(ctx, "media-upload.php"));
    if !ty.is_empty() && ty != "media" {
        src = rf_core::util::add_query_arg(&[("type", Some(ty))], &src);
    }
    if !tab.is_empty() {
        src = rf_core::util::add_query_arg(&[("tab", Some(tab))], &src);
    }
    let src = apply_filters_str(ctx, &format!("{}_upload_iframe_src", if ty.is_empty() { "media" } else { ty }), src, &[]);
    rf_core::util::add_query_arg(&[("TB_iframe", Some("1"))], &src)
}

/// `_wp_post_thumbnail_html( $thumbnail_id, $post )`.
pub fn _wp_post_thumbnail_html(ctx: &Ctx, thumbnail_id: Option<u64>, post_id: u64) -> RfResult<String> {
    let Some(post) = get_post(ctx, post_id) else { return Ok(String::new()) };
    let pto = rf_models::post_types::get_post_type_object(ctx, &post.post_type);
    let label = |k: &str| pto.and_then(|p| p.labels.get(k).cloned()).unwrap_or_default();
    let src = get_upload_iframe_src(ctx, "image", post.id, "");
    let link = |describedby: &str, inner: &str| {
        format!(
            "<p class=\"hide-if-no-js\"><a href=\"{}\" id=\"set-post-thumbnail\"{describedby} class=\"thickbox\" role=\"button\" aria-haspopup=\"dialog\" aria-controls=\"wp-media-modal\">{inner}</a></p>",
            esc_url(ctx, &src)
        )
    };
    let mut content = link("", &esc_html(ctx, &label("set_featured_image")));
    let tid = thumbnail_id.filter(|t| *t > 0);
    if let Some(t) = tid.filter(|t| get_post(ctx, *t).is_some()) {
        let sizes = rf_media::sizes::wp_get_additional_image_sizes(ctx);
        let size = if sizes.contains_key("post-thumbnail") { json!("post-thumbnail") } else { json!([266, 266]) };
        let size = apply_filters(ctx, "admin_post_thumbnail_size", size, &[json!(t), post.to_value()]);
        let size = match &size {
            Value::Array(a) if a.len() >= 2 => rf_models::attachments::ImageSize::Dims(value_intval(&a[0]), value_intval(&a[1])),
            v => rf_models::attachments::ImageSize::Named(to_php_string(v)),
        };
        let html = rf_media::img::wp_get_attachment_image(ctx, t, &size, false, &json!({}))?;
        if !html.is_empty() {
            content = link(" aria-describedby=\"set-post-thumbnail-desc\"", &html);
            content.push_str(&format!("<p class=\"hide-if-no-js howto\" id=\"set-post-thumbnail-desc\">{}</p>", __(ctx, "Click the image to edit or update")));
            content.push_str(&format!(
                "<p class=\"hide-if-no-js\"><a href=\"#\" id=\"remove-post-thumbnail\" role=\"button\">{}</a></p>",
                esc_html(ctx, &label("remove_featured_image"))
            ));
        }
    }
    let tid_s = tid.map(|t| t.to_string()).unwrap_or_else(|| "-1".into());
    content.push_str(&format!("<input type=\"hidden\" id=\"_thumbnail_id\" name=\"_thumbnail_id\" value=\"{}\" />", esc_attr(ctx, &tid_s)));
    let tid_v = tid.map(|t| json!(t)).unwrap_or(Value::Null);
    Ok(apply_filters_str(ctx, "admin_post_thumbnail_html", content, &[json!(post.id), tid_v]))
}

/// `wp_ajax_set_post_thumbnail()`.
pub fn wp_ajax_set_post_thumbnail(ctx: &Ctx) -> RfResult<()> {
    let json_req = req(ctx, "json").is_some_and(|v| !v.is_empty() && v != "0");
    let post_id = post(ctx, "post_id").map(|v| intval(&v)).unwrap_or(0);
    if !can_id(ctx, "edit_post", post_id.max(0) as u64) {
        return Err(ajax_die(ctx, "-1"));
    }
    let post_id = post_id.max(0) as u64;
    let thumbnail_id = post(ctx, "thumbnail_id").map(|v| intval(&v)).unwrap_or(0);
    let action = if json_req { format!("update-post_{post_id}") } else { format!("set_post_thumbnail-{post_id}") };
    check_ajax_referer(ctx, &action, None, true)?;
    let send = |ctx: &Ctx, html: String| if json_req { wp_send_json_success(ctx, Some(json!(html)), None) } else { ajax_die(ctx, &html) };
    if thumbnail_id == -1 {
        if rf_models::attachments::delete_post_thumbnail(ctx, post_id)? {
            let html = _wp_post_thumbnail_html(ctx, None, post_id)?;
            return Err(send(ctx, html));
        }
        return Err(ajax_die(ctx, "0"));
    }
    if thumbnail_id > 0 && rf_models::attachments::set_post_thumbnail(ctx, post_id, thumbnail_id as u64)? {
        let html = _wp_post_thumbnail_html(ctx, Some(thumbnail_id as u64), post_id)?;
        return Err(send(ctx, html));
    }
    Err(ajax_die(ctx, "0"))
}

/// `wp_ajax_get_post_thumbnail_html()`.
pub fn wp_ajax_get_post_thumbnail_html(ctx: &Ctx) -> RfResult<()> {
    let post_id = post(ctx, "post_id").map(|v| intval(&v)).unwrap_or(0);
    check_ajax_referer(ctx, &format!("update-post_{post_id}"), None, true)?;
    if !can_id(ctx, "edit_post", post_id.max(0) as u64) {
        return Err(ajax_die(ctx, "-1"));
    }
    let thumbnail_id = post(ctx, "thumbnail_id").map(|v| intval(&v)).unwrap_or(0);
    let tid = if thumbnail_id == -1 || thumbnail_id <= 0 { None } else { Some(thumbnail_id as u64) };
    let html = _wp_post_thumbnail_html(ctx, tid, post_id.max(0) as u64)?;
    Err(wp_send_json_success(ctx, Some(json!(html)), None))
}

// ---------------------------------------------------------------------------------------
// save-attachment
// ---------------------------------------------------------------------------------------

/// `wp_ajax_save_attachment()`.
pub fn wp_ajax_save_attachment(ctx: &Ctx) -> RfResult<()> {
    let (Some(idv), Some(changes)) = (ctx.req.param_value("id").cloned(), ctx.req.param_value("changes").cloned()) else {
        return Err(wp_send_json_error(ctx, None, None));
    };
    let id = absint(&idv);
    if id == 0 {
        return Err(wp_send_json_error(ctx, None, None));
    }
    check_ajax_referer(ctx, &format!("update-post_{id}"), Some("nonce"), true)?;
    if !can_id(ctx, "edit_post", id) {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let Some(p) = get_post(ctx, id) else { return Err(wp_send_json_error(ctx, None, None)) };
    if p.post_type != "attachment" {
        return Err(wp_send_json_error(ctx, None, None));
    }
    let ch = changes.as_object().cloned().unwrap_or_default();
    let mut arr = p.to_value().as_object().cloned().unwrap_or_default();
    for (k, field) in [("parent", "post_parent"), ("title", "post_title"), ("caption", "post_excerpt"), ("description", "post_content")] {
        if let Some(v) = ch.get(k) {
            arr.insert(field.into(), v.clone());
        }
    }
    let media_trash = ctx.constant("MEDIA_TRASH").is_some_and(|v| truthy(&v));
    if media_trash && let Some(s) = ch.get("status") {
        arr.insert("post_status".into(), s.clone());
    }
    if let Some(alt) = ch.get("alt") {
        let alt = to_php_string(alt);
        if rf_models::meta::get_post_meta_str(ctx, id, "_wp_attachment_image_alt").unwrap_or_default() != alt {
            let alt = rf_formatting::text::wp_strip_all_tags(&alt, true);
            rf_models::meta::update_post_meta(ctx, id, "_wp_attachment_image_alt", json!(alt), &Value::Null)?;
        }
    }
    if rf_models::attachments::wp_attachment_is(ctx, "audio", id)? {
        let mut changed = false;
        let mut id3 = match rf_models::attachments::wp_get_attachment_metadata(ctx, id, false)? {
            Some(m) => m,
            None => {
                changed = true;
                Map::new()
            }
        };
        for key in rf_media::shortcodes::wp_get_attachment_id3_keys(ctx, &p.to_value(), "edit").keys() {
            if let Some(v) = ch.get(key) {
                changed = true;
                id3.insert(key.clone(), json!(rf_formatting::sanitize::sanitize_text_field(ctx, &to_php_string(v))));
            }
        }
        if changed {
            rf_models::attachments::wp_update_attachment_metadata(ctx, id, Value::Object(id3))?;
        }
    }
    if media_trash && ch.get("status").map(to_php_string).as_deref() == Some("trash") {
        rf_models::posts::delete::wp_delete_post(ctx, id, false)?;
    } else {
        let _ = rf_models::posts::insert::wp_update_post(ctx, &Value::Object(arr), true)?;
    }
    Err(wp_send_json_success(ctx, None, None))
}

// ---------------------------------------------------------------------------------------
// add-menu-item
// ---------------------------------------------------------------------------------------

/// `wp_ajax_add_menu_item()`: the nonce and capability checks, then the `add_menu_item`
/// slot (rf-widgets). Fallback without the slot: `wp_die( 0 )`.
pub fn wp_ajax_add_menu_item(ctx: &Ctx) -> RfResult<()> {
    check_ajax_referer(ctx, "add-menu_item", Some("menu-settings-column-nonce"), true)?;
    if !can(ctx, "edit_theme_options") {
        return Err(ajax_die(ctx, "-1"));
    }
    if let Some(f) = slots(ctx).and_then(|s| s.add_menu_item.clone()) {
        return f(ctx);
    }
    Err(ajax_die(ctx, "0"))
}
