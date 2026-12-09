//! `wp_dropdown_categories()`, `wp_dropdown_pages()` and the `Walker` tree walk they use.
//!
//! These template tags live in rf-query (wave 2), which rf-admin must not depend on: the
//! running app installs rf-query's implementations through [`crate::slots::AdminSlots`]
//! (`dropdown_categories` / `dropdown_pages`), so one implementation serves the front end
//! and the admin. The local port below (same markup, same `wp_dropdown_cats` /
//! `wp_dropdown_pages` / `list_cats` / `list_pages` filters) is the fallback.

use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::wp_parse_args;
use rf_core::{Ctx, Map, Value, json};
use rf_models::types::{Post, Term};

/// `Walker::walk()` for flat item lists without level markup (the dropdown walkers):
/// `items` are `(id, parent)`; `start_el(index, depth)` renders one element.
pub fn walk_tree(items: &[(u64, u64)], max_depth: i64, mut start_el: impl FnMut(usize, i64) -> String) -> String {
    let mut out = String::new();
    if max_depth < -1 || items.is_empty() {
        return out;
    }
    if max_depth == -1 {
        for i in 0..items.len() {
            out.push_str(&start_el(i, 0));
        }
        return out;
    }
    let mut top: Vec<usize> = Vec::new();
    let mut children: IndexMap<u64, Vec<usize>> = IndexMap::new();
    for (i, (_, parent)) in items.iter().enumerate() {
        if *parent == 0 {
            top.push(i);
        } else {
            children.entry(*parent).or_default().push(i);
        }
    }
    if top.is_empty() {
        let root = items[0].1;
        children.clear();
        for (i, (_, parent)) in items.iter().enumerate() {
            if *parent == root {
                top.push(i);
            } else {
                children.entry(*parent).or_default().push(i);
            }
        }
    }
    fn display(
        i: usize,
        items: &[(u64, u64)],
        children: &mut IndexMap<u64, Vec<usize>>,
        max_depth: i64,
        depth: i64,
        out: &mut String,
        start_el: &mut dyn FnMut(usize, i64) -> String,
    ) {
        out.push_str(&start_el(i, depth));
        let id = items[i].0;
        if (max_depth == 0 || max_depth > depth + 1)
            && let Some(kids) = children.get(&id).cloned()
        {
            for k in kids {
                display(k, items, children, max_depth, depth + 1, out, start_el);
            }
            children.shift_remove(&id);
        }
    }
    for i in top {
        display(i, items, &mut children, max_depth, 0, &mut out, &mut start_el);
    }
    if max_depth == 0 && !children.is_empty() {
        let orphans: Vec<usize> = children.values().flatten().copied().collect();
        for i in orphans {
            out.push_str(&start_el(i, 0));
        }
    }
    out
}

fn arg_s(m: &Map<String, Value>, k: &str) -> String {
    m.get(k).map(to_php_string).unwrap_or_default()
}

fn arg_t(m: &Map<String, Value>, k: &str) -> bool {
    m.get(k).is_some_and(truthy)
}

