//! `wp-admin/edit-tags.php`, `WP_Terms_List_Table`
//! (wp-admin/includes/class-wp-terms-list-table.php) and
//! `wp-admin/includes/edit-tag-messages.php`.

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::list_table::{Cell, ListTable, ListTableBase, row_actions};
use crate::screen::{HelpTab, add_screen_option, get_current_screen};
use crate::template::{NoticeArgs, get_submit_button, wp_admin_notice};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action};
use rf_core::php::{to_php_string, value_intval};
use rf_core::util::{add_query_arg, remove_query_arg, urlencode};
use rf_core::{Ctx, Response, RfResult, Value, json};
use rf_models::types::{Taxonomy, Term};
use std::rc::Rc;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

fn term_value(t: &Term) -> Value {
    serde_json::to_value(t).unwrap_or(Value::Null)
}

fn label(tax: &Taxonomy, key: &str) -> String {
    tax.labels.get(key).cloned().unwrap_or_default()
}

fn tax_cap(tax: &Taxonomy, key: &str) -> String {
    tax.cap.get(key).cloned().unwrap_or_default()
}

/// `WP_Terms_List_Table`.
pub struct WpTermsListTable {
    pub base: ListTableBase,
    /// `$this->items`.
    pub items: Vec<Term>,
    /// `$this->callback_args` (`number`, `offset`, `search`, `orderby` set?).
    pub callback_number: i64,
    pub callback_offset: i64,
    pub callback_search: String,
    pub callback_has_orderby: bool,
    /// `$this->screen->taxonomy`.
    pub taxonomy: String,
    /// `$this->screen->post_type`.
    pub screen_post_type: String,
    /// The `global $post_type` fixed up by the constructor (`post` fallback).
    pub post_type: String,
    /// `$this->level` (set by `single_row()`).
    level: i64,
}

impl WpTermsListTable {
    /// `new WP_Terms_List_Table( $args )`; `Err` = `wp_die( 'Invalid taxonomy.' )`.
    pub fn new(ctx: &Ctx, screen: Option<&str>) -> RfResult<Self> {
        let sref = match screen {
            Some(id) => Some(crate::screen::convert_to_screen(ctx, id)),
            None => get_current_screen(ctx),
        };
        let (screen_tax, screen_pt) = sref
            .map(|s| {
                let s = s.borrow();
                (s.taxonomy.clone(), s.post_type.clone())
            })
            .unwrap_or_default();
        let taxonomy = if screen_tax.is_empty() { "post_tag".to_string() } else { screen_tax.clone() };
        if !rf_models::taxonomies::taxonomy_exists(ctx, &taxonomy) {
            return Err(die(ctx, &__(ctx, "Invalid taxonomy.")));
        }
        let show_ui = rf_models::post_types::get_post_types(ctx, &json!({"show_ui": true}), "and");
        let post_type = if screen_pt.is_empty() || !show_ui.contains(&screen_pt) { "post".to_string() } else { screen_pt.clone() };
        let tax_name = if screen_tax.is_empty() { taxonomy.clone() } else { screen_tax.clone() };
        let columns = terms_columns(ctx, &tax_name);
        let base = ListTableBase::new(ctx, "tags", "tag", false, screen, columns);
        Ok(WpTermsListTable {
            base,
            items: Vec::new(),
            callback_number: 0,
            callback_offset: 0,
            callback_search: String::new(),
            callback_has_orderby: false,
            taxonomy: screen_tax,
            screen_post_type: screen_pt,
            post_type,
            level: 0,
        })
    }

    fn tax(&self, ctx: &Ctx) -> Option<Rc<Taxonomy>> {
        rf_models::taxonomies::get_taxonomy(ctx, &self.taxonomy)
    }

    /// `ajax_user_can()`.
    pub fn ajax_user_can(&self, ctx: &Ctx) -> bool {
        self.tax(ctx).is_some_and(|t| can(ctx, &tax_cap(&t, "manage_terms")))
    }

