//! `core/breadcrumbs` (wp-includes/blocks/breadcrumbs.php).

use crate::util::*;
use rf_blocks::Block;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{to_php_string, truthy as php_truthy, value_intval};
use rf_core::{Ctx, Map, Value, json};
use rf_query::QueriedObject;
use rf_query::conditionals as q;

/// A breadcrumb item (`label`, optional `url`, optional `allow_html`).
fn item(label: impl Into<Value>, url: Option<String>, allow_html: bool) -> Value {
    let mut m = Map::new();
    m.insert("label".into(), label.into());
    if let Some(u) = url {
        m.insert("url".into(), Value::String(u));
    }
    if allow_html {
        m.insert("allow_html".into(), Value::Bool(true));
    }
    Value::Object(m)
}

fn qv_int(ctx: &Ctx, var: &str) -> i64 {
    value_intval(&q::get_query_var(ctx, var, json!("")))
}

/// `block_core_breadcrumbs_is_paged()`.
pub fn block_core_breadcrumbs_is_paged(ctx: &Ctx) -> bool {
    qv_int(ctx, "paged") > 1
}

/// `block_core_breadcrumbs_create_page_number_item( $query_var )`.
pub fn block_core_breadcrumbs_create_page_number_item(ctx: &Ctx, query_var: &str) -> Value {
    let paged = qv_int(ctx, query_var);
    let n = rf_l10n::number_format_i18n(ctx, paged as f64, 0);
    let fmt = if query_var == "cpage" { t(ctx, "Comments Page %s") } else { t(ctx, "Page %s") };
    item(rf_core::util::sprintf(&fmt, &[&n]), None, false)
}

/// `block_core_breadcrumbs_create_item( $text, $is_paged )`.
pub fn block_core_breadcrumbs_create_item(ctx: &Ctx, text: impl Into<Value>, is_paged: bool) -> Value {
    let url = if is_paged { Some(rf_rewrite::nav::get_pagenum_link(ctx, 1, true)) } else { None };
    item(text, url, false)
}

/// `get_the_title( $post_id )` for an ID that may not exist.
fn title_of_id(ctx: &Ctx, id: u64) -> String {
    match rf_models::posts::get_post(ctx, id).ok().flatten() {
        Some(p) => rf_query::post_template::get_the_title(ctx, Some(&p)),
        None => apply_filters_str(ctx, "the_title", String::new(), &[json!(0)]),
    }
}

/// `block_core_breadcrumbs_get_post_title( $post_id_or_object )`.
fn non_empty_title(ctx: &Ctx, title: String) -> String {
    if title.is_empty() { t(ctx, "(no title)") } else { title }
}

/// `get_permalink( $id )` (`false` → `''`).
fn permalink_of_id(ctx: &Ctx, id: u64) -> String {
    rf_query::links::get_permalink_by_id(ctx, id).unwrap_or_default()
}

/// `block_core_breadcrumbs_get_hierarchical_post_type_breadcrumbs( $post_id )`.
pub fn block_core_breadcrumbs_get_hierarchical_post_type_breadcrumbs(ctx: &Ctx, post_id: u64) -> Vec<Value> {
    let mut ancestors = rf_models::posts::query::get_post_ancestors(ctx, post_id).unwrap_or_default();
    ancestors.reverse();
    ancestors
        .into_iter()
        .map(|id| item(non_empty_title(ctx, title_of_id(ctx, id)), Some(permalink_of_id(ctx, id)), true))
        .collect()
}

/// `block_core_breadcrumbs_get_term_ancestors_items( $term_id, $taxonomy )`.
pub fn block_core_breadcrumbs_get_term_ancestors_items(ctx: &Ctx, term_id: u64, taxonomy: &str) -> Vec<Value> {
    let mut out = Vec::new();
    if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, taxonomy) {
        let mut ancestors = rf_models::terms::get_ancestors(ctx, term_id, taxonomy, "taxonomy").unwrap_or_default();
        ancestors.reverse();
        for id in ancestors {
            if let Some(term) = rf_models::terms::get_term(ctx, id, taxonomy).ok().flatten() {
                let url = rf_query::links::get_term_link(ctx, &term);
                out.push(item(term.name.clone(), Some(url), false));
            }
        }
    }
    out
}