/// `wp_dropdown_categories( $args )` (admin use: the `selected` default is 0 because the
/// admin is never a category archive). Echoes when `echo` is truthy; returns the markup.
pub fn wp_dropdown_categories(ctx: &Ctx, args: &Value) -> String {
    if let Some(f) = crate::slots::slots(ctx).dropdown_categories {
        return f(ctx, args);
    }
    let defaults = json!({
        "show_option_all": "", "show_option_none": "", "orderby": "id", "order": "ASC",
        "show_count": 0, "hide_empty": 1, "child_of": 0, "exclude": "", "echo": 1,
        "selected": 0, "hierarchical": 0, "name": "cat", "id": "", "class": "postform",
        "depth": 0, "tab_index": 0, "taxonomy": "category", "hide_if_empty": false,
        "option_none_value": -1, "value_field": "term_id", "required": false, "aria_describedby": "",
    });
    let mut args = args.clone();
    if let Value::Object(m) = &mut args
        && m.get("type").and_then(Value::as_str) == Some("link")
    {
        m.insert("taxonomy".into(), json!("link_category"));
    }
    let Value::Object(mut pa) = wp_parse_args(&args, &defaults) else { return String::new() };
    let none_value = pa.get("option_none_value").cloned().unwrap_or(Value::Null);
    if !pa.contains_key("pad_counts") && arg_t(&pa, "show_count") && arg_t(&pa, "hierarchical") {
        pa.insert("pad_counts".into(), json!(true));
    }
    let tab_index = pa.get("tab_index").cloned().unwrap_or(Value::Null);
    let tab_attr = if value_intval(&tab_index) > 0 { format!(" tabindex=\"{}\"", to_php_string(&tab_index)) } else { String::new() };
    let mut gta = pa.clone();
    gta.shift_remove("name");
    let cats: Vec<Term> = match rf_models::terms::query::get_terms(ctx, &Value::Object(gta)) {
        Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
        _ => Vec::new(),
    };
    let name = esc_attr(ctx, &arg_s(&pa, "name"));
    let class = esc_attr(ctx, &arg_s(&pa, "class"));
    let id = if arg_t(&pa, "id") { esc_attr(ctx, &arg_s(&pa, "id")) } else { name.clone() };
    let required = if arg_t(&pa, "required") { "required" } else { "" };
    let aria = if arg_t(&pa, "aria_describedby") {
        format!(" aria-describedby=\"{}\"", esc_attr(ctx, &arg_s(&pa, "aria_describedby")))
    } else {
        String::new()
    };
    let hide_if_empty = arg_t(&pa, "hide_if_empty");
    let mut output = if !hide_if_empty || !cats.is_empty() {
        format!("<select {required} name='{name}' id='{id}' class='{class}'{tab_attr}{aria}>\n")
    } else {
        String::new()
    };
    if cats.is_empty() && !hide_if_empty && arg_t(&pa, "show_option_none") {
        let son = to_php_string(&apply_filters(ctx, "list_cats", pa["show_option_none"].clone(), &[Value::Null]));
        output.push_str(&format!("\t<option value='{}' selected='selected'>{son}</option>\n", esc_attr(ctx, &to_php_string(&none_value))));
    }
    if !cats.is_empty() {
        if arg_t(&pa, "show_option_all") {
            let soa = to_php_string(&apply_filters(ctx, "list_cats", pa["show_option_all"].clone(), &[Value::Null]));
            let sel = if arg_s(&pa, "selected") == "0" { " selected='selected'" } else { "" };
            output.push_str(&format!("\t<option value='0'{sel}>{soa}</option>\n"));
        }
        if arg_t(&pa, "show_option_none") {
            let son = to_php_string(&apply_filters(ctx, "list_cats", pa["show_option_none"].clone(), &[Value::Null]));
            let sel = if to_php_string(&none_value) == arg_s(&pa, "selected") { " selected='selected'" } else { "" };
            output.push_str(&format!("\t<option value='{}'{sel}>{son}</option>\n", esc_attr(ctx, &to_php_string(&none_value))));
        }
        let depth = if arg_t(&pa, "hierarchical") { value_intval(&pa["depth"]) } else { -1 };
        output.push_str(&walk_category_dropdown_tree(ctx, &cats, depth, &pa));
    }
    if !hide_if_empty || !cats.is_empty() {
        output.push_str("</select>\n");
    }
    let output = apply_filters_str(ctx, "wp_dropdown_cats", output, &[Value::Object(pa.clone())]);
    if arg_t(&pa, "echo") {
        ctx.echo(&output);
    }
    output
}

fn term_field(t: &Term, field: &str) -> Option<String> {
    Some(match field {
        "term_id" => t.term_id.to_string(),
        "name" => t.name.clone(),
        "slug" => t.slug.clone(),
        "term_group" => t.term_group.to_string(),
        "term_taxonomy_id" => t.term_taxonomy_id.to_string(),
        "taxonomy" => t.taxonomy.clone(),
        "description" => t.description.clone(),
        "parent" => t.parent.to_string(),
        "count" => t.count.to_string(),
        _ => return None,
    })
}

/// `walk_category_dropdown_tree()` with `Walker_CategoryDropdown`.
pub fn walk_category_dropdown_tree(ctx: &Ctx, cats: &[Term], depth: i64, args: &Map<String, Value>) -> String {
    let items: Vec<(u64, u64)> = cats.iter().map(|t| (t.term_id, t.parent)).collect();
    let selected = arg_s(args, "selected");
    let show_count = arg_t(args, "show_count");
    let vf = arg_s(args, "value_field");
    walk_tree(&items, depth, |i, d| {
        let t = &cats[i];
        let pad = "&nbsp;".repeat((d * 3) as usize);
        let tv = serde_json::to_value(t).unwrap_or(Value::Null);
        let name = to_php_string(&apply_filters(ctx, "list_cats", json!(t.name), &[tv]));
        let value = term_field(t, &vf).unwrap_or_else(|| t.term_id.to_string());
        let mut o = format!("\t<option class=\"level-{d}\" value=\"{}\"", esc_attr(ctx, &value));
        if value == selected {
            o.push_str(" selected=\"selected\"");
        }
        o.push('>');
        o.push_str(&pad);
        o.push_str(&name);
        if show_count {
            o.push_str(&format!("&nbsp;&nbsp;({})", number_format_i18n(ctx, t.count)));
        }
        o.push_str("</option>\n");
        o
    })
}