    /// `prepare_items()`.
    pub fn prepare_items(&mut self, ctx: &Ctx) -> RfResult<()> {
        let taxonomy = self.taxonomy.clone();
        let mut per_page = self.get_items_per_page(ctx, &format!("edit_{taxonomy}_per_page"), 20);
        if taxonomy == "post_tag" {
            per_page = value_intval(&apply_filters(ctx, "edit_tags_per_page", json!(per_page), &[]));
            per_page = value_intval(&apply_filters(ctx, "tagsperpage", json!(per_page), &[]));
        } else if taxonomy == "category" {
            per_page = value_intval(&apply_filters(ctx, "edit_categories_per_page", json!(per_page), &[]));
        }
        let search = if req_nonempty(ctx, "s") { req(ctx, "s").unwrap_or_default().trim().to_string() } else { String::new() };
        let page = self.get_pagenum(ctx);
        let mut args = json!({
            "taxonomy": taxonomy,
            "search": search,
            "page": page,
            "number": per_page,
            "hide_empty": 0,
        });
        if req_nonempty(ctx, "orderby") {
            args["orderby"] = json!(req(ctx, "orderby").unwrap_or_default().trim());
        }
        if req_nonempty(ctx, "order") {
            args["order"] = json!(req(ctx, "order").unwrap_or_default().trim());
        }
        let offset = (page - 1) * per_page;
        args["offset"] = json!(offset);
        self.callback_number = per_page;
        self.callback_offset = offset;
        self.callback_search = search.clone();
        self.callback_has_orderby = args.get("orderby").is_some();
        if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &taxonomy) && !self.callback_has_orderby {
            args["number"] = json!(0);
            args["offset"] = json!(0);
        }
        self.items = match rf_models::terms::query::get_terms(ctx, &args)? {
            Ok(rf_models::terms::query::TermsResult::Terms(t)) => t,
            _ => Vec::new(),
        };
        let total = rf_models::terms::wp_count_terms(ctx, &json!({"taxonomy": taxonomy, "search": search}))?.unwrap_or(0);
        self.set_pagination_args(ctx, total as i64, per_page, None)
    }

    /// `_rows( $taxonomy, $terms, &$children, $start, $per_page, &$count, $parent_term, $level )`.
    #[allow(clippy::too_many_arguments)]
    fn _rows(
        &mut self,
        ctx: &Ctx,
        taxonomy: &str,
        terms: Vec<Term>,
        children: &IndexMap<u64, Vec<u64>>,
        start: i64,
        per_page: i64,
        count: &mut i64,
        parent_term: u64,
        level: i64,
    ) -> RfResult<()> {
        let end = start + per_page;
        let searching = req_nonempty(ctx, "s");
        let mut remaining = terms.clone();
        for term in &terms {
            if *count >= end {
                break;
            }
            if term.parent != parent_term && !searching {
                continue;
            }
            if *count == start && term.parent > 0 && !searching {
                let mut my_parents: Vec<Term> = Vec::new();
                let mut parent_ids: Vec<u64> = Vec::new();
                let mut p = term.parent;
                while p != 0 {
                    let Some(my_parent) = rf_models::terms::get_term(ctx, p, taxonomy)? else { break };
                    p = my_parent.parent;
                    my_parents.push(my_parent);
                    if parent_ids.contains(&p) {
                        break;
                    }
                    parent_ids.push(p);
                }
                let mut num_parents = my_parents.len() as i64;
                while let Some(my_parent) = my_parents.pop() {
                    e(ctx, "\t");
                    let mut my_parent = my_parent;
                    self.single_row(ctx, &mut my_parent, level - num_parents)?;
                    num_parents -= 1;
                }
            }
            if *count >= start {
                e(ctx, "\t");
                self.single_row(ctx, &mut term.clone(), level)?;
            }
            *count += 1;
            remaining.retain(|t| t.term_id != term.term_id);
            if children.contains_key(&term.term_id) && !searching {
                self._rows(ctx, taxonomy, remaining.clone(), children, start, per_page, count, term.term_id, level + 1)?;
            }
        }
        Ok(())
    }

    /// `single_row( $tag, $level )`. Like PHP, `sanitize_term( $tag, $taxonomy )` updates
    /// the passed object in place (display context).
    pub fn single_row(&mut self, ctx: &Ctx, tag: &mut Term, level: i64) -> RfResult<()> {
        let taxonomy = if self.taxonomy.is_empty() { "post_tag".to_string() } else { self.taxonomy.clone() };
        rf_models::terms::sanitize_term(ctx, tag, &taxonomy, "display");
        // `is_term_publicly_viewable( $tag )` / `get_term_link( $tag )` run `get_term()` on
        // the object, whose `->filter( 'raw' )` resets `filter` (values stay display-sanitized).
        tag.filter = "raw".into();
        let tag = tag.clone();
        self.level = level;
        let level_class = if tag.parent != 0 {
            format!("level-{}", rf_models::terms::get_ancestors(ctx, tag.term_id, &taxonomy, "taxonomy")?.len())
        } else {
            "level-0".to_string()
        };
        e(ctx, &format!("<tr id=\"tag-{}\" class=\"{level_class}\">", tag.term_id));
        let mut cells: IndexMap<String, String> = IndexMap::new();
        let columns = self.get_column_info(ctx).columns;
        for name in columns.keys() {
            let content = match name.as_str() {
                "cb" => self.column_cb(ctx, &tag),
                "name" => self.column_name(ctx, &tag)?,
                "description" => self.column_description(ctx, &tag),
                "slug" => apply_filters_str(ctx, "editable_slug", tag.slug.clone(), &[term_value(&tag)]),
                "posts" => self.column_posts(ctx, &tag),
                "links" => self.column_links(ctx, &tag),
                other => to_php_string(&apply_filters(
                    ctx,
                    &format!("manage_{}_custom_column", self.taxonomy),
                    json!(""),
                    &[json!(other), json!(tag.term_id)],
                )),
            };
            cells.insert(name.clone(), content);
        }
        let actions = self.row_actions_for(ctx, &tag)?;
        let aria = tag.name.clone();
        self.single_row_columns(
            ctx,
            &aria,
            &mut |name, _c, _d, _p| {
                let s = cells.get(name).cloned().unwrap_or_default();
                if name == "cb" { Cell::Cb(s) } else { Cell::Content(s) }
            },
            &mut |name, primary| if name == primary { actions.clone() } else { String::new() },
        );
        e(ctx, "</tr>");
        Ok(())
    }

    /// `column_cb( $item )`.
    pub fn column_cb(&self, ctx: &Ctx, tag: &Term) -> String {
        if can_id(ctx, "delete_term", tag.term_id) {
            format!(
                "<input type=\"checkbox\" name=\"delete_tags[]\" value=\"{id}\" id=\"cb-select-{id}\" /><label for=\"cb-select-{id}\"><span class=\"screen-reader-text\">{}</span></label>",
                sprintf(&__(ctx, "Select %s"), &[&tag.name]),
                id = tag.term_id
            )
        } else {
            "&nbsp;".into()
        }
    }

    /// `column_name( $tag )`.
    pub fn column_name(&self, ctx: &Ctx, tag: &Term) -> RfResult<String> {
        let taxonomy = self.taxonomy.clone();
        let pad = "&#8212; ".repeat(self.level.max(0) as usize);
        let mut name = apply_filters_str(ctx, "term_name", format!("{pad} {}", tag.name), &[term_value(tag)]);
        let mut qe = rf_models::terms::get_term(ctx, tag.term_id, &taxonomy)?.unwrap_or_else(|| tag.clone());
        rf_models::terms::sanitize_term(ctx, &mut qe, &taxonomy, "edit");
        let uri = term_list_uri(ctx);
        if let Some(edit_link) = crate::links::get_edit_term_link(ctx, tag.term_id, &taxonomy, &self.screen_post_type) {
            let edit_link = add_query_arg(&[("wp_http_referer", Some(&urlencode(&uri)))], &edit_link);
            name = format!("<a class=\"row-title\" href=\"{}\">{name}</a>", esc_url(ctx, &edit_link));
        }
        let mut out = format!("<strong>{name}</strong><br />");
        if apply_filters_bool(ctx, "quick_edit_enabled_for_taxonomy", true, &[json!(taxonomy)]) {
            out.push_str(&format!("<div class=\"hidden\" id=\"inline_{}\">", qe.term_id));
            out.push_str(&format!("<div class=\"name\">{}</div>", qe.name));
            out.push_str(&format!("<div class=\"slug\">{}</div>", apply_filters_str(ctx, "editable_slug", qe.slug.clone(), &[term_value(&qe)])));
            out.push_str(&format!("<div class=\"parent\">{}</div></div>", qe.parent));
        }
        Ok(out)
    }

    /// `handle_row_actions( $item, $column_name, $primary )` for the primary column.
    fn row_actions_for(&self, ctx: &Ctx, tag: &Term) -> RfResult<String> {
        let taxonomy = self.taxonomy.clone();
        let uri = term_list_uri(ctx);
        let mut actions: IndexMap<String, String> = IndexMap::new();
        if can_id(ctx, "edit_term", tag.term_id) {
            let link = crate::links::get_edit_term_link(ctx, tag.term_id, &taxonomy, &self.screen_post_type).unwrap_or_default();
            actions.insert(
                "edit".into(),
                format!(
                    "<a href=\"{}\" aria-label=\"{}\">{}</a>",
                    esc_url(ctx, &add_query_arg(&[("wp_http_referer", Some(&urlencode(&uri)))], &link)),
                    esc_attr(ctx, &sprintf(&__(ctx, "Edit &#8220;%s&#8221;"), &[&tag.name])),
                    __(ctx, "Edit")
                ),
            );
            if apply_filters_bool(ctx, "quick_edit_enabled_for_taxonomy", true, &[json!(taxonomy)]) {
                actions.insert(
                    "inline hide-if-no-js".into(),
                    format!(
                        "<button type=\"button\" class=\"button-link editinline\" aria-label=\"{}\" aria-expanded=\"false\">{}</button>",
                        esc_attr(ctx, &sprintf(&__(ctx, "Quick edit &#8220;%s&#8221; inline"), &[&tag.name])),
                        __(ctx, "Quick&nbsp;Edit")
                    ),
                );
            }
        }
        if can_id(ctx, "delete_term", tag.term_id) {
            actions.insert(
                "delete".into(),
                format!(
                    "<a href=\"{}\" class=\"delete-tag aria-button-if-js\" aria-label=\"{}\">{}</a>",
                    rf_auth::nonces::wp_nonce_url(
                        ctx,
                        &format!("edit-tags.php?action=delete&amp;taxonomy={taxonomy}&amp;tag_ID={}", tag.term_id),
                        &format!("delete-tag_{}", tag.term_id),
                        "_wpnonce"
                    ),
                    esc_attr(ctx, &sprintf(&__(ctx, "Delete &#8220;%s&#8221;"), &[&tag.name])),
                    __(ctx, "Delete")
                ),
            );
        }
        if rf_models::terms::is_term_publicly_viewable(ctx, tag.term_id)? {
            actions.insert(
                "view".into(),
                format!(
                    "<a href=\"{}\" aria-label=\"{}\">{}</a>",
                    crate::links::get_term_link(ctx, tag.term_id, &tag.taxonomy),
                    esc_attr(ctx, &sprintf(&__(ctx, "View &#8220;%s&#8221; archive"), &[&tag.name])),
                    __(ctx, "View")
                ),
            );
        }
        let av = Value::Object(actions.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        let av = apply_filters(ctx, "tag_row_actions", av, &[term_value(tag)]);
        let av = apply_filters(ctx, &format!("{taxonomy}_row_actions"), av, &[term_value(tag)]);
        Ok(row_actions(ctx, &crate::screen::value_to_str_map(&av), false))
    }

    /// `column_description( $tag )`.
    pub fn column_description(&self, ctx: &Ctx, tag: &Term) -> String {
        if !tag.description.is_empty() && tag.description != "0" {
            tag.description.clone()
        } else {
            format!("<span aria-hidden=\"true\">&#8212;</span><span class=\"screen-reader-text\">{}</span>", __(ctx, "No description"))
        }
    }

    /// `column_posts( $tag )`.
    pub fn column_posts(&self, ctx: &Ctx, tag: &Term) -> String {
        let count = number_format_i18n(ctx, tag.count);
        let Some(tax) = self.tax(ctx) else { return count };
        let show_ui = rf_models::post_types::get_post_type_object(ctx, &self.screen_post_type).is_some_and(|p| p.show_ui);
        if !show_ui {
            return count;
        }
        let qv = match &tax.query_var {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            _ => None,
        };
        let mut args: Vec<(String, String)> = match qv {
            Some(q) => vec![(q, tag.slug.clone())],
            None => vec![("taxonomy".into(), tax.name.clone()), ("term".into(), tag.slug.clone())],
        };
        if self.screen_post_type != "post" {
            args.push(("post_type".into(), self.screen_post_type.clone()));
        }
        let pairs: Vec<(&str, Option<&str>)> = args.iter().map(|(k, v)| (k.as_str(), Some(v.as_str()))).collect();
        let base = if self.screen_post_type == "attachment" { "upload.php" } else { "edit.php" };
        format!("<a href='{}'>{count}</a>", esc_url(ctx, &add_query_arg(&pairs, base)))
    }

    /// `column_links( $tag )`.
    pub fn column_links(&self, ctx: &Ctx, tag: &Term) -> String {
        let count = number_format_i18n(ctx, tag.count);
        if count != "0" && !count.is_empty() { format!("<a href='link-manager.php?cat_id={}'>{count}</a>", tag.term_id) } else { count }
    }

    /// `inline_edit()`.
    pub fn inline_edit(&mut self, ctx: &Ctx) {
        let Some(tax) = self.tax(ctx) else { return };
        if !can(ctx, &tax_cap(&tax, "edit_terms")) {
            return;
        }
        let n = self.get_column_count(ctx);
        e(ctx, &format!("\n\t\t<form method=\"get\">\n\t\t<table style=\"display: none\"><tbody id=\"inlineedit\">\n\n\t\t\t<tr id=\"inline-edit\" class=\"inline-edit-row\" style=\"display: none\">\n\t\t\t<td colspan=\"{n}\" class=\"colspanchange\">\n\t\t\t<div class=\"inline-edit-wrapper\">\n\n\t\t\t<fieldset>\n\t\t\t\t<legend class=\"inline-edit-legend\">"));
        e(ctx, &__(ctx, "Quick Edit"));
        e(ctx, "</legend>\n\t\t\t\t<div class=\"inline-edit-col\">\n\t\t\t\t<label>\n\t\t\t\t\t<span class=\"title\">");
        e(ctx, &_x(ctx, "Name", "term name"));
        e(ctx, "</span>\n\t\t\t\t\t<span class=\"input-text-wrap\"><input type=\"text\" name=\"name\" class=\"ptitle\" value=\"\" /></span>\n\t\t\t\t</label>\n\n\t\t\t\t<label>\n\t\t\t\t\t<span class=\"title\">");
        e(ctx, &__(ctx, "Slug"));
        e(ctx, "</span>\n\t\t\t\t\t<span class=\"input-text-wrap\"><input type=\"text\" name=\"slug\" class=\"ptitle\" value=\"\" /></span>\n\t\t\t\t</label>\n\t\t\t\t</div>\n\t\t\t</fieldset>\n\n\t\t\t");
        let core = ["cb", "description", "name", "slug", "posts"];
        for name in self.get_column_info(ctx).columns.keys() {
            if core.contains(&name.as_str()) {
                continue;
            }
            do_action(ctx, "quick_edit_custom_box", &[json!(name), json!("edit-tags"), json!(self.taxonomy)]);
        }
        e(ctx, "\n\t\t\t<div class=\"inline-edit-save submit\">\n\t\t\t\t<button type=\"button\" class=\"save button button-primary\">");
        e(ctx, &label(&tax, "update_item"));
        e(ctx, "</button>\n\t\t\t\t<button type=\"button\" class=\"cancel button\">");
        e(ctx, &__(ctx, "Cancel"));
        e(ctx, "</button>\n\t\t\t\t<span class=\"spinner\"></span>\n\n\t\t\t\t");
        e(ctx, &rf_auth::nonces::wp_nonce_field(ctx, "taxinlineeditnonce", "_inline_edit", false));
        e(ctx, "\t\t\t\t<input type=\"hidden\" name=\"taxonomy\" value=\"");
        e(ctx, &esc_attr(ctx, &self.taxonomy));
        e(ctx, "\" />\n\t\t\t\t<input type=\"hidden\" name=\"post_type\" value=\"");
        e(ctx, &esc_attr(ctx, &self.screen_post_type));
        e(ctx, "\" />\n\n\t\t\t\t");
        wp_admin_notice(ctx, "<p class=\"error\"></p>", &NoticeArgs {
                kind: "error".into(),
                additional_classes: vec!["notice-alt".into(), "inline".into(), "hidden".into()],
                paragraph_wrap: false,
                ..Default::default()
            });
        e(ctx, "\t\t\t</div>\n\t\t\t</div>\n\n\t\t\t</td></tr>\n\n\t\t</tbody></table>\n\t\t</form>\n\t\t");
    }
}