/// `date_i18n( 'F', mktime( 0, 0, 0, $month, 1, $year ) )`.
fn month_name(ctx: &Ctx, month: i64) -> String {
    let m = (month - 1).rem_euclid(12) + 1;
    rf_l10n::locale::wp_locale(ctx).get_month(m).to_string()
}

/// `block_core_breadcrumbs_get_archive_breadcrumbs()`.
pub fn block_core_breadcrumbs_get_archive_breadcrumbs(ctx: &Ctx) -> Vec<Value> {
    let mut items = Vec::new();
    if q::is_date(ctx) {
        let mut year = q::get_query_var(ctx, "year", json!(""));
        let mut month = q::get_query_var(ctx, "monthnum", json!(""));
        let mut day = q::get_query_var(ctx, "day", json!(""));
        if !php_truthy(&year) {
            let m = q::get_query_var(ctx, "m", json!(""));
            if php_truthy(&m) {
                let m = to_php_string(&m);
                let sub = |a: usize, l: usize| m.get(a..(a + l).min(m.len())).unwrap_or("").to_string();
                year = Value::String(sub(0, 4));
                month = Value::String(sub(4, 2));
                day = json!(rf_core::php::intval(&sub(6, 2)));
            }
        }
        let is_paged = block_core_breadcrumbs_is_paged(ctx);
        if php_truthy(&year) {
            let y = value_intval(&year);
            let year_s = to_php_string(&year);
            if php_truthy(&month) {
                let mo = value_intval(&month);
                items.push(item(year_s, Some(rf_rewrite::links::get_year_link(ctx, y)), false));
                if php_truthy(&day) {
                    items.push(item(month_name(ctx, mo), Some(rf_rewrite::links::get_month_link(ctx, y, mo)), false));
                    items.push(block_core_breadcrumbs_create_item(ctx, to_php_string(&day), is_paged));
                } else {
                    items.push(block_core_breadcrumbs_create_item(ctx, month_name(ctx, mo), is_paged));
                }
            } else {
                items.push(block_core_breadcrumbs_create_item(ctx, year_s, is_paged));
            }
        }
        if is_paged {
            items.push(block_core_breadcrumbs_create_page_number_item(ctx, "paged"));
        }
        return items;
    }

    let Some(queried_object) = q::get_queried_object(ctx) else {
        return Vec::new();
    };
    let is_paged = block_core_breadcrumbs_is_paged(ctx);
    match &queried_object {
        QueriedObject::Term(term) => {
            items.extend(block_core_breadcrumbs_get_term_ancestors_items(ctx, term.term_id, &term.taxonomy));
            items.push(block_core_breadcrumbs_create_item(ctx, term.name.clone(), is_paged));
        }
        _ if q::is_post_type_archive(ctx, &json!("")) => {
            let mut post_type = q::get_query_var(ctx, "post_type", json!(""));
            if let Value::Array(a) = &post_type {
                post_type = a.first().cloned().unwrap_or(Value::Bool(false));
            }
            let post_type = to_php_string(&post_type);
            if let Some(pto) = rf_models::post_types::get_post_type_object(ctx, &post_type) {
                let archives = pto.labels.get("archives").cloned().unwrap_or_default();
                let title = apply_filters(ctx, "post_type_archive_title", json!(archives.clone()), &[json!(post_type)]);
                let label = if php_truthy(&title) { to_php_string(&title) } else { archives };
                items.push(block_core_breadcrumbs_create_item(ctx, label, is_paged));
            }
        }
        QueriedObject::User(author) if q::is_author(ctx, &json!("")) => {
            items.push(block_core_breadcrumbs_create_item(ctx, author.display_name.clone(), is_paged));
        }
        _ => {}
    }
    if is_paged {
        items.push(block_core_breadcrumbs_create_page_number_item(ctx, "paged"));
    }
    items
}