/// `wp_dropdown_pages( $args )`. Echoes when `echo` is truthy; returns the markup.
pub fn wp_dropdown_pages(ctx: &Ctx, args: &Value) -> String {
    if let Some(f) = crate::slots::slots(ctx).dropdown_pages {
        return f(ctx, args);
    }
    let defaults = json!({
        "depth": 0, "child_of": 0, "selected": 0, "echo": 1, "name": "page_id", "id": "",
        "class": "", "show_option_none": "", "show_option_no_change": "",
        "option_none_value": "", "value_field": "ID",
    });
    let Value::Object(mut pa) = wp_parse_args(args, &defaults) else { return String::new() };
    let pages: Vec<Post> = rf_models::posts::query::get_pages(ctx, &Value::Object(pa.clone())).ok().flatten().unwrap_or_default();
    let mut output = String::new();
    if !arg_t(&pa, "id") {
        let n = pa.get("name").cloned().unwrap_or(Value::Null);
        pa.insert("id".into(), n);
    }
    if !pages.is_empty() {
        let class = if arg_t(&pa, "class") { format!(" class='{}'", esc_attr(ctx, &arg_s(&pa, "class"))) } else { String::new() };
        output = format!("<select name='{}'{class} id='{}'>\n", esc_attr(ctx, &arg_s(&pa, "name")), esc_attr(ctx, &arg_s(&pa, "id")));
        if arg_t(&pa, "show_option_no_change") {
            output.push_str(&format!("\t<option value=\"-1\">{}</option>\n", arg_s(&pa, "show_option_no_change")));
        }
        if arg_t(&pa, "show_option_none") {
            output.push_str(&format!(
                "\t<option value=\"{}\">{}</option>\n",
                esc_attr(ctx, &arg_s(&pa, "option_none_value")),
                arg_s(&pa, "show_option_none")
            ));
        }
        output.push_str(&walk_page_dropdown_tree(ctx, &pages, value_intval(&pa["depth"]), &pa));
        output.push_str("</select>\n");
    }
    let pv: Vec<Value> = pages.iter().map(|p| serde_json::to_value(p).unwrap_or(Value::Null)).collect();
    let html = apply_filters_str(ctx, "wp_dropdown_pages", output, &[Value::Object(pa.clone()), Value::Array(pv)]);
    if arg_t(&pa, "echo") {
        ctx.echo(&html);
    }
    html
}

/// `walk_page_dropdown_tree()` with `Walker_PageDropdown`.
pub fn walk_page_dropdown_tree(ctx: &Ctx, pages: &[Post], depth: i64, args: &Map<String, Value>) -> String {
    let items: Vec<(u64, u64)> = pages.iter().map(|p| (p.id, p.post_parent)).collect();
    let selected = args.get("selected").map(value_intval).unwrap_or(0);
    let vf = arg_s(args, "value_field");
    walk_tree(&items, depth, |i, d| {
        let p = &pages[i];
        let pad = "&nbsp;".repeat((d * 3) as usize);
        let pv = serde_json::to_value(p).unwrap_or(Value::Null);
        let value = match vf.as_str() {
            "post_name" => p.post_name.clone(),
            "post_title" => p.post_title.clone(),
            "post_parent" => p.post_parent.to_string(),
            _ => p.id.to_string(),
        };
        let mut o = format!("\t<option class=\"level-{d}\" value=\"{}\"", esc_attr(ctx, &value));
        if p.id as i64 == selected {
            o.push_str(" selected=\"selected\"");
        }
        o.push('>');
        let mut title = p.post_title.clone();
        if title.is_empty() {
            title = sprintf(&__(ctx, "#%d (no title)"), &[&p.id.to_string()]);
        }
        let title = to_php_string(&apply_filters(ctx, "list_pages", json!(title), &[pv]));
        o.push_str(&pad);
        o.push_str(&esc_html(ctx, &title));
        o.push_str("</option>\n");
        o
    })
}