/// `$uri = wp_doing_ajax() ? wp_get_referer() : $_SERVER['REQUEST_URI']`.
fn term_list_uri(ctx: &Ctx) -> String {
    if rf_auth::request::wp_doing_ajax(ctx) {
        rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default()
    } else {
        crate::state::request_uri(ctx)
    }
}

/// `WP_Terms_List_Table::get_columns()` (before `manage_{screen}_columns`).
fn terms_columns(ctx: &Ctx, taxonomy: &str) -> IndexMap<String, String> {
    let mut c = IndexMap::new();
    c.insert("cb".into(), "<input type=\"checkbox\" />".into());
    c.insert("name".into(), _x(ctx, "Name", "term name"));
    c.insert("description".into(), __(ctx, "Description"));
    c.insert("slug".into(), __(ctx, "Slug"));
    if taxonomy == "link_category" {
        c.insert("links".into(), __(ctx, "Links"));
    } else {
        c.insert("posts".into(), _x(ctx, "Count", "Number/count of items"));
    }
    c
}

impl ListTable for WpTermsListTable {
    fn base(&self) -> &ListTableBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ListTableBase {
        &mut self.base
    }
    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String> {
        terms_columns(ctx, &self.taxonomy)
    }
    fn has_items(&self) -> bool {
        !self.items.is_empty()
    }
    fn no_items(&self, ctx: &Ctx) {
        if let Some(t) = self.tax(ctx) {
            e(ctx, &label(&t, "not_found"));
        }
    }
    fn get_sortable_columns(&self, ctx: &Ctx) -> Value {
        let name_text = if !get_isset(ctx, "orderby") && rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &self.taxonomy) {
            __(ctx, "Table ordered hierarchically.")
        } else {
            __(ctx, "Table ordered by Name.")
        };
        json!({
            "name": ["name", false, _x(ctx, "Name", "term name"), name_text, "asc"],
            "description": ["description", false, __(ctx, "Description"), __(ctx, "Table ordered by Description.")],
            "slug": ["slug", false, __(ctx, "Slug"), __(ctx, "Table ordered by Slug.")],
            "posts": ["count", false, _x(ctx, "Count", "Number/count of items"), __(ctx, "Table ordered by Posts Count.")],
            "links": ["count", false, __(ctx, "Links"), __(ctx, "Table ordered by Links.")],
        })
    }
    fn get_bulk_actions(&self, ctx: &Ctx) -> Value {
        let mut a = serde_json::Map::new();
        if self.tax(ctx).is_some_and(|t| can(ctx, &tax_cap(&t, "delete_terms"))) {
            a.insert("delete".into(), json!(__(ctx, "Delete")));
        }
        Value::Object(a)
    }
    fn current_action(&self, ctx: &Ctx) -> Option<String> {
        if req_isset(ctx, "action") && req_isset(ctx, "delete_tags") && req(ctx, "action").as_deref() == Some("delete") {
            return Some("bulk-delete".into());
        }
        crate::list_table::base_current_action(ctx)
    }
    fn get_default_primary_column_name(&self, _ctx: &Ctx) -> String {
        "name".into()
    }
    fn display_rows(&mut self, ctx: &Ctx) {
        let items = self.items.clone();
        for t in items {
            let _ = self.single_row(ctx, &mut t.clone(), 0);
        }
    }
    /// `display_rows_or_placeholder()` (hierarchical walk via `_rows()`).
    fn display_rows_or_placeholder(&mut self, ctx: &Ctx) {
        let taxonomy = self.taxonomy.clone();
        if self.items.is_empty() {
            let n = self.get_column_count(ctx);
            e(ctx, &format!("<tr class=\"no-items\"><td class=\"colspanchange\" colspan=\"{n}\">"));
            self.no_items(ctx);
            e(ctx, "</td></tr>");
            return;
        }
        if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &taxonomy) && !self.callback_has_orderby {
            let children = if !self.callback_search.is_empty() {
                IndexMap::new()
            } else {
                rf_models::terms::_get_term_hierarchy(ctx, &taxonomy).unwrap_or_default()
            };
            let mut count = 0;
            let items = self.items.clone();
            let (start, number) = (self.callback_offset, self.callback_number);
            let _ = self._rows(ctx, &taxonomy, items, &children, start, number, &mut count, 0, 0);
        } else {
            self.display_rows(ctx);
        }
    }
}

