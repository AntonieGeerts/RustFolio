//! Post helpers of wp-admin/includes/post.php and template.php shared by the list table and
//! the editors: `wp()` for admin screens, `wp_edit_posts_query()`,
//! `get_available_post_statuses()`, `get_post_states()` / `_post_states()`,
//! `get_inline_data()`, `wp_terms_checklist()` (+ `Walker_Category_Checklist`),
//! `page_template_dropdown()`, `get_page_templates()`, `_draft_or_post_title()`,
//! `wp_set_post_lock()`, `get_terms_to_edit()`.

use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::types::{Post, Term};

/// `wp( $query_vars )` as called by admin screens (`wp_edit_posts_query()`,
/// `wp_edit_attachments_query()`): `WP::main()` with rf-query's main query. In the admin
/// `handle_404()` never sets a 404, so it only fires `pre_handle_404` and sends status 200.
pub fn wp(ctx: &Ctx, query: &Value) -> RfResult<()> {
    // `$_SERVER['PHP_SELF']` is the admin script (rf-rewrite defaults to the front controller).
    rf_rewrite::wp::set_server_vars(
        ctx,
        rf_rewrite::wp::ServerVars { request_uri: ctx.request_uri(), php_self: rf_core::util::rawurldecode(&ctx.req.path), path_info: None },
    );
    rf_rewrite::wp::init(ctx);
    let parsed = rf_rewrite::wp::parse_request(ctx, query)?;
    ctx.check_exit()?;
    if parsed {
        rf_rewrite::wp::build_query_string(ctx);
        let qv: Map<String, Value> = rf_rewrite::wp::query_vars(ctx);
        let q = rf_query::the_main_query(ctx);
        q.query(ctx, &Value::Object(qv.clone()))?;
        ctx.check_exit()?;
        // WP::handle_404() in the admin.
        if apply_filters(ctx, "pre_handle_404", json!(false), &[]) == json!(false) && !q.is_404() {
            ctx.status(200);
        }
        rf_rewrite::wp::register_globals(ctx, &qv);
        rf_query::state::register_globals(ctx);
    }
    rf_rewrite::wp::send_headers(ctx)?;
    ctx.check_exit()?;
    rf_rewrite::wp::do_wp_action(ctx);
    ctx.check_exit()
}