/// `wp_dropdown_users( $args )` (admin use: the `selected` default is 0 because the admin is
/// never an author archive). Echoes when `echo` is truthy; returns the markup.
pub fn wp_dropdown_users(ctx: &Ctx, args: &Value) -> String {
    let defaults = json!({
        "show_option_all": "", "show_option_none": "", "hide_if_only_one_author": "",
        "orderby": "display_name", "order": "ASC", "include": "", "exclude": "", "multi": 0,
        "show": "display_name", "echo": 1, "selected": 0, "name": "user", "class": "", "id": "",
        "blog_id": 1, "who": "", "include_selected": false, "option_none_value": -1, "role": "",
        "role__in": [], "role__not_in": [], "capability": "", "capability__in": [], "capability__not_in": [],
    });
    let Value::Object(pa) = wp_parse_args(args, &defaults) else { return String::new() };
    let mut query_args = Map::new();
    for k in ["blog_id", "include", "exclude", "orderby", "order", "who", "role", "role__in", "role__not_in", "capability", "capability__in", "capability__not_in"] {
        if let Some(v) = pa.get(k) {
            query_args.insert(k.into(), v.clone());
        }
    }
    let show = if arg_t(&pa, "show") { arg_s(&pa, "show") } else { "display_name".into() };
    let third = if show == "display_name_with_login" { "display_name".to_string() } else { show.clone() };
    query_args.insert("fields".into(), json!(["ID", "user_login", third]));
    let query_args = apply_filters(ctx, "wp_dropdown_users_args", Value::Object(query_args), &[Value::Object(pa.clone())]);
    let mut users: Vec<Value> = match rf_models::users::query::get_users(ctx, &query_args) {
        Ok(rf_models::users::query::UserQueryResult::Rows(r)) => r,
        _ => Vec::new(),
    };
    let mut output = String::new();
    if !users.is_empty() && (!arg_t(&pa, "hide_if_only_one_author") || users.len() > 1) {
        let name = esc_attr(ctx, &arg_s(&pa, "name"));
        let id = if arg_t(&pa, "multi") && !arg_t(&pa, "id") {
            String::new()
        } else if arg_t(&pa, "id") {
            format!(" id='{}'", esc_attr(ctx, &arg_s(&pa, "id")))
        } else {
            format!(" id='{name}'")
        };
        output = format!("<select name='{name}'{id} class='{}'>\n", arg_s(&pa, "class"));
        if arg_t(&pa, "show_option_all") {
            output.push_str(&format!("\t<option value='0'>{}</option>\n", arg_s(&pa, "show_option_all")));
        }
        let selected_v = arg_s(&pa, "selected");
        if arg_t(&pa, "show_option_none") {
            let none = arg_s(&pa, "option_none_value");
            output.push_str(&format!("\t<option value='{}'{}>{}</option>\n", esc_attr(ctx, &none), selected(&none, &selected_v), arg_s(&pa, "show_option_none")));
        }
        let field = |u: &Value, k: &str| u.get(k).map(to_php_string).unwrap_or_default();
        let sel_id = value_intval(&pa["selected"]);
        if arg_t(&pa, "include_selected")
            && sel_id > 0
            && !users.iter().any(|u| value_intval(&u["ID"]) == sel_id)
            && let Ok(Some(u)) = rf_models::users::get_userdata(ctx, sel_id as u64)
        {
            users.push(json!({"ID": u.id.to_string(), "user_login": u.user_login, "display_name": u.display_name, "user_nicename": u.user_nicename, "user_email": u.user_email}));
        }
        for u in &users {
            let display = if show == "display_name_with_login" {
                sprintf(&_x(ctx, "%1$s (%2$s)", "user dropdown"), &[&field(u, "display_name"), &field(u, "user_login")])
            } else {
                let v = field(u, &show);
                if v.is_empty() || v == "0" { format!("({})", field(u, "user_login")) } else { v }
            };
            let uid = field(u, "ID");
            output.push_str(&format!("\t<option value='{uid}'{}>{}</option>\n", selected(&uid, &selected_v), esc_html(ctx, &display)));
        }
        output.push_str("</select>");
    }
    let html = apply_filters_str(ctx, "wp_dropdown_users", output, &[]);
    if arg_t(&pa, "echo") {
        ctx.echo(&html);
    }
    html
}