/// `wp-admin/includes/edit-tag-messages.php`: the `$message` for `$_REQUEST['message']`.
pub fn edit_tag_message(ctx: &Ctx, taxonomy: &str) -> Option<String> {
    let messages = edit_tag_messages(ctx);
    let msg = req_int(ctx, "message");
    if msg == 0 {
        return None;
    }
    let pick = |set: &Value| -> Option<Value> {
        match set {
            Value::Array(a) if msg >= 0 => a.get(msg as usize).cloned(),
            Value::Object(m) => m.get(&msg.to_string()).cloned(),
            _ => None,
        }
    };
    match messages.get(taxonomy) {
        Some(set) => pick(set).map(|v| to_php_string(&v)),
        None => messages.get("_item").and_then(pick).map(|v| to_php_string(&v)),
    }
}

fn die_perm(ctx: &Ctx, message: &str) -> rf_core::RfError {
    let m = format!("<h1>{}</h1><p>{message}</p>", __(ctx, "You need a higher level of permission."));
    rf_auth::die::wp_die(ctx, m.as_str(), "", 403u16)
}

/// The request as a PHP array for `wp_insert_term()` / `wp_update_term()` (`$_POST`).
fn post_array(ctx: &Ctx) -> Value {
    ctx.req.post.clone()
}