/// `block_core_breadcrumbs_get_terms_breadcrumbs( $post_id, $post_type )`.
pub fn block_core_breadcrumbs_get_terms_breadcrumbs(ctx: &Ctx, post_id: u64, post_type: &str) -> Vec<Value> {
    let mut items = Vec::new();
    let taxonomies: Vec<_> = rf_models::taxonomies::get_object_taxonomies_objects(ctx, &[post_type])
        .into_iter()
        .filter(|t| t.publicly_queryable && t.show_in_rest)
        .collect();
    if taxonomies.is_empty() {
        return items;
    }
    let settings = apply_filters(ctx, "block_core_breadcrumbs_post_type_settings", json!([]), &[json!(post_type), json!(post_id)]);
    let settings = as_map(&settings);

    let terms_of = |tax: &str| -> Vec<rf_models::Term> {
        match rf_models::terms::get_the_terms(ctx, post_id, tax) {
            Ok(Ok(Some(t))) => t,
            _ => Vec::new(),
        }
    };

    let mut taxonomy_name = String::new();
    let mut terms: Vec<rf_models::Term> = Vec::new();
    if !empty(&settings, "taxonomy") {
        let wanted = s(&settings, "taxonomy");
        if let Some(tax) = taxonomies.iter().find(|t| t.name == wanted) {
            let post_terms = terms_of(&tax.name);
            if !post_terms.is_empty() {
                taxonomy_name = tax.name.clone();
                terms = post_terms;
            }
        }
    }
    if terms.is_empty() {
        for tax in &taxonomies {
            let post_terms = terms_of(&tax.name);
            if !post_terms.is_empty() {
                taxonomy_name = tax.name.clone();
                terms = post_terms;
                break;
            }
        }
    }
    if let Some(first) = terms.first() {
        let mut term = first.clone();
        if !empty(&settings, "term") && terms.len() > 1 {
            let wanted = s(&settings, "term");
            if let Some(c) = terms.iter().find(|c| c.slug == wanted) {
                term = c.clone();
            }
        }
        items.extend(block_core_breadcrumbs_get_term_ancestors_items(ctx, term.term_id, &taxonomy_name));
        let url = rf_query::links::get_term_link(ctx, &term);
        items.push(item(term.name.clone(), Some(url), false));
    }
    items
}