/// `get_available_post_statuses( $type )`: the keys of `wp_count_posts( $type )`.
pub fn get_available_post_statuses(ctx: &Ctx, post_type: &str) -> Vec<String> {
    match rf_models::posts::counts::wp_count_posts(ctx, post_type, "") {
        Ok(Value::Object(m)) => m.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

/// `wp_edit_posts_query( $q )` (`q` = `$_GET` with overrides). Returns `$avail_post_stati`.
pub fn wp_edit_posts_query(ctx: &Ctx, q: &Map<String, Value>) -> RfResult<Vec<String>> {
    let post_statuses = rf_models::post_types::get_post_stati(ctx, &json!({}), "and");
    let qs = |k: &str| q.get(k).map(to_php_string);
    let post_type = match qs("post_type") {
        Some(pt) if rf_models::post_types::get_post_types(ctx, &json!({}), "and").contains(&pt) => pt,
        _ => "post".to_string(),
    };
    let avail = get_available_post_statuses(ctx, &post_type);
    let (mut post_status, mut perm) = (String::new(), String::new());
    if let Some(ps) = qs("post_status").filter(|s| post_statuses.contains(s)) {
        post_status = ps;
        perm = "readable".into();
    }
    let mut orderby = String::new();
    if let Some(o) = q.get("orderby") {
        orderby = to_php_string(o);
    } else if matches!(qs("post_status").as_deref(), Some("pending") | Some("draft")) {
        orderby = "modified".into();
    }
    let mut order = String::new();
    if let Some(o) = q.get("order") {
        order = to_php_string(o);
    } else if qs("post_status").as_deref() == Some("pending") {
        order = "ASC".into();
    }
    let per_page_opt = format!("edit_{post_type}_per_page");
    let mut ppp = value_intval(&rf_models::users::get_user_option(ctx, &per_page_opt, 0));
    if ppp < 1 {
        ppp = 20;
    }
    let ppp = apply_filters(ctx, &format!("edit_{post_type}_per_page"), json!(ppp), &[]);
    let ppp = apply_filters(ctx, "edit_posts_per_page", ppp, &[json!(post_type)]);
    let mut query = Map::new();
    query.insert("post_type".into(), json!(post_type));
    query.insert("post_status".into(), json!(post_status));
    query.insert("perm".into(), json!(perm));
    query.insert("order".into(), json!(order));
    query.insert("orderby".into(), json!(orderby));
    query.insert("posts_per_page".into(), ppp);
    if rf_models::post_types::is_post_type_hierarchical(ctx, &post_type) && orderby.is_empty() {
        query.insert("orderby".into(), json!("menu_order title"));
        query.insert("order".into(), json!("asc"));
        query.insert("posts_per_page".into(), json!(-1));
        query.insert("posts_per_archive_page".into(), json!(-1));
        query.insert("fields".into(), json!("id=>parent"));
    }
    if q.get("show_sticky").is_some_and(truthy) {
        let sticky = opt_value(ctx, "sticky_posts");
        let list = match sticky {
            Value::Array(a) => Value::Array(a),
            Value::Object(m) => Value::Array(m.values().cloned().collect()),
            Value::Null | Value::Bool(false) => json!([]),
            v => json!([v]),
        };
        query.insert("post__in".into(), list);
    }
    // PHP passes the edit query through `$_GET`-overriding extra query vars; the overlay
    // (e.g. the `author` the list table constructor forces) goes the same way.
    for (k, v) in crate::state::get_overlay(ctx) {
        query.entry(k).or_insert(v);
    }
    let id_parent = query.get("fields").is_some_and(|f| f == "id=>parent");
    wp(ctx, &Value::Object(query))?;
    if id_parent {
        // `WP_Query::get_posts()` returns before setting `$this->post` for `id=>parent`, so
        // `register_globals()` leaves `$GLOBALS['post']` null.
        rf_query::state::set_global_post(ctx, None);
    }
    Ok(avail)
}

/// `get_post_states( $post )` as `(key, label)` pairs (numeric keys for `$post_states[]`).
pub fn get_post_states(ctx: &Ctx, post: &Post) -> Vec<(String, String)> {
    let mut states: Vec<(String, String)> = Vec::new();
    let mut next = 0usize;
    let mut push_num = |states: &mut Vec<(String, String)>, v: String| {
        states.push((next.to_string(), v));
        next += 1;
    };
    let post_status = req(ctx, "post_status").unwrap_or_default();
    if !post.post_password.is_empty() {
        states.push(("protected".into(), _x(ctx, "Password protected", "post status")));
    }
    if post.post_status == "private" && post_status != "private" {
        states.push(("private".into(), _x(ctx, "Private", "post status")));
    }
    let changeset = || truthy(&rf_models::meta::get_post_meta(ctx, post.id, "_customize_changeset_uuid", true).unwrap_or(Value::Null));
    if post.post_status == "draft" {
        if changeset() {
            push_num(&mut states, __(ctx, "Customization Draft"));
        } else if post_status != "draft" {
            states.push(("draft".into(), _x(ctx, "Draft", "post status")));
        }
    } else if post.post_status == "trash" && changeset() {
        push_num(&mut states, _x(ctx, "Customization Draft", "post status"));
    }
    if post.post_status == "pending" && post_status != "pending" {
        states.push(("pending".into(), _x(ctx, "Pending", "post status")));
    }
    if rf_models::posts::is_sticky(ctx, post.id) {
        states.push(("sticky".into(), _x(ctx, "Sticky", "post status")));
    }
    if post.post_status == "future" {
        states.push(("scheduled".into(), _x(ctx, "Scheduled", "post status")));
    }
    if opt(ctx, "show_on_front") == "page" {
        if value_intval(&opt_value(ctx, "page_on_front")) == post.id as i64 {
            states.push(("page_on_front".into(), _x(ctx, "Front Page", "page label")));
        }
        if value_intval(&opt_value(ctx, "page_for_posts")) == post.id as i64 {
            states.push(("page_for_posts".into(), _x(ctx, "Posts Page", "page label")));
        }
    }
    if value_intval(&opt_value(ctx, "wp_page_for_privacy_policy")) == post.id as i64 {
        states.push(("page_for_privacy_policy".into(), _x(ctx, "Privacy Policy Page", "page label")));
    }
    if !rf_core::hooks::has_filter(ctx, "display_post_states") {
        return states;
    }
    let v = Value::Object(states.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
    match apply_filters(ctx, "display_post_states", v, &[post.to_value()]) {
        Value::Object(m) => m.into_iter().map(|(k, v)| (k, to_php_string(&v))).collect(),
        Value::Array(a) => a.into_iter().enumerate().map(|(i, v)| (i.to_string(), to_php_string(&v))).collect(),
        _ => Vec::new(),
    }
}

/// `_post_states( $post, false )` (returns the markup; callers echo it).
pub fn post_states_html(ctx: &Ctx, post: &Post) -> String {
    let states = get_post_states(ctx, post);
    let mut html = String::new();
    if !states.is_empty() {
        let count = states.len();
        let sep = rf_l10n::wp_get_list_item_separator(ctx);
        html.push_str(" &mdash; ");
        for (i, (_, state)) in states.iter().enumerate() {
            let suffix = if i + 1 < count { sep.as_str() } else { "" };
            html.push_str(&format!("<span class='post-state'>{state}{suffix}</span>"));
        }
    }
    let sv = Value::Object(states.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
    apply_filters_str(ctx, "post_states_html", html, &[sv, post.to_value()])
}

/// `_draft_or_post_title( $post )`.
pub fn draft_or_post_title(ctx: &Ctx, post: Option<&Post>) -> String {
    let mut t = rf_query::post_template::get_the_title(ctx, post);
    if t.is_empty() {
        t = __(ctx, "(no title)");
    }
    esc_html(ctx, &t)
}

/// `get_terms_to_edit( $post_id, $taxonomy )` (`None` = `false`).
pub fn get_terms_to_edit(ctx: &Ctx, post_id: u64, taxonomy: &str) -> Option<String> {
    if post_id == 0 {
        return None;
    }
    let terms = rf_models::terms::get_object_term_cache(ctx, post_id, taxonomy).ok().flatten().unwrap_or_else(|| {
        rf_models::terms::wp_get_object_terms_list(ctx, post_id, taxonomy, &json!({})).unwrap_or_default()
    });
    if terms.is_empty() {
        return None;
    }
    let names: Vec<String> = terms.iter().map(|t| t.name.clone()).collect();
    let list = esc_attr(ctx, &names.join(","));
    Some(apply_filters_str(ctx, "terms_to_edit", list, &[json!(taxonomy)]))
}

/// `get_inline_data( $post )` (echoes).
pub fn get_inline_data(ctx: &Ctx, post: &Post) {
    let Some(pto) = rf_models::post_types::get_post_type_object(ctx, &post.post_type).cloned() else { return };
    if !can_id(ctx, "edit_post", post.id) {
        return;
    }
    let title = esc_textarea(ctx, post.post_title.trim());
    let slug = apply_filters_str(ctx, "editable_slug", post.post_name.clone(), &[post.to_value()]);
    let md = |f: &str| rf_l10n::mysql2date(ctx, f, &post.post_date, false).unwrap_or_default();
    ctx.echo(&format!(
        "\n<div class=\"hidden\" id=\"inline_{}\">\n\t<div class=\"post_title\">{title}</div>\n\t<div class=\"post_name\">{slug}</div>\n\t<div class=\"post_author\">{}</div>\n\t<div class=\"comment_status\">{}</div>\n\t<div class=\"ping_status\">{}</div>\n\t<div class=\"_status\">{}</div>\n\t<div class=\"jj\">{}</div>\n\t<div class=\"mm\">{}</div>\n\t<div class=\"aa\">{}</div>\n\t<div class=\"hh\">{}</div>\n\t<div class=\"mn\">{}</div>\n\t<div class=\"ss\">{}</div>\n\t<div class=\"post_password\">{}</div>",
        post.id,
        post.post_author,
        esc_html(ctx, &post.comment_status),
        esc_html(ctx, &post.ping_status),
        esc_html(ctx, &post.post_status),
        md("d"),
        md("m"),
        md("Y"),
        md("H"),
        md("i"),
        md("s"),
        esc_html(ctx, &post.post_password)
    ));
    if pto.hierarchical {
        ctx.echo(&format!("<div class=\"post_parent\">{}</div>", post.post_parent));
    }
    let page_template = rf_models::meta::get_post_meta_str(ctx, post.id, "_wp_page_template").unwrap_or_default();
    ctx.echo(&format!(
        "<div class=\"page_template\">{}</div>",
        if page_template.is_empty() || page_template == "0" { "default".to_string() } else { esc_html(ctx, &page_template) }
    ));
    if rf_models::post_types::post_type_supports(ctx, &post.post_type, "page-attributes") {
        ctx.echo(&format!("<div class=\"menu_order\">{}</div>", post.menu_order));
    }
    for tax_name in rf_models::taxonomies::get_object_taxonomies(ctx, &[&post.post_type]) {
        let Some(tax) = rf_models::taxonomies::get_taxonomy(ctx, &tax_name) else { continue };
        if !tax.show_in_quick_edit {
            continue;
        }
        if tax.hierarchical {
            let terms = rf_models::terms::get_object_term_cache(ctx, post.id, &tax_name)
                .ok()
                .flatten()
                .unwrap_or_else(|| rf_models::terms::wp_get_object_terms_list(ctx, post.id, &tax_name, &json!({})).unwrap_or_default());
            let ids: Vec<String> = terms.iter().map(|t| t.term_id.to_string()).collect();
            ctx.echo(&format!("<div class=\"post_category\" id=\"{tax_name}_{}\">{}</div>", post.id, ids.join(",")));
        } else {
            let t = get_terms_to_edit(ctx, post.id, &tax_name).unwrap_or_default();
            ctx.echo(&format!("<div class=\"tags_input\" id=\"{tax_name}_{}\">{}</div>", post.id, esc_html(ctx, &t.replace(',', ", "))));
        }
    }
    if !pto.hierarchical {
        ctx.echo(&format!("<div class=\"sticky\">{}</div>", if rf_models::posts::is_sticky(ctx, post.id) { "sticky" } else { "" }));
    }
    if rf_models::post_types::post_type_supports(ctx, &post.post_type, "post-formats") {
        let f = rf_models::posts::formats::get_post_format(ctx, post.id).ok().flatten().unwrap_or_default();
        ctx.echo(&format!("<div class=\"post_format\">{}</div>", esc_html(ctx, &f)));
    }
    do_action(ctx, "add_inline_data", &[post.to_value(), json!(pto.name)]);
    ctx.echo("</div>");
}

/// `Walker_Category_Checklist`.
pub struct WalkerCategoryChecklist;

impl rf_query::walker::Walker for WalkerCategoryChecklist {
    type Elem = Term;
    fn id(&self, e: &Term) -> u64 {
        e.term_id
    }
    fn parent(&self, e: &Term) -> u64 {
        e.parent
    }
    fn start_lvl(&mut self, _ctx: &Ctx, out: &mut String, depth: i64, _args: &Map<String, Value>, _extra: &[Value]) {
        out.push_str(&format!("{}<ul class='children'>\n", "\t".repeat(depth.max(0) as usize)));
    }
    fn end_lvl(&mut self, _ctx: &Ctx, out: &mut String, depth: i64, _args: &Map<String, Value>, _extra: &[Value]) {
        out.push_str(&format!("{}</ul>\n", "\t".repeat(depth.max(0) as usize)));
    }
    fn start_el(&mut self, ctx: &Ctx, out: &mut String, cat: &Term, _depth: i64, args: &Map<String, Value>, _extra: &[Value]) {
        let taxonomy = args.get("taxonomy").map(to_php_string).filter(|t| !t.is_empty()).unwrap_or_else(|| "category".into());
        let name = if taxonomy == "category" { "post_category".to_string() } else { format!("tax_input[{taxonomy}]") };
        let ids = |k: &str| -> Vec<i64> {
            match args.get(k) {
                Some(Value::Array(a)) => a.iter().map(value_intval).collect(),
                Some(Value::Object(m)) => m.values().map(value_intval).collect(),
                _ => Vec::new(),
            }
        };
        let popular = ids("popular_cats");
        let selected_cats = ids("selected_cats");
        let class = if popular.contains(&(cat.term_id as i64)) { " class=\"popular-category\"" } else { "" };
        let cat_name = esc_html(ctx, &apply_filters_str(ctx, "the_category", cat.name.clone(), &[json!(""), json!("")]));
        if args.get("list_only").is_some_and(truthy) {
            let mut aria_checked = "false";
            let mut inner = "category".to_string();
            if selected_cats.contains(&(cat.term_id as i64)) {
                inner.push_str(" selected");
                aria_checked = "true";
            }
            out.push_str(&format!(
                "\n<li{class}><div class=\"{inner}\" data-term-id={} tabindex=\"0\" role=\"checkbox\" aria-checked=\"{aria_checked}\">{cat_name}</div>",
                cat.term_id
            ));
        } else {
            let is_selected = selected_cats.contains(&(cat.term_id as i64));
            let is_disabled = args.get("disabled").is_some_and(truthy);
            let li_id = rf_core::util::wp_unique_prefixed_id(ctx, &format!("in-{taxonomy}-{}-", cat.term_id));
            let cb_id = rf_core::util::wp_unique_prefixed_id(ctx, &format!("in-{taxonomy}-{}-", cat.term_id));
            out.push_str(&format!(
                "\n<li id='{}'{class}><label class=\"selectit\"><input value=\"{}\" type=\"checkbox\" name=\"{name}[]\" id=\"{}\"{}{} /> {cat_name}</label>",
                esc_attr(ctx, &li_id),
                cat.term_id,
                esc_attr(ctx, &cb_id),
                checked_bool(is_selected),
                disabled_bool(is_disabled)
            ));
        }
    }
    fn end_el(&mut self, _ctx: &Ctx, out: &mut String, _e: &Term, _depth: i64, _args: &Map<String, Value>, _extra: &[Value]) {
        out.push_str("</li>\n");
    }
}

/// `wp_terms_checklist( $post_id, $args )`: returns the markup (`echo` is the caller's).
pub fn wp_terms_checklist(ctx: &Ctx, post_id: u64, args: &Value) -> String {
    let params = apply_filters(ctx, "wp_terms_checklist_args", args.clone(), &[json!(post_id)]);
    let p = rf_core::util::wp_parse_args(
        &params,
        &json!({"descendants_and_self": 0, "selected_cats": false, "popular_cats": false, "walker": null, "taxonomy": "category", "checked_ontop": true, "echo": true}),
    );
    let taxonomy = vs(p.get("taxonomy"));
    let descendants_and_self = value_intval(p.get("descendants_and_self").unwrap_or(&Value::Null));
    let mut wargs = Map::new();
    wargs.insert("taxonomy".into(), json!(taxonomy));
    let assign = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy).and_then(|t| t.cap.get("assign_terms").cloned()).unwrap_or_default();
    wargs.insert("disabled".into(), json!(!can(ctx, &assign)));
    wargs.insert("list_only".into(), json!(p.get("list_only").is_some_and(truthy)));
    let selected: Vec<i64> = match p.get("selected_cats") {
        Some(Value::Array(a)) => a.iter().map(value_intval).collect(),
        Some(Value::Object(m)) => m.values().map(value_intval).collect(),
        _ if post_id > 0 => match rf_models::terms::wp_get_object_terms(
            ctx,
            &[post_id],
            &[&taxonomy],
            &json!({"taxonomy": taxonomy, "disabled": wargs["disabled"], "list_only": wargs["list_only"], "fields": "ids"}),
        ) {
            Ok(Ok(rf_models::terms::query::TermsResult::Ids(ids))) => ids.into_iter().map(|i| i as i64).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    wargs.insert("selected_cats".into(), json!(selected));
    let popular: Vec<i64> = match p.get("popular_cats") {
        Some(Value::Array(a)) => a.iter().map(value_intval).collect(),
        _ => match rf_models::terms::query::get_terms(
            ctx,
            &json!({"taxonomy": taxonomy, "fields": "ids", "orderby": "count", "order": "DESC", "number": 10, "hierarchical": false}),
        ) {
            Ok(Ok(rf_models::terms::query::TermsResult::Ids(ids))) => ids.into_iter().map(|i| i as i64).collect(),
            _ => Vec::new(),
        },
    };
    wargs.insert("popular_cats".into(), json!(popular));
    let terms_of = |args: Value| -> Vec<Term> {
        match rf_models::terms::query::get_terms(ctx, &args) {
            Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
            _ => Vec::new(),
        }
    };
    let mut categories: Vec<Term> = if descendants_and_self > 0 {
        let mut c = terms_of(json!({"taxonomy": taxonomy, "child_of": descendants_and_self, "hierarchical": 0, "hide_empty": 0}));
        if let Ok(Some(t)) = rf_models::terms::get_term(ctx, descendants_and_self as u64, &taxonomy) {
            c.insert(0, t);
        }
        c
    } else {
        terms_of(json!({"taxonomy": taxonomy, "get": "all"}))
    };
    let mut out = String::new();
    let mut walker = WalkerCategoryChecklist;
    if p.get("checked_ontop").is_some_and(truthy) {
        let (checked, rest): (Vec<Term>, Vec<Term>) = categories.into_iter().partition(|c| selected.contains(&(c.term_id as i64)));
        out.push_str(&rf_query::walker::walk(&mut walker, ctx, &checked, 0, &mut wargs.clone(), &[]));
        categories = rest;
    }
    out.push_str(&rf_query::walker::walk(&mut walker, ctx, &categories, 0, &mut wargs, &[]));
    out
}

/// `get_page_templates( $post, $post_type )`: template name → file.
pub fn get_page_templates(ctx: &Ctx, post: Option<&Post>, post_type: &str) -> IndexMap<String, String> {
    let theme = rf_theme::wp_get_theme(ctx, "", "");
    theme.get_page_templates(ctx, post, post_type).into_iter().map(|(file, name)| (name, file)).collect()
}

/// `page_template_dropdown( $default_template, $post_type )` (returns the markup).
pub fn page_template_dropdown(ctx: &Ctx, default_template: &str, post_type: &str) -> String {
    let mut templates: Vec<(String, String)> = get_page_templates(ctx, None, post_type).into_iter().collect();
    // ksort() with the default flags.
    templates.sort_by(|a, b| php_key_cmp(&a.0, &b.0));
    let mut out = String::new();
    for (name, file) in templates {
        let sel = selected(default_template, &file);
        out.push_str(&format!("\n\t<option value='{}' {sel}>{}</option>", esc_attr(ctx, &file), esc_html(ctx, &name)));
    }
    out
}

/// `wp_set_post_lock( $post )`: `[ time, user_id ]` (`None` = `false`).
pub fn wp_set_post_lock(ctx: &Ctx, post_id: u64) -> Option<(i64, u64)> {
    let post = get_post(ctx, post_id)?;
    let user_id = current_user_id(ctx);
    if user_id == 0 {
        return None;
    }
    let now = ctx.time();
    let lock = format!("{now}:{user_id}");
    rf_models::meta::update_post_meta(ctx, post.id, "_edit_lock", json!(lock), &Value::Null).ok()?;
    Some((now, user_id))
}

/// `ksort()` (`SORT_REGULAR`) key comparison: numeric strings compare as numbers.
pub fn php_key_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.parse::<f64>(), b.parse::<f64>()) {
        (Ok(x), Ok(y)) if rf_core::php::is_numeric(a) && rf_core::php::is_numeric(b) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.cmp(b),
    }
}