/// `wp-admin/edit-tags.php`.
pub fn edit_tags_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let taxnow = crate::state::taxnow(ctx);
    if taxnow.is_empty() {
        return Err(die(ctx, &__(ctx, "Invalid taxonomy.")));
    }
    let Some(tax) = rf_models::taxonomies::get_taxonomy(ctx, &taxnow) else {
        return Err(die(ctx, &__(ctx, "Invalid taxonomy.")));
    };
    if !rf_models::taxonomies::get_taxonomies(ctx, &json!({"show_ui": true}), "and").contains(&tax.name) {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit terms in this taxonomy.")));
    }
    if !can(ctx, &tax_cap(&tax, "manage_terms")) {
        return Err(die_perm(ctx, &__(ctx, "Sorry, you are not allowed to manage terms in this taxonomy.")));
    }
    let mut table = WpTermsListTable::new(ctx, None)?;
    let taxonomy = if table.taxonomy.is_empty() { "post_tag".to_string() } else { table.taxonomy.clone() };
    let post_type = table.post_type.clone();
    let pagenum = table.get_pagenum(ctx);
    crate::state::set_title(ctx, &label(&tax, "name"));
    if post_type != "post" {
        crate::state::set_parent_file(ctx, &if post_type == "attachment" { "upload.php".to_string() } else { format!("edit.php?post_type={post_type}") });
        crate::state::set_submenu_file(ctx, &format!("edit-tags.php?taxonomy={taxonomy}&amp;post_type={post_type}"));
    } else if tax.name == "link_category" {
        crate::state::set_parent_file(ctx, "link-manager.php");
        crate::state::set_submenu_file(ctx, "edit-tags.php?taxonomy=link_category");
    } else {
        crate::state::set_parent_file(ctx, "edit.php");
        crate::state::set_submenu_file(ctx, &format!("edit-tags.php?taxonomy={taxonomy}"));
    }
    add_screen_option(ctx, "per_page", json!({"default": 20, "option": format!("edit_{}_per_page", tax.name)}));
    if let Some(screen) = get_current_screen(ctx) {
        let (a, b) = (label(&tax, "items_list_navigation"), label(&tax, "items_list"));
        screen.borrow_mut().set_screen_reader_content(ctx, &[("heading_pagination", &a), ("heading_list", &b)]);
    }

    let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_else(|| ctx.request_uri());
    let referer = remove_query_arg(&["_wp_http_referer", "_wpnonce", "error", "message", "paged"], &referer);
    let mut location: Option<String> = None;
    match table.current_action(ctx).as_deref() {
        Some("add-tag") => {
            check_admin_referer(ctx, "add-tag", "_wpnonce_add-tag")?;
            if !can(ctx, &tax_cap(&tax, "edit_terms")) {
                return Err(die_perm(ctx, &__(ctx, "Sorry, you are not allowed to create terms in this taxonomy.")));
            }
            let name = ctx.req.post.get("tag-name").cloned().unwrap_or(Value::Null);
            let ret = rf_models::terms::wp_insert_term_value(ctx, &name, &taxonomy, &post_array(ctx))?;
            location = Some(if ret.is_ok() {
                add_query_arg(&[("message", Some("1"))], &referer)
            } else {
                add_query_arg(&[("error", Some("1")), ("message", Some("4"))], &referer)
            });
        }
        Some("delete") => {
            if req_isset(ctx, "tag_ID") {
                let tag_id = req_int(ctx, "tag_ID");
                check_admin_referer(ctx, &format!("delete-tag_{tag_id}"), "_wpnonce")?;
                if !can_id(ctx, "delete_term", tag_id.max(0) as u64) {
                    return Err(die_perm(ctx, &__(ctx, "Sorry, you are not allowed to delete this item.")));
                }
                let _ = rf_models::terms::wp_delete_term(ctx, tag_id.max(0) as u64, &taxonomy, &json!({}))?;
                let l = add_query_arg(&[("message", Some("2"))], &referer);
                location = Some(remove_query_arg(&["tag_ID", "action"], &l));
            }
        }
        Some("bulk-delete") => {
            check_admin_referer(ctx, "bulk-tags", "_wpnonce")?;
            if !can(ctx, &tax_cap(&tax, "delete_terms")) {
                return Err(die_perm(ctx, &__(ctx, "Sorry, you are not allowed to delete these items.")));
            }
            for id in req_list(ctx, "delete_tags") {
                let id = value_intval(&json!(id));
                if id > 0 {
                    let _ = rf_models::terms::wp_delete_term(ctx, id as u64, &taxonomy, &json!({}))?;
                }
            }
            location = Some(add_query_arg(&[("message", Some("6"))], &referer));
        }
        Some("edit") => {
            if req_isset(ctx, "tag_ID") {
                let term_id = req_int(ctx, "tag_ID").max(0) as u64;
                if rf_models::terms::get_term(ctx, term_id, "")?.is_none() {
                    return Err(die(ctx, &__(ctx, "You attempted to edit an item that does not exist. Perhaps it was deleted?")));
                }
                let link = crate::links::get_edit_term_link(ctx, term_id, &taxonomy, &post_type).unwrap_or_default();
                return Err(redirect_exit(ctx, &rf_formatting::escape::esc_url_raw(ctx, &link, None)));
            }
        }
        Some("editedtag") => {
            let tag_id = ctx.req.post.get("tag_ID").map(value_intval).unwrap_or(0);
            check_admin_referer(ctx, &format!("update-tag_{tag_id}"), "_wpnonce")?;
            if !can_id(ctx, "edit_term", tag_id.max(0) as u64) {
                return Err(die_perm(ctx, &__(ctx, "Sorry, you are not allowed to edit this item.")));
            }
            if rf_models::terms::get_term(ctx, tag_id.max(0) as u64, &taxonomy)?.is_none() {
                return Err(die(ctx, &__(ctx, "You attempted to edit an item that does not exist. Perhaps it was deleted?")));
            }
            let ret = rf_models::terms::wp_update_term(ctx, tag_id.max(0) as u64, &taxonomy, &post_array(ctx))?;
            location = Some(if ret.is_ok() {
                add_query_arg(&[("message", Some("3"))], &referer)
            } else {
                add_query_arg(&[("error", Some("1")), ("message", Some("5"))], &referer)
            });
        }
        Some(action) if req_isset(ctx, "delete_tags") => {
            check_admin_referer(ctx, "bulk-tags", "_wpnonce")?;
            let screen = table.base.screen_id();
            let tags = Value::Array(req_list(ctx, "delete_tags").into_iter().map(Value::String).collect());
            let l = apply_filters(ctx, &format!("handle_bulk_actions-{screen}"), Value::Bool(false), &[json!(action), tags]);
            if rf_core::php::truthy(&l) {
                location = Some(to_php_string(&l));
            }
        }
        _ => {}
    }
    if location.is_none() && req_nonempty(ctx, "_wp_http_referer") {
        location = Some(remove_query_arg(&["_wp_http_referer", "_wpnonce"], &ctx.request_uri()));
    }
    if let Some(mut l) = location {
        if pagenum > 1 {
            l = add_query_arg(&[("paged", Some(&pagenum.to_string()))], &l);
        }
        if pagenum == 1 {
            l = remove_query_arg(&["paged"], &l);
        }
        let tv = serde_json::to_value(&*tax).unwrap_or(Value::Null);
        let l = apply_filters_str(ctx, "redirect_term_location", l, &[tv]);
        return Err(redirect_exit(ctx, &l));
    }

    table.prepare_items(ctx)?;
    let total_pages = table.get_pagination_arg(ctx, "total_pages");
    if pagenum > total_pages && total_pages > 0 {
        let url = add_query_arg(&[("paged", Some(&total_pages.to_string()))], &ctx.request_uri());
        return Err(redirect_exit(ctx, &url));
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "admin-tags");
    let can_edit_terms = can(ctx, &tax_cap(&tax, "edit_terms"));
    if can_edit_terms {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "inline-edit-tax");
    }
    if matches!(taxonomy.as_str(), "category" | "link_category" | "post_tag") {
        edit_tags_help(ctx, &taxonomy);
    }
    admin_header(ctx)?;
    let message = edit_tag_message(ctx, &taxonomy);
    let import_link = if rf_core::plugin::is_plugin_active(ctx, "wpcat2tag-importer/wpcat2tag-importer.php") {
        admin_url(ctx, "admin.php?import=wpcat2tag")
    } else {
        admin_url(ctx, "import.php")
    };
    e(ctx, "\n<div class=\"wrap nosubsub\">\n<h1 class=\"wp-heading-inline\">");
    e(ctx, &esc_html(ctx, &label(&tax, "name")));
    e(ctx, "</h1>\n\n");
    if let Some(s) = req(ctx, "s").filter(|s| !s.is_empty()) {
        e(ctx, "<span class=\"subtitle\">");
        e(ctx, &sprintf(&__(ctx, "Search results for: %s"), &[&format!("<strong>{}</strong>", esc_html(ctx, &s))]));
        e(ctx, "</span>");
    }
    e(ctx, "\n<hr class=\"wp-header-end\">\n\n");
    let class = if req_isset(ctx, "error") { "error" } else { "updated" };
    if let Some(m) = message.filter(|m| !m.is_empty()) {
        wp_admin_notice(ctx, &m, &NoticeArgs {
                id: "message".into(),
                additional_classes: vec![class.into()],
                dismissible: true,
                ..Default::default()
            });
        crate::state::set_request_uri(ctx, &remove_query_arg(&["message", "error"], &crate::state::request_uri(ctx)));
    }
    e(ctx, "<div id=\"ajax-response\"></div>\n\n<form class=\"search-form wp-clearfix\" method=\"get\">\n<input type=\"hidden\" name=\"taxonomy\" value=\"");
    e(ctx, &esc_attr(ctx, &taxonomy));
    e(ctx, "\" />\n<input type=\"hidden\" name=\"post_type\" value=\"");
    e(ctx, &esc_attr(ctx, &post_type));
    e(ctx, "\" />\n\n");
    table.search_box(ctx, &label(&tax, "search_items"), "tag");
    e(ctx, "\n</form>\n\n");
    let hierarchical = rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &taxonomy);
    if can_edit_terms {
        e(ctx, "<div id=\"col-container\" class=\"wp-clearfix\">\n\n<div id=\"col-left\">\n<div class=\"col-wrap\">\n\n\t");
        match taxonomy.as_str() {
            "category" => do_action(ctx, "add_category_form_pre", &[json!({"parent": 0})]),
            "link_category" => do_action(ctx, "add_link_category_form_pre", &[json!({"parent": 0})]),
            _ => do_action(ctx, "add_tag_form_pre", &[json!(taxonomy)]),
        }
        do_action(ctx, &format!("{taxonomy}_pre_add_form"), &[json!(taxonomy)]);
        e(ctx, "\n<div class=\"form-wrap\">\n<h2>");
        e(ctx, &label(&tax, "add_new_item"));
        e(ctx, "</h2>\n<form id=\"addtag\" method=\"post\" action=\"edit-tags.php\" class=\"validate\"\n\t");
        do_action(ctx, &format!("{taxonomy}_term_new_form_tag"), &[]);
        e(ctx, ">\n<input type=\"hidden\" name=\"action\" value=\"add-tag\" />\n<input type=\"hidden\" name=\"screen\" value=\"");
        e(ctx, &esc_attr(ctx, &table.base.screen_id()));
        e(ctx, "\" />\n<input type=\"hidden\" name=\"taxonomy\" value=\"");
        e(ctx, &esc_attr(ctx, &taxonomy));
        e(ctx, "\" />\n<input type=\"hidden\" name=\"post_type\" value=\"");
        e(ctx, &esc_attr(ctx, &post_type));
        e(ctx, "\" />\n\t");
        e(ctx, &crate::util::wp_nonce_field(ctx, "add-tag", "_wpnonce_add-tag", true));
        e(ctx, "\n<div class=\"form-field form-required term-name-wrap\">\n\t<label for=\"tag-name\">");
        e(ctx, &_x(ctx, "Name", "term name"));
        e(ctx, "</label>\n\t<input name=\"tag-name\" id=\"tag-name\" type=\"text\" value=\"\" size=\"40\" aria-required=\"true\" aria-describedby=\"name-description\" />\n\t<p id=\"name-description\">");
        e(ctx, &label(&tax, "name_field_description"));
        e(ctx, "</p>\n</div>\n<div class=\"form-field term-slug-wrap\">\n\t<label for=\"tag-slug\">");
        e(ctx, &__(ctx, "Slug"));
        e(ctx, "</label>\n\t<input name=\"slug\" id=\"tag-slug\" type=\"text\" value=\"\" size=\"40\" aria-describedby=\"slug-description\" />\n\t<p id=\"slug-description\">");
        e(ctx, &label(&tax, "slug_field_description"));
        e(ctx, "</p>\n</div>\n\t");
        if hierarchical {
            e(ctx, "<div class=\"form-field term-parent-wrap\">\n\t<label for=\"parent\">");
            e(ctx, &esc_html(ctx, &label(&tax, "parent_item")));
            e(ctx, "</label>\n\t\t");
            let args = json!({
                "hide_empty": 0,
                "hide_if_empty": false,
                "taxonomy": taxonomy,
                "name": "parent",
                "orderby": "name",
                "hierarchical": true,
                "show_option_none": __(ctx, "None"),
            });
            let mut args = apply_filters(ctx, "taxonomy_parent_dropdown_args", args, &[json!(taxonomy), json!("new")]);
            if let Value::Object(m) = &mut args {
                m.insert("aria_describedby".into(), json!("parent-description"));
            }
            crate::dropdowns::wp_dropdown_categories(ctx, &args);
            e(ctx, "\t\t");
            e(ctx, "\t\t<p id=\"parent-description\">");
            if taxonomy == "category" {
                e(ctx, &__(ctx, "Categories, unlike tags, can have a hierarchy. You might have a Jazz category, and under that have children categories for Bebop and Big Band. Totally optional."));
            } else {
                e(ctx, &label(&tax, "parent_field_description"));
            }
            e(ctx, "</p>\n\t");
            e(ctx, "</div>\n\t");
        }
        e(ctx, "<div class=\"form-field term-description-wrap\">\n\t<label for=\"tag-description\">");
        e(ctx, &__(ctx, "Description"));
        e(ctx, "</label>\n\t<textarea name=\"description\" id=\"tag-description\" rows=\"5\" cols=\"40\" aria-describedby=\"description-description\"></textarea>\n\t<p id=\"description-description\">");
        e(ctx, &label(&tax, "desc_field_description"));
        e(ctx, "</p>\n</div>\n\n\t");
        if !hierarchical {
            do_action(ctx, "add_tag_form_fields", &[json!(taxonomy)]);
        }
        do_action(ctx, &format!("{taxonomy}_add_form_fields"), &[json!(taxonomy)]);
        e(ctx, "\t<p class=\"submit\">\n\t\t");
        e(ctx, &get_submit_button(ctx, &label(&tax, "add_new_item"), "primary", "submit", false, None));
        e(ctx, "\t\t<span class=\"spinner\"></span>\n\t</p>\n\t");
        match taxonomy.as_str() {
            "category" => do_action(ctx, "edit_category_form", &[json!({"parent": 0})]),
            "link_category" => do_action(ctx, "edit_link_category_form", &[json!({"parent": 0})]),
            _ => do_action(ctx, "add_tag_form", &[json!(taxonomy)]),
        }
        do_action(ctx, &format!("{taxonomy}_add_form"), &[json!(taxonomy)]);
        e(ctx, "</form></div>\n</div>\n</div><!-- /col-left -->\n\n<div id=\"col-right\">\n<div class=\"col-wrap\">\n");
    }
    e(ctx, "\n");
    table.views(ctx);
    e(ctx, "\n<form id=\"posts-filter\" method=\"post\">\n<input type=\"hidden\" name=\"taxonomy\" value=\"");
    e(ctx, &esc_attr(ctx, &taxonomy));
    e(ctx, "\" />\n<input type=\"hidden\" name=\"post_type\" value=\"");
    e(ctx, &esc_attr(ctx, &post_type));
    e(ctx, "\" />\n\n");
    table.display(ctx);
    e(ctx, "\n</form>\n\n");
    if taxonomy == "category" {
        e(ctx, "<div class=\"form-wrap edit-term-notes\">\n<p>\n\t");
        let default_cat = value_intval(&opt_value(ctx, "default_category")).max(0) as u64;
        let cat_name = rf_models::terms::get_cat_name(ctx, default_cat)?;
        let cat_name = apply_filters_str(ctx, "the_category", cat_name, &[json!(""), json!("")]);
        e(ctx, &sprintf(
            &__(ctx, "Deleting a category does not delete the posts in that category. Instead, posts that were only assigned to the deleted category are set to the default category %s. The default category cannot be deleted."),
            &[&format!("<strong>{cat_name}</strong>")],
        ));
        e(ctx, "</p>\n\t");
        if can(ctx, "import") {
            e(ctx, "\t<p>\n\t\t");
            e(ctx, &sprintf(&__(ctx, "Categories can be selectively converted to tags using the <a href=\"%s\">category to tag converter</a>."), &[&esc_url(ctx, &import_link)]));
            e(ctx, "\t</p>\n\t");
        }
        e(ctx, "</div>\n");
    } else if taxonomy == "post_tag" && can(ctx, "import") {
        e(ctx, "<div class=\"form-wrap edit-term-notes\">\n<p>\n\t");
        e(ctx, &sprintf(&__(ctx, "Tags can be selectively converted to categories using the <a href=\"%s\">tag to category converter</a>."), &[&esc_url(ctx, &import_link)]));
        e(ctx, "\t</p>\n</div>\n\t");
    }
    do_action(ctx, &format!("after-{taxonomy}-table"), &[json!(taxonomy)]);
    if can_edit_terms {
        e(ctx, "</div>\n</div><!-- /col-right -->\n\n</div><!-- /col-container -->\n");
    }
    e(ctx, "\n</div><!-- /wrap -->\n\n");
    if !wp_is_mobile(ctx) {
        e(ctx, "<script>\ntry{document.forms.addtag['tag-name'].focus();}catch(e){}\n</script>\n\t");
    }
    table.inline_edit(ctx);
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// The help tabs of `edit-tags.php` for `category`, `link_category` and `post_tag`.
fn edit_tags_help(ctx: &Ctx, taxonomy: &str) {
    let Some(screen) = get_current_screen(ctx) else { return };
    let mut s = screen.borrow_mut();
    let mut help = match taxonomy {
        "category" => format!(
            "<p>{}</p>",
            sprintf(
                &__(ctx, "You can use categories to define sections of your site and group related posts. The default category is &#8220;Uncategorized&#8221; until you change it in your <a href=\"%s\">writing settings</a>."),
                &["options-writing.php"]
            )
        ),
        "link_category" => format!("<p>{}</p>", __(ctx, "You can create groups of links by using Link Categories. Link Category names must be unique and Link Categories are separate from the categories you use for posts.")),
        _ => format!("<p>{}</p>", __(ctx, "You can assign keywords to your posts using <strong>tags</strong>. Unlike categories, tags have no hierarchy, meaning there is no relationship from one tag to another.")),
    };
    if taxonomy == "link_category" {
        help.push_str(&format!("<p>{}</p>", __(ctx, "You can delete Link Categories in the Bulk Action pull-down, but that action does not delete the links within the category. Instead, it moves them to the default Link Category.")));
    } else {
        help.push_str(&format!("<p>{}</p>", __(ctx, "What&#8217;s the difference between categories and tags? Normally, tags are ad-hoc keywords that identify important information in your post (names, subjects, etc) that may or may not recur in other posts, while categories are pre-determined sections. If you think of your site like a book, the categories are like the Table of Contents and the tags are like the terms in the index.")));
    }
    s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &help));
    if taxonomy == "category" || taxonomy == "post_tag" {
        let mut help = if taxonomy == "category" {
            format!("<p>{}</p>", __(ctx, "When adding a new category on this screen, you&#8217;ll fill in the following fields:"))
        } else {
            format!("<p>{}</p>", __(ctx, "When adding a new tag on this screen, you&#8217;ll fill in the following fields:"))
        };
        help.push_str(&format!("<ul><li>{}</li>", __(ctx, "<strong>Name</strong> &mdash; The name is how it appears on your site.")));
        help.push_str(&format!("<li>{}</li>", __(ctx, "<strong>Slug</strong> &mdash; The &#8220;slug&#8221; is the URL-friendly version of the name. It is usually all lowercase and contains only letters, numbers, and hyphens.")));
        if taxonomy == "category" {
            help.push_str(&format!("<li>{}</li>", __(ctx, "<strong>Parent</strong> &mdash; Categories, unlike tags, can have a hierarchy. You might have a Jazz category, and under that have child categories for Bebop and Big Band. Totally optional. To create a subcategory, just choose another category from the Parent dropdown.")));
        }
        help.push_str(&format!(
            "<li>{}</li></ul><p>{}</p>",
            __(ctx, "<strong>Description</strong> &mdash; The description is not prominent by default; however, some themes may display it."),
            __(ctx, "You can change the display of this screen using the Screen Options tab to set how many items are displayed per screen and to display/hide columns in the table.")
        ));
        let title = if taxonomy == "category" { __(ctx, "Adding Categories") } else { __(ctx, "Adding Tags") };
        s.add_help_tab(ctx, HelpTab::new("adding-terms", &title, &help));
    }
    let mut help = format!("<p><strong>{}</strong></p>", __(ctx, "For more information:"));
    help.push_str(&format!(
        "<p>{}</p>",
        match taxonomy {
            "category" => __(ctx, "<a href=\"https://wordpress.org/documentation/article/posts-categories-screen/\">Documentation on Categories</a>"),
            "link_category" => __(ctx, "<a href=\"https://codex.wordpress.org/Links_Link_Categories_Screen\">Documentation on Link Categories</a>"),
            _ => __(ctx, "<a href=\"https://wordpress.org/documentation/article/posts-tags-screen/\">Documentation on Tags</a>"),
        }
    ));
    help.push_str(&format!("<p>{}</p>", __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")));
    s.set_help_sidebar(&help);
}

/// Run `f` and return what it echoed (`ob_start(); …; ob_get_clean()`).
fn capture(ctx: &Ctx, f: impl FnOnce()) -> String {
    let prev = ctx.take_output();
    f();
    let out = ctx.take_output();
    ctx.echo(&prev);
    out
}

/// `(array) $tag` for a `WP_Term` (property order, PHP string values).
fn term_array(t: &Term) -> Vec<(String, String)> {
    vec![
        ("term_id".into(), t.term_id.to_string()),
        ("name".into(), t.name.clone()),
        ("slug".into(), t.slug.clone()),
        ("term_group".into(), t.term_group.to_string()),
        ("term_taxonomy_id".into(), t.term_taxonomy_id.to_string()),
        ("taxonomy".into(), t.taxonomy.clone()),
        ("description".into(), t.description.clone()),
        ("parent".into(), t.parent.to_string()),
        ("count".into(), t.count.to_string()),
        ("filter".into(), t.filter.clone()),
    ]
}

/// `wp_ajax_add_tag()`.
pub fn wp_ajax_add_tag(ctx: &Ctx) -> RfResult<()> {
    use crate::ajax::{AjaxResponseItem, WpAjaxResponse};
    rf_auth::check_ajax_referer(ctx, "add-tag", Some("_wpnonce_add-tag"), true)?;
    let taxonomy = post(ctx, "taxonomy").filter(|t| rf_core::php::truthy(&json!(t))).unwrap_or_else(|| "post_tag".into());
    let tax = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy);
    if !tax.as_ref().is_some_and(|t| can(ctx, &tax_cap(t, "edit_terms"))) {
        return Err(rf_auth::die::wp_die(ctx, -1i64, "", rf_auth::die::DieArgs::default()));
    }
    let tax = tax.unwrap_or_default();
    let name = ctx.req.post.get("tag-name").cloned().unwrap_or(Value::Null);
    let ret = rf_models::terms::wp_insert_term_value(ctx, &name, &taxonomy, &post_array(ctx))?;
    let tag = match &ret {
        Ok((id, _)) => rf_models::terms::get_term(ctx, *id, &taxonomy)?,
        Err(_) => None,
    };
    let Some(mut tag) = tag else {
        let mut message = __(ctx, "An error has occurred. Please reload the page and try again.");
        let mut code = "error".to_string();
        if let Err(e) = &ret
            && let Some(c) = e.get_error_codes().first() {
                let m = e.get_error_message_for(c);
                if !m.is_empty() {
                    message = m.to_string();
                }
                code = c.to_string();
            }
        let mut err = rf_core::WpError::default();
        err.add(&code, &message, None);
        let resp = WpAjaxResponse::new(ctx, AjaxResponseItem { what: "taxonomy".into(), data: Err(err), ..Default::default() });
        return Err(resp.send(ctx));
    };
    let screen = post(ctx, "screen").unwrap_or_default();
    let mut table = WpTermsListTable::new(ctx, Some(&screen))?;
    let mut level = 0i64;
    let mut no_parents = String::new();
    if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &taxonomy) {
        level = rf_models::terms::get_ancestors(ctx, tag.term_id, &taxonomy, "taxonomy")?.len() as i64;
        no_parents = capture(ctx, || {
            let _ = table.single_row(ctx, &mut tag, level);
        });
    }
    let parents = capture(ctx, || {
        let _ = table.single_row(ctx, &mut tag, 0);
    });
    let full = edit_tag_messages(ctx);
    let message = full
        .get(&tax.name)
        .and_then(|s| s.get(1))
        .or_else(|| full.get("_item").and_then(|s| s.get(1)))
        .map(to_php_string)
        .unwrap_or_default();
    let mut resp = WpAjaxResponse::new(
        ctx,
        AjaxResponseItem {
            what: "taxonomy".into(),
            data: Ok(message.clone()),
            supplemental: Some(vec![("parents".into(), parents), ("noparents".into(), no_parents), ("notice".into(), message)]),
            ..Default::default()
        },
    );
    resp.add(ctx, AjaxResponseItem { what: "term".into(), position: level.to_string(), supplemental: Some(term_array(&tag)), ..Default::default() });
    Err(resp.send(ctx))
}