/// PHP `addcslashes( $s, '\\"' )`.
fn addcslashes_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// `render_block_core_breadcrumbs( $attributes, $content, $block )`.
pub fn render_block_core_breadcrumbs(ctx: &Ctx, attributes: &Value, _content: &str, block: &Block) -> String {
    let attributes = as_map(attributes);
    let is_front_page = q::is_front_page(ctx);
    if !truthy(&attributes, "showOnHomePage") && is_front_page {
        return String::new();
    }
    let is_home = q::is_home(ctx);
    let page_for_posts = rf_core::options::get_option(ctx, "page_for_posts");
    let page_for_posts_id = rf_core::php::absint(&page_for_posts);
    let mut items: Vec<Value> = Vec::new();

    if truthy(&attributes, "showHomeItem") {
        if !is_front_page || (rf_core::options::get_option(ctx, "show_on_front") == json!("page") && qv_int(ctx, "page") > 1) {
            items.push(item(t(ctx, "Home"), Some(rf_core::links::home_url(ctx, "/")), false));
        } else {
            items.push(block_core_breadcrumbs_create_item(ctx, t(ctx, "Home"), block_core_breadcrumbs_is_paged(ctx)));
        }
    }

    if is_home {
        if php_truthy(&page_for_posts) {
            items.push(block_core_breadcrumbs_create_item(ctx, non_empty_title(ctx, title_of_id(ctx, page_for_posts_id)), block_core_breadcrumbs_is_paged(ctx)));
        }
        if block_core_breadcrumbs_is_paged(ctx) {
            items.push(block_core_breadcrumbs_create_page_number_item(ctx, "paged"));
        }
    } else if is_front_page {
        if qv_int(ctx, "page") > 1 {
            items.push(block_core_breadcrumbs_create_page_number_item(ctx, "page"));
        }
    } else if q::is_search(ctx) {
        let is_paged = block_core_breadcrumbs_is_paged(ctx);
        let query = rf_query::general_template::get_search_query(ctx, true);
        let text = rf_core::util::sprintf(&t(ctx, "Search results for: \"%s\""), &[&rf_formatting::text::wp_trim_words(ctx, &query, 10, None)]);
        items.push(block_core_breadcrumbs_create_item(ctx, text, is_paged));
        if is_paged {
            items.push(block_core_breadcrumbs_create_page_number_item(ctx, "paged"));
        }
    } else if q::is_404(ctx) {
        items.push(item(t(ctx, "Page not found"), None, false));
    } else if q::is_archive(ctx) {
        items.extend(block_core_breadcrumbs_get_archive_breadcrumbs(ctx));
    } else {
        let (Some(post_id_v), Some(post_type_v)) = (
            block.context.get("postId").filter(|v| !v.is_null()),
            block.context.get("postType").filter(|v| !v.is_null()),
        ) else {
            return String::new();
        };
        let mut post_type = to_php_string(post_type_v);
        let Some(post) = get_post_php(ctx, post_id_v) else {
            return String::new();
        };
        let mut post_id = post.id;
        let mut post_parent = post.post_parent;
        if !rf_models::post_types::is_post_type_hierarchical(ctx, &post_type)
            && post_parent != 0
            && let Some(parent) = rf_models::posts::get_post(ctx, post_parent).ok().flatten()
        {
            post_id = parent.id;
            post_type = parent.post_type.clone();
            post_parent = parent.post_parent;
        }
        let show_terms = if !rf_models::post_types::is_post_type_hierarchical(ctx, &post_type) && post_parent == 0 {
            true
        } else if rf_models::taxonomies::get_object_taxonomies_objects(ctx, &[post_type.as_str()]).is_empty() {
            false
        } else {
            truthy(&attributes, "prefersTaxonomy")
        };

        let post_type_object = rf_models::post_types::get_post_type_object(ctx, &post_type);
        if let Some(archive_link) = rf_rewrite::links::get_post_type_archive_link(ctx, &post_type)
            && !archive_link.is_empty()
            && rf_core::util::untrailingslashit(&rf_core::links::home_url(ctx, "")) != rf_core::util::untrailingslashit(&archive_link)
        {
            let mut label = post_type_object.and_then(|p| p.labels.get("archives").cloned()).unwrap_or_default();
            if post_type == "post" && php_truthy(&page_for_posts) {
                label = non_empty_title(ctx, title_of_id(ctx, page_for_posts_id));
            }
            items.push(item(label, Some(archive_link), false));
        }
        if !show_terms {
            items.extend(block_core_breadcrumbs_get_hierarchical_post_type_breadcrumbs(ctx, post_id));
        } else {
            items.extend(block_core_breadcrumbs_get_terms_breadcrumbs(ctx, post_id, &post_type));
        }

        let is_paged = qv_int(ctx, "page") > 1 || qv_int(ctx, "cpage") > 1;
        let title = non_empty_title(ctx, rf_query::post_template::get_the_title(ctx, Some(&post)));
        if is_paged {
            items.push(item(title, Some(rf_query::links::get_permalink(ctx, &post)), true));
            items.push(block_core_breadcrumbs_create_page_number_item(ctx, if qv_int(ctx, "cpage") > 1 { "cpage" } else { "page" }));
        } else {
            items.push(item(title, None, true));
        }
    }

    if !truthy(&attributes, "showCurrentItem") && !items.is_empty() {
        items.pop();
    }
    let filtered = apply_filters(ctx, "block_core_breadcrumbs_items", Value::Array(items), &[]);
    let items: Vec<Value> = match filtered {
        Value::Array(a) => a,
        Value::Object(m) => m.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    };
    if items.is_empty() {
        return String::new();
    }

    let wrapper_attributes = wrapper(
        ctx,
        &[
            ("style", &format!("--separator: \"{}\";", addcslashes_quote(&s(&attributes, "separator")))),
            ("aria-label", &t(ctx, "Breadcrumbs")),
        ],
    );
    let mut list = String::new();
    for it in &items {
        let m = as_map(it);
        let label_raw = m.get("label").map(to_php_string).unwrap_or_default();
        let label = if !empty(&m, "allow_html") { kses_post(ctx, &label_raw) } else { esc_html(ctx, &label_raw) };
        if !empty(&m, "url") {
            list.push_str(&format!("<li><a href=\"{}\">{label}</a></li>", esc_url(ctx, &s(&m, "url"))));
        } else {
            list.push_str(&format!("<li><span aria-current=\"page\">{label}</span></li>"));
        }
    }
    format!("<nav {wrapper_attributes}><ol>{list}</ol></nav>")
}