/// The full `$messages` array of edit-tag-messages.php after `term_updated_messages`.
fn edit_tag_messages(ctx: &Ctx) -> Value {
    let set = |a: [&str; 6]| -> Value {
        let mut v = vec![json!("")];
        v.extend(a.iter().map(|s| json!(__(ctx, s))));
        Value::Array(v)
    };
    let messages = json!({
        "_item": set(["Item added.", "Item deleted.", "Item updated.", "Item not added.", "Item not updated.", "Items deleted."]),
        "category": set(["Category added.", "Category deleted.", "Category updated.", "Category not added.", "Category not updated.", "Categories deleted."]),
        "post_tag": set(["Tag added.", "Tag deleted.", "Tag updated.", "Tag not added.", "Tag not updated.", "Tags deleted."]),
    });
    apply_filters(ctx, "term_updated_messages", messages, &[])
}

/// `wp_ajax_inline_save_tax()`.
pub fn wp_ajax_inline_save_tax(ctx: &Ctx) -> RfResult<()> {
    use rf_auth::die::{DieArgs, wp_die};
    rf_auth::check_ajax_referer(ctx, "taxinlineeditnonce", Some("_inline_edit"), true)?;
    let taxonomy = sanitize_key(ctx, &post(ctx, "taxonomy").unwrap_or_default());
    if rf_models::taxonomies::get_taxonomy(ctx, &taxonomy).is_none() {
        return Err(wp_die(ctx, 0i64, "", DieArgs::default()));
    }
    let id = ctx.req.post.get("tax_ID").map(value_intval).unwrap_or(0);
    if id == 0 {
        return Err(wp_die(ctx, -1i64, "", DieArgs::default()));
    }
    if !can_id(ctx, "edit_term", id.max(0) as u64) {
        return Err(wp_die(ctx, -1i64, "", DieArgs::default()));
    }
    let mut table = WpTermsListTable::new(ctx, Some(&format!("edit-{taxonomy}")))?;
    let old = rf_models::terms::get_term(ctx, id.max(0) as u64, &taxonomy)?;
    let mut args = post_array(ctx);
    if let Value::Object(m) = &mut args {
        m.insert("description".into(), json!(old.as_ref().map(|t| t.description.clone()).unwrap_or_default()));
    }
    let mut tag = match rf_models::terms::wp_update_term(ctx, id.max(0) as u64, &taxonomy, &args)? {
        Ok((tid, _)) => match rf_models::terms::get_term(ctx, tid, &taxonomy)? {
            Some(t) => t,
            None => return Err(wp_die(ctx, __(ctx, "Item not updated.").as_str(), "", DieArgs::default())),
        },
        Err(e) => {
            let m = e.get_error_codes().first().map(|c| e.get_error_message_for(c)).unwrap_or_default();
            let m = if m.is_empty() { __(ctx, "Item not updated.") } else { m.to_string() };
            return Err(wp_die(ctx, m.as_str(), "", DieArgs::default()));
        }
    };
    let mut level = 0;
    let mut parent = tag.parent;
    while parent > 0 {
        parent = rf_models::terms::get_term(ctx, parent, &taxonomy)?.map(|t| t.parent).unwrap_or(0);
        level += 1;
    }
    table.single_row(ctx, &mut tag, level)?;
    Err(wp_die(ctx, "", "", DieArgs::default()))
}

/// `wp-admin/term.php` + `wp-admin/edit-tag-form.php`.
pub fn term_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let taxnow = crate::state::taxnow(ctx);
    let screen_pt = get_current_screen(ctx).map(|s| s.borrow().post_type.clone()).unwrap_or_default();
    if !req_nonempty(ctx, "tag_ID") {
        let mut sendback = admin_url(ctx, "edit-tags.php");
        if !taxnow.is_empty() {
            sendback = add_query_arg(&[("taxonomy", Some(&taxnow))], &sendback);
        }
        if screen_pt != "post" {
            sendback = add_query_arg(&[("post_type", Some(&screen_pt))], &sendback);
        }
        return Err(redirect_exit(ctx, &rf_formatting::escape::esc_url_raw(ctx, &sendback, None)));
    }
    let tag_id = req_int(ctx, "tag_ID").unsigned_abs();
    let Some(mut tag) = rf_models::terms::get_term(ctx, tag_id, &taxnow)? else {
        return Err(die(ctx, &__(ctx, "You attempted to edit an item that does not exist. Perhaps it was deleted?")));
    };
    let tax_name = tag.taxonomy.clone();
    rf_models::terms::sanitize_term(ctx, &mut tag, &tax_name, "edit");
    let tax = rf_models::taxonomies::get_taxonomy(ctx, &tax_name).unwrap_or_default();
    let taxonomy = tax.name.clone();
    crate::state::set_title(ctx, &label(&tax, "edit_item"));
    if !rf_models::taxonomies::get_taxonomies(ctx, &json!({"show_ui": true}), "and").contains(&taxonomy) || !can_id(ctx, "edit_term", tag.term_id) {
        return Err(die_perm(ctx, &__(ctx, "Sorry, you are not allowed to edit this item.")));
    }
    let post_type = if screen_pt.is_empty() { tax.object_type.first().cloned().unwrap_or_default() } else { screen_pt };
    if post_type != "post" {
        crate::state::set_parent_file(ctx, &if post_type == "attachment" { "upload.php".to_string() } else { format!("edit.php?post_type={post_type}") });
        crate::state::set_submenu_file(ctx, &format!("edit-tags.php?taxonomy={taxonomy}&amp;post_type={post_type}"));
    } else if taxonomy == "link_category" {
        crate::state::set_parent_file(ctx, "link-manager.php");
        crate::state::set_submenu_file(ctx, "edit-tags.php?taxonomy=link_category");
    } else {
        crate::state::set_parent_file(ctx, "edit.php");
        crate::state::set_submenu_file(ctx, &format!("edit-tags.php?taxonomy={taxonomy}"));
    }
    if let Some(screen) = get_current_screen(ctx) {
        let (a, b) = (label(&tax, "items_list_navigation"), label(&tax, "items_list"));
        screen.borrow_mut().set_screen_reader_content(ctx, &[("heading_pagination", &a), ("heading_list", &b)]);
    }
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "admin-tags");
    // `global $tag` (read by the Toolbar's `wp_admin_bar_edit_menu()`).
    ctx.st::<crate::admin_bar::EditMenuGlobals>().borrow_mut().tag = Some((tag.term_id, taxonomy.clone()));
    admin_header(ctx)?;
    edit_tag_form(ctx, &mut tag, &tax, tag_id)?;
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `wp-admin/edit-tag-form.php`.
fn edit_tag_form(ctx: &Ctx, tag: &mut Term, tax: &Taxonomy, tag_id: u64) -> RfResult<()> {
    let taxonomy = tax.name.clone();
    let tv = term_value(tag);
    match taxonomy.as_str() {
        "category" => do_action(ctx, "edit_category_form_pre", std::slice::from_ref(&tv)),
        "link_category" => do_action(ctx, "edit_link_category_form_pre", std::slice::from_ref(&tv)),
        _ => do_action(ctx, "edit_tag_form_pre", std::slice::from_ref(&tv)),
    }
    let wp_http_referer = if req_nonempty(ctx, "wp_http_referer") {
        rf_formatting::escape::esc_url_raw(ctx, &req(ctx, "wp_http_referer").unwrap_or_default(), None)
    } else {
        String::new()
    };
    let wp_http_referer = remove_query_arg(&["action", "message", "tag_ID"], &wp_http_referer);
    let message = edit_tag_message(ctx, &taxonomy);
    do_action(ctx, &format!("{taxonomy}_pre_edit_form"), &[tv.clone(), json!(taxonomy)]);
    e(ctx, "\n<div class=\"wrap\">\n<h1>");
    e(ctx, &label(tax, "edit_item"));
    e(ctx, "</h1>\n\n");
    let class = if req_isset(ctx, "error") { "error" } else { "success" };
    if let Some(m) = message.filter(|m| !m.is_empty()) {
        let mut m = format!("<p><strong>{m}</strong></p>");
        if !wp_http_referer.is_empty() {
            let back = rf_auth::redirect::wp_validate_redirect(
                ctx,
                &rf_formatting::escape::esc_url_raw(ctx, &wp_http_referer, None),
                &admin_url(ctx, &format!("term.php?taxonomy={taxonomy}")),
            );
            m.push_str(&format!("<p><a href=\"{}\">{}</a></p>", esc_url(ctx, &back), esc_html(ctx, &label(tax, "back_to_items"))));
        }
        wp_admin_notice(ctx, &m, &NoticeArgs { kind: class.into(), id: "message".into(), paragraph_wrap: false, ..Default::default() });
    }
    e(ctx, "\n<div id=\"ajax-response\"></div>\n\n<form name=\"edittag\" id=\"edittag\" method=\"post\" action=\"edit-tags.php\" class=\"validate\"\n");
    do_action(ctx, &format!("{taxonomy}_term_edit_form_tag"), &[]);
    e(ctx, ">\n<input type=\"hidden\" name=\"action\" value=\"editedtag\" />\n<input type=\"hidden\" name=\"tag_ID\" value=\"");
    e(ctx, &esc_attr(ctx, &tag_id.to_string()));
    e(ctx, "\" />\n<input type=\"hidden\" name=\"taxonomy\" value=\"");
    e(ctx, &esc_attr(ctx, &taxonomy));
    e(ctx, "\" />\n");
    e(ctx, &rf_auth::nonces::wp_original_referer_field(ctx, "previous"));
    e(ctx, &crate::util::wp_nonce_field(ctx, &format!("update-tag_{tag_id}"), "_wpnonce", true));
    do_action(ctx, &format!("{taxonomy}_term_edit_form_top"), &[tv.clone(), json!(taxonomy)]);
    e(ctx, "\t<table class=\"form-table\" role=\"presentation\">\n\t\t<tr class=\"form-field form-required term-name-wrap\">\n\t\t\t<th scope=\"row\"><label for=\"name\">");
    e(ctx, &_x(ctx, "Name", "term name"));
    e(ctx, "</label></th>\n\t\t\t<td><input name=\"name\" id=\"name\" type=\"text\" value=\"");
    e(ctx, &esc_attr(ctx, &tag.name));
    e(ctx, "\" size=\"40\" aria-required=\"true\" aria-describedby=\"name-description\" />\n\t\t\t<p class=\"description\" id=\"name-description\">");
    e(ctx, &label(tax, "name_field_description"));
    e(ctx, "</p></td>\n\t\t</tr>\n\t\t<tr class=\"form-field term-slug-wrap\">\n\t\t\t<th scope=\"row\"><label for=\"slug\">");
    e(ctx, &__(ctx, "Slug"));
    e(ctx, "</label></th>\n\t\t\t");
    let slug = apply_filters_str(ctx, "editable_slug", tag.slug.clone(), std::slice::from_ref(&tv));
    e(ctx, "\t\t\t<td><input name=\"slug\" id=\"slug\" type=\"text\" value=\"");
    e(ctx, &esc_attr(ctx, &slug));
    e(ctx, "\" size=\"40\" aria-describedby=\"slug-description\" />\n\t\t\t<p class=\"description\" id=\"slug-description\">");
    e(ctx, &label(tax, "slug_field_description"));
    e(ctx, "</p></td>\n\t\t</tr>\n");
    if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &taxonomy) {
        e(ctx, "\t\t<tr class=\"form-field term-parent-wrap\">\n\t\t\t<th scope=\"row\"><label for=\"parent\">");
        e(ctx, &esc_html(ctx, &label(tax, "parent_item")));
        e(ctx, "</label></th>\n\t\t\t<td>\n\t\t\t\t");
        let args = json!({
            "hide_empty": 0,
            "hide_if_empty": false,
            "taxonomy": taxonomy,
            "name": "parent",
            "orderby": "name",
            "selected": tag.parent,
            "exclude_tree": tag.term_id,
            "hierarchical": true,
            "show_option_none": __(ctx, "None"),
            "aria_describedby": "parent-description",
        });
        let args = apply_filters(ctx, "taxonomy_parent_dropdown_args", args, &[json!(taxonomy), json!("edit")]);
        crate::dropdowns::wp_dropdown_categories(ctx, &args);
        e(ctx, "\t\t\t\t");
        e(ctx, "\t\t\t\t\t<p class=\"description\" id=\"parent-description\">");
        if taxonomy == "category" {
            e(ctx, &__(ctx, "Categories, unlike tags, can have a hierarchy. You might have a Jazz category, and under that have children categories for Bebop and Big Band. Totally optional."));
        } else {
            e(ctx, &label(tax, "parent_field_description"));
        }
        e(ctx, "</p>\n\t\t\t\t");
        e(ctx, "\t\t\t</td>\n\t\t</tr>\n");
    }
    e(ctx, "\t\t<tr class=\"form-field term-description-wrap\">\n\t\t\t<th scope=\"row\"><label for=\"description\">");
    e(ctx, &__(ctx, "Description"));
    e(ctx, "</label></th>\n\t\t\t<td><textarea name=\"description\" id=\"description\" rows=\"5\" cols=\"50\" class=\"large-text\" aria-describedby=\"description-description\">");
    e(ctx, &tag.description);
    e(ctx, "</textarea>\n\t\t\t<p class=\"description\" id=\"description-description\">");
    e(ctx, &label(tax, "desc_field_description"));
    e(ctx, "</p></td>\n\t\t</tr>\n\t\t");
    match taxonomy.as_str() {
        "category" => do_action(ctx, "edit_category_form_fields", std::slice::from_ref(&tv)),
        "link_category" => do_action(ctx, "edit_link_category_form_fields", std::slice::from_ref(&tv)),
        _ => do_action(ctx, "edit_tag_form_fields", std::slice::from_ref(&tv)),
    }
    do_action(ctx, &format!("{taxonomy}_edit_form_fields"), &[tv.clone(), json!(taxonomy)]);
    e(ctx, "\t</table>\n");
    match taxonomy.as_str() {
        "category" => do_action(ctx, "edit_category_form", std::slice::from_ref(&tv)),
        "link_category" => do_action(ctx, "edit_link_category_form", std::slice::from_ref(&tv)),
        _ => do_action(ctx, "edit_tag_form", std::slice::from_ref(&tv)),
    }
    do_action(ctx, &format!("{taxonomy}_edit_form"), &[tv.clone(), json!(taxonomy)]);
    e(ctx, "\n<div class=\"edit-tag-actions\">\n\n\t");
    e(ctx, &get_submit_button(ctx, &__(ctx, "Update"), "primary", "", false, None));
    e(ctx, "\n\t");
    if can_id(ctx, "delete_term", tag.term_id) {
        e(ctx, "\t\t<span id=\"delete-link\">\n\t\t\t<a class=\"delete\" href=\"");
        let nonce_url = rf_auth::nonces::wp_nonce_url(
            ctx,
            &format!("edit-tags.php?action=delete&taxonomy={taxonomy}&tag_ID={}", tag.term_id),
            &format!("delete-tag_{}", tag.term_id),
            "_wpnonce",
        );
        e(ctx, &esc_url(ctx, &admin_url(ctx, &nonce_url)));
        e(ctx, "\">");
        e(ctx, &__(ctx, "Delete"));
        e(ctx, "</a>\n\t\t</span>\n\t");
    }
    e(ctx, "\n</div>\n\n</form>\n</div>\n\n");
    if !wp_is_mobile(ctx) {
        e(ctx, "<script>\ntry{document.forms.edittag.name.focus();}catch(e){}\n</script>\n\t");
    }
    Ok(())
}
