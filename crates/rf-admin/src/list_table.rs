//! `WP_List_Table` (wp-admin/includes/class-wp-list-table.php).
//!
//! The PHP base class becomes the [`ListTable`] trait: implementors own their items and
//! provide the overridable hooks (`get_columns`, `get_sortable_columns`, `get_bulk_actions`,
//! `get_views`, `extra_tablenav`, `display_rows`, `no_items`, …); the shared state of the PHP
//! object (`_args`, `_pagination_args`, `screen`, `_actions`, `_column_headers`, `modes`)
//! lives in [`ListTableBase`]. Every default method is a 1:1 port of the PHP method of the
//! same name, markup included.

use crate::screen::{ScreenRef, convert_to_screen, get_column_headers, get_hidden_columns, render_screen_reader_content};
use crate::template::get_submit_button_attrs;
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::{add_query_arg, remove_query_arg};
use rf_core::{Ctx, Map, RfResult, Value, json};

/// One sortable column: `array( orderby, desc_first, abbr, orderby_text, initial_order )`.
#[derive(Debug, Clone, Default)]
pub struct SortSpec {
    pub orderby: String,
    /// `desc_first`: a bool or `'asc'`/`'desc'`.
    pub desc_first: Value,
    pub abbr: String,
    pub orderby_text: String,
    pub initial_order: String,
}

/// `$this->_column_headers`: `(columns, hidden, sortable, primary)`.
#[derive(Debug, Clone, Default)]
pub struct ColumnInfo {
    pub columns: IndexMap<String, String>,
    pub hidden: Vec<String>,
    pub sortable: IndexMap<String, SortSpec>,
    pub primary: String,
}

/// The state of a `WP_List_Table` object.
pub struct ListTableBase {
    /// `_args['plural']` (sanitized).
    pub plural: String,
    /// `_args['singular']` (sanitized).
    pub singular: String,
    /// `_args['ajax']`.
    pub ajax: bool,
    /// `$this->screen`.
    pub screen: ScreenRef,
    /// `$this->_pagination_args`.
    pub pagination_args: Map<String, Value>,
    /// `$this->_actions` (`None` until `bulk_actions()` ran once).
    pub actions: Option<Value>,
    /// `$this->_column_headers`.
    pub column_headers: Option<ColumnInfo>,
    /// `$this->modes`.
    pub modes: IndexMap<String, String>,
    /// `$this->_pagination`.
    pub pagination_html: String,
}

impl ListTableBase {
    /// `WP_List_Table::__construct( $args )`. `columns` is what the subclass' `get_columns()`
    /// returns: it is hooked on `manage_{$screen->id}_columns` at priority 0 like PHP does.
    pub fn new(ctx: &Ctx, plural: &str, singular: &str, ajax: bool, screen: Option<&str>, columns: IndexMap<String, String>) -> Self {
        let screen = match screen {
            Some(s) => convert_to_screen(ctx, s),
            None => crate::screen::get_current_screen(ctx).unwrap_or_else(|| convert_to_screen(ctx, "")),
        };
        let (id, base) = {
            let s = screen.borrow();
            (s.id.clone(), s.base.clone())
        };
        let cols = Value::Object(columns.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        rf_core::hooks::add_filter(ctx, &format!("manage_{id}_columns"), "WP_List_Table::get_columns", 0, move |_, _, _| cols.clone());
        let plural = if plural.is_empty() { base } else { plural.to_string() };
        let mut modes = IndexMap::new();
        modes.insert("list".into(), __(ctx, "Compact view"));
        modes.insert("excerpt".into(), __(ctx, "Extended view"));
        ListTableBase {
            plural: sanitize_key(ctx, &plural),
            singular: sanitize_key(ctx, singular),
            ajax,
            screen,
            pagination_args: Map::new(),
            actions: None,
            column_headers: None,
            modes,
            pagination_html: String::new(),
        }
    }

    /// `$this->screen->id`.
    pub fn screen_id(&self) -> String {
        self.screen.borrow().id.clone()
    }
}

#[derive(Default)]
struct CbCounter(u32);

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// `set_url_scheme( 'http://' . $_SERVER['HTTP_HOST'] . $_SERVER['REQUEST_URI'] )`.
pub fn current_url(ctx: &Ctx) -> String {
    let host = ctx.req.header("host").map(str::to_string).unwrap_or_else(|| ctx.req.host.clone());
    rf_core::links::set_url_scheme(ctx, &format!("http://{host}{}", crate::state::request_uri(ctx)), None)
}

/// `_admin_search_query()` (returned instead of echoed).
pub fn _admin_search_query(ctx: &Ctx) -> String {
    req(ctx, "s").map(|s| esc_attr(ctx, &s)).unwrap_or_default()
}

/// `WP_List_Table::row_actions( $actions, $always_visible )`.
pub fn row_actions(ctx: &Ctx, actions: &IndexMap<String, String>, always_visible: bool) -> String {
    let count = actions.len();
    if count == 0 {
        return String::new();
    }
    let always = always_visible || crate::usersettings::get_user_setting(ctx, "posts_list_mode", "list") == "excerpt";
    let mut out = format!("<div class=\"{}\">", if always { "row-actions visible" } else { "row-actions" });
    for (i, (action, link)) in actions.iter().enumerate() {
        let sep = if i + 1 < count { " | " } else { "" };
        out.push_str(&format!("<span class='{action}'>{link}{sep}</span>"));
    }
    out.push_str("</div>");
    out.push_str(&format!(
        "<button type=\"button\" class=\"toggle-row\"><span class=\"screen-reader-text\">{}</span></button>",
        __(ctx, "Show more details")
    ));
    out
}

/// `WP_List_Table::get_views_links( $link_data )`: `(view, url, label, current)`.
pub fn get_views_links(ctx: &Ctx, links: &[(String, String, String, bool)]) -> IndexMap<String, String> {
    let mut out = IndexMap::new();
    for (view, url, label, current) in links {
        if url.trim().is_empty() || label.trim().is_empty() {
            continue;
        }
        out.insert(
            view.clone(),
            format!("<a href=\"{}\"{}>{label}</a>", esc_url(ctx, url), if *current { " class=\"current\" aria-current=\"page\"" } else { "" }),
        );
    }
    out
}

/// What a row cell renders (`single_row_columns()` dispatch).
pub enum Cell {
    /// `column_cb()` output, wrapped in `<td class="check-column">`.
    Cb(String),
    /// A `_column_{name}()` method: the complete cell markup.
    Raw(String),
    /// `column_{name}()` / `column_default()` output and the primary-column aria label.
    Content(String),
}

/// The overridable part of `WP_List_Table`.
pub trait ListTable {
    /// The shared state.
    fn base(&self) -> &ListTableBase;
    /// The shared state, mutable.
    fn base_mut(&mut self) -> &mut ListTableBase;

    /// `get_columns()`.
    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String>;
    /// `has_items()`.
    fn has_items(&self) -> bool;
    /// `display_rows()`.
    fn display_rows(&mut self, ctx: &Ctx);

    /// `get_sortable_columns()` as the PHP array value (`col => orderby | array(...)`).
    fn get_sortable_columns(&self, _ctx: &Ctx) -> Value {
        json!({})
    }
    /// `get_bulk_actions()` (`key => label` or `group => array( key => label )`).
    fn get_bulk_actions(&self, _ctx: &Ctx) -> Value {
        json!({})
    }
    /// `get_views()`.
    fn get_views(&self, _ctx: &Ctx) -> IndexMap<String, String> {
        IndexMap::new()
    }
    /// `no_items()`.
    fn no_items(&self, ctx: &Ctx) {
        e(ctx, &__(ctx, "No items found."));
    }
    /// `extra_tablenav( $which )`.
    fn extra_tablenav(&mut self, _ctx: &Ctx, _which: &str) {}
    /// `get_default_primary_column_name()`.
    fn get_default_primary_column_name(&self, ctx: &Ctx) -> String {
        base_default_primary_column_name(&self.get_columns(ctx))
    }
    /// `get_table_classes()`.
    fn get_table_classes(&self, ctx: &Ctx) -> Vec<String> {
        let mode = crate::usersettings::get_user_setting(ctx, "posts_list_mode", "list");
        vec!["widefat".into(), "fixed".into(), "striped".into(), esc_attr(ctx, &format!("table-view-{mode}")), self.base().plural.clone()]
    }
    /// `current_action()`.
    fn current_action(&self, ctx: &Ctx) -> Option<String> {
        base_current_action(ctx)
    }

    // ---------------------------------------------------------------------------------
    // Non-overridden methods.
    // ---------------------------------------------------------------------------------

    /// `set_pagination_args( $args )` — `Err(Halt)` for the out-of-range redirect.
    fn set_pagination_args(&mut self, ctx: &Ctx, total_items: i64, per_page: i64, total_pages: Option<i64>) -> RfResult<()> {
        let mut total_pages = total_pages.unwrap_or(0);
        if total_pages == 0 && per_page > 0 {
            total_pages = (total_items as f64 / per_page as f64).ceil() as i64;
        }
        if !rf_auth::request::wp_doing_ajax(ctx) && total_pages > 0 && self.get_pagenum(ctx) > total_pages {
            let url = add_query_arg(&[("paged", Some(&total_pages.to_string()))], &ctx.request_uri());
            return Err(crate::bootstrap::redirect_exit(ctx, &url));
        }
        let b = self.base_mut();
        b.pagination_args.insert("total_items".into(), json!(total_items));
        b.pagination_args.insert("total_pages".into(), json!(total_pages));
        b.pagination_args.insert("per_page".into(), json!(per_page));
        Ok(())
    }

    /// `get_pagination_arg( $key )`.
    fn get_pagination_arg(&self, ctx: &Ctx, key: &str) -> i64 {
        if key == "page" {
            return self.get_pagenum(ctx);
        }
        self.base().pagination_args.get(key).map(value_intval).unwrap_or(0)
    }

    /// `get_pagenum()`.
    fn get_pagenum(&self, ctx: &Ctx) -> i64 {
        let mut n = ctx.req.param_value("paged").map(|v| value_intval(v).abs()).unwrap_or(0);
        if let Some(tp) = self.base().pagination_args.get("total_pages")
            && n > value_intval(tp)
        {
            n = value_intval(tp);
        }
        n.max(1)
    }

    /// `get_items_per_page( $option, $default )`.
    fn get_items_per_page(&self, ctx: &Ctx, option: &str, default: i64) -> i64 {
        let v = value_intval(&rf_models::users::get_user_option(ctx, option, 0));
        let per_page = if v < 1 { default } else { v };
        value_intval(&apply_filters(ctx, option, json!(per_page), &[]))
    }

    /// `search_box( $text, $input_id )`.
    fn search_box(&self, ctx: &Ctx, text: &str, input_id: &str) {
        if !req_nonempty(ctx, "s") && !self.has_items() {
            return;
        }
        let input_id = format!("{input_id}-search-input");
        if req_nonempty(ctx, "orderby") {
            match ctx.req.param_value("orderby") {
                Some(Value::Object(m)) => {
                    for (k, v) in m {
                        e(ctx, &format!("<input type=\"hidden\" name=\"orderby[{}]\" value=\"{}\" />", esc_attr(ctx, k), esc_attr(ctx, &to_php_string(v))));
                    }
                }
                Some(Value::Array(a)) => {
                    for (k, v) in a.iter().enumerate() {
                        e(ctx, &format!("<input type=\"hidden\" name=\"orderby[{k}]\" value=\"{}\" />", esc_attr(ctx, &to_php_string(v))));
                    }
                }
                Some(v) => e(ctx, &format!("<input type=\"hidden\" name=\"orderby\" value=\"{}\" />", esc_attr(ctx, &to_php_string(v)))),
                None => {}
            }
        }
        for k in ["order", "post_mime_type", "detached"] {
            if req_nonempty(ctx, k) {
                e(ctx, &format!("<input type=\"hidden\" name=\"{k}\" value=\"{}\" />", esc_attr(ctx, &req(ctx, k).unwrap_or_default())));
            }
        }
        let id = esc_attr(ctx, &input_id);
        e(ctx, &format!(
            "<p class=\"search-box\">\n\t<label class=\"screen-reader-text\" for=\"{id}\">{text}:</label>\n\t<input type=\"search\" id=\"{id}\" name=\"s\" value=\"{}\" />\n\t\t",
            _admin_search_query(ctx)
        ));
        e(ctx, &get_submit_button_attrs(ctx, text, "compact", "", false, &[("id", "search-submit")]));
        e(ctx, "</p>\n\t\t");
    }

    /// `views()`.
    fn views(&self, ctx: &Ctx) {
        let views = self.get_views(ctx);
        let id = self.base().screen_id();
        let v = Value::Object(views.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        let views = crate::screen::value_to_str_map(&apply_filters(ctx, &format!("views_{id}"), v, &[]));
        if views.is_empty() {
            return;
        }
        render_screen_reader_content(ctx, &self.base().screen, "heading_views", "h2");
        e(ctx, "<ul class='subsubsub'>\n");
        let items: Vec<String> = views.iter().map(|(class, view)| format!("\t<li class='{class}'>{view}")).collect();
        e(ctx, &format!("{}</li>\n", items.join(" |</li>\n")));
        e(ctx, "</ul>");
    }

    /// `bulk_actions( $which )`.
    fn bulk_actions(&mut self, ctx: &Ctx, which: &str) {
        let two = if self.base().actions.is_none() {
            let id = self.base().screen_id();
            let a = apply_filters(ctx, &format!("bulk_actions-{id}"), self.get_bulk_actions(ctx), &[]);
            self.base_mut().actions = Some(a);
            ""
        } else {
            "2"
        };
        let actions = self.base().actions.clone().unwrap_or(Value::Null);
        if !truthy(&actions) {
            return;
        }
        let w = esc_attr(ctx, which);
        e(ctx, &format!("<label for=\"bulk-action-selector-{w}\" class=\"screen-reader-text\">{}</label>", __(ctx, "Select bulk action")));
        e(ctx, &format!("<select name=\"action{two}\" id=\"bulk-action-selector-{w}\">\n"));
        e(ctx, &format!("<option value=\"-1\">{}</option>\n", __(ctx, "Bulk actions")));
        if let Value::Object(m) = &actions {
            for (key, value) in m {
                match value {
                    Value::Object(group) => {
                        e(ctx, &format!("\t<optgroup label=\"{}\">\n", esc_attr(ctx, key)));
                        for (name, title) in group {
                            let class = if name == "edit" { " class=\"hide-if-no-js\"" } else { "" };
                            e(ctx, &format!("\t\t<option value=\"{}\"{class}>{}</option>\n", esc_attr(ctx, name), to_php_string(title)));
                        }
                        e(ctx, "\t</optgroup>\n");
                    }
                    v => {
                        let class = if key == "edit" { " class=\"hide-if-no-js\"" } else { "" };
                        e(ctx, &format!("\t<option value=\"{}\"{class}>{}</option>\n", esc_attr(ctx, key), to_php_string(v)));
                    }
                }
            }
        }
        e(ctx, "</select>\n");
        e(ctx, &get_submit_button_attrs(ctx, &__(ctx, "Apply"), "action compact", "bulk_action", false, &[("id", &format!("doaction{two}"))]));
        e(ctx, "\n");
    }

    /// `pagination( $which )`.
    fn pagination(&mut self, ctx: &Ctx, which: &str) {
        let total_items = self.base().pagination_args.get("total_items").map(value_intval).unwrap_or(0);
        if total_items == 0 {
            e(ctx, &format!("<div class=\"tablenav-pages no-pages\"><span class=\"displaying-num\">{}</span></div>", __(ctx, "0 items")));
            return;
        }
        let total_pages = self.base().pagination_args.get("total_pages").map(value_intval).unwrap_or(0);
        let infinite = self.base().pagination_args.get("infinite_scroll").is_some_and(truthy);
        if which == "top" && total_pages > 1 {
            render_screen_reader_content(ctx, &self.base().screen, "heading_pagination", "h2");
        }
        let mut output = format!(
            "<span class=\"displaying-num\">{}</span>",
            sprintf(&_n(ctx, "%s item", "%s items", total_items), &[&number_format_i18n(ctx, total_items)])
        );
        let current = self.get_pagenum(ctx);
        let removable = wp_removable_query_args(ctx);
        let removable: Vec<&str> = removable.iter().map(String::as_str).collect();
        let current_url = remove_query_arg(&removable, &current_url(ctx));
        let mut links: Vec<String> = Vec::new();
        let mut before = "<span class=\"paging-input\">".to_string();
        let after = "</span></span>";
        let (disable_first, disable_prev) = (current == 1, current == 1);
        let (disable_last, disable_next) = (total_pages == current, total_pages == current);
        let nav = |class: &str, url: String, label: String, sym: &str| {
            format!(
                "<a class='{class} button' href='{}'><span class='screen-reader-text'>{label}</span><span aria-hidden='true'>{sym}</span></a>",
                esc_url(ctx, &url)
            )
        };
        let disabled = |sym: &str| format!("<span class=\"tablenav-pages-navspan button disabled\" aria-hidden=\"true\">{sym}</span>");
        links.push(if disable_first { disabled("&laquo;") } else { nav("first-page", remove_query_arg(&["paged"], &current_url), __(ctx, "First page"), "&laquo;") });
        links.push(if disable_prev {
            disabled("&lsaquo;")
        } else {
            nav("prev-page", add_query_arg(&[("paged", Some(&(current - 1).max(1).to_string()))], &current_url), __(ctx, "Previous page"), "&lsaquo;")
        });
        let html_current = if which == "bottom" {
            before = format!(
                "<span class=\"screen-reader-text\">{}</span><span id=\"table-paging\" class=\"paging-input\"><span class=\"tablenav-paging-text\">",
                __(ctx, "Current Page")
            );
            current.to_string()
        } else {
            format!(
                "<label for=\"current-page-selector\" class=\"screen-reader-text\">{}</label><input class='current-page' id='current-page-selector' type='text'\n\t\t\t\t\tname='paged' value='{current}' size='{}' aria-describedby='table-paging' /><span class='tablenav-paging-text'>",
                __(ctx, "Current Page"),
                total_pages.to_string().len()
            )
        };
        let html_total = format!("<span class='total-pages'>{}</span>", number_format_i18n(ctx, total_pages));
        links.push(format!("{before}{}{after}", sprintf(&_x(ctx, "%1$s of %2$s", "paging"), &[&html_current, &html_total])));
        links.push(if disable_next {
            disabled("&rsaquo;")
        } else {
            nav("next-page", add_query_arg(&[("paged", Some(&(current + 1).min(total_pages).to_string()))], &current_url), __(ctx, "Next page"), "&rsaquo;")
        });
        links.push(if disable_last {
            disabled("&raquo;")
        } else {
            nav("last-page", add_query_arg(&[("paged", Some(&total_pages.to_string()))], &current_url), __(ctx, "Last page"), "&raquo;")
        });
        let class = if infinite { "pagination-links hide-if-js" } else { "pagination-links" };
        output.push_str(&format!("\n<span class='{class}'>{}</span>", links.join("\n")));
        let page_class = if total_pages != 0 {
            if total_pages < 2 { " one-page" } else { "" }
        } else {
            " no-pages"
        };
        let html = format!("<div class='tablenav-pages{page_class}'>{output}</div>");
        e(ctx, &html);
        self.base_mut().pagination_html = html;
    }

    /// `get_primary_column_name()`.
    fn get_primary_column_name(&self, ctx: &Ctx) -> String {
        let id = self.base().screen_id();
        let columns = get_column_headers(ctx, &id);
        let mut default = self.get_default_primary_column_name(ctx);
        if !columns.contains_key(&default) {
            default = base_default_primary_column_name(&self.get_columns(ctx));
        }
        let column = to_php_string(&apply_filters(ctx, "list_table_primary_column", json!(default), &[json!(id)]));
        if column.is_empty() || !columns.contains_key(&column) { default } else { column }
    }

    /// `get_primary_column()`.
    fn get_primary_column(&self, ctx: &Ctx) -> String {
        self.get_primary_column_name(ctx)
    }

    /// `get_column_info()`.
    fn get_column_info(&mut self, ctx: &Ctx) -> ColumnInfo {
        if let Some(c) = &self.base().column_headers {
            return c.clone();
        }
        let id = self.base().screen_id();
        let columns = get_column_headers(ctx, &id);
        let hidden = get_hidden_columns(ctx, &self.base().screen);
        let sortable_v = apply_filters(ctx, &format!("manage_{id}_sortable_columns"), self.get_sortable_columns(ctx), &[]);
        let mut sortable = IndexMap::new();
        if let Value::Object(m) = sortable_v {
            for (col, data) in m {
                if !truthy(&data) {
                    continue;
                }
                let list: Vec<Value> = match data {
                    Value::Array(a) => a,
                    other => vec![other],
                };
                let g = |i: usize| list.get(i).cloned().unwrap_or(Value::Bool(false));
                sortable.insert(
                    col,
                    SortSpec {
                        orderby: to_php_string(&g(0)),
                        desc_first: g(1),
                        abbr: list.get(2).map(to_php_string).unwrap_or_default(),
                        orderby_text: list.get(3).map(to_php_string).unwrap_or_default(),
                        initial_order: list.get(4).map(to_php_string).unwrap_or_default(),
                    },
                );
            }
        }
        let primary = self.get_primary_column_name(ctx);
        let info = ColumnInfo { columns, hidden, sortable, primary };
        self.base_mut().column_headers = Some(info.clone());
        info
    }

    /// `get_column_count()`.
    fn get_column_count(&mut self, ctx: &Ctx) -> usize {
        let info = self.get_column_info(ctx);
        let hidden = info.columns.keys().filter(|k| info.hidden.iter().any(|h| h == *k && !h.is_empty() && h != "0")).count();
        info.columns.len() - hidden
    }

    /// `print_column_headers( $with_id )`.
    fn print_column_headers(&mut self, ctx: &Ctx, with_id: bool) {
        let info = self.get_column_info(ctx);
        let mut columns = info.columns.clone();
        let current_url = remove_query_arg(&["paged"], &current_url(ctx));
        let mut current_orderby = get(ctx, "orderby").unwrap_or_default();
        let mut current_order = if get(ctx, "order").as_deref() == Some("desc") { "desc".to_string() } else { "asc".to_string() };
        if columns.get("cb").is_some_and(|c| !c.is_empty()) {
            let n = {
                let st = ctx.st::<CbCounter>();
                let mut c = st.borrow_mut();
                if c.0 == 0 {
                    c.0 = 1;
                }
                let n = c.0;
                c.0 += 1;
                n
            };
            columns.insert(
                "cb".into(),
                format!(
                    "<input id=\"cb-select-all-{n}\" type=\"checkbox\" />\n\t\t\t<label for=\"cb-select-all-{n}\"><span class=\"screen-reader-text\">{}</span></label>",
                    __(ctx, "Select All")
                ),
            );
        }
        for (key, display) in &columns {
            let mut class = vec!["manage-column".to_string(), format!("column-{key}")];
            let mut aria_sort = String::new();
            let mut abbr_attr = String::new();
            let mut order_text = String::new();
            let mut display = display.clone();
            if info.hidden.contains(key) {
                class.push("hidden".into());
            }
            if key == "cb" {
                class.push("check-column".into());
            } else if ["posts", "comments", "links"].contains(&key.as_str()) {
                class.push("num".into());
            }
            if *key == info.primary {
                class.push("column-primary".into());
            }
            if let Some(s) = info.sortable.get(key) {
                if current_orderby.is_empty() && !s.initial_order.is_empty() {
                    current_orderby = s.orderby.clone();
                    current_order = s.initial_order.clone();
                }
                let order;
                if current_orderby == s.orderby {
                    if current_order == "asc" {
                        order = "desc".to_string();
                        aria_sort = " aria-sort=\"ascending\"".into();
                    } else {
                        order = "asc".to_string();
                        aria_sort = " aria-sort=\"descending\"".into();
                    }
                    class.push("sorted".into());
                    class.push(current_order.clone());
                } else {
                    let df = match &s.desc_first {
                        Value::Bool(true) => "1".to_string(),
                        Value::Bool(false) | Value::Null => String::new(),
                        v => to_php_string(v).to_lowercase(),
                    };
                    order = if df == "desc" || df == "asc" {
                        df
                    } else if truthy(&s.desc_first) {
                        "desc".into()
                    } else {
                        "asc".into()
                    };
                    class.push("sortable".into());
                    class.push(if order == "desc" { "asc".into() } else { "desc".into() });
                    order_text = if order == "asc" { __(ctx, "Sort ascending.") } else { __(ctx, "Sort descending.") };
                }
                if !order_text.is_empty() {
                    order_text = format!(" <span class=\"screen-reader-text\">{order_text}</span>");
                }
                if !s.abbr.is_empty() {
                    abbr_attr = format!(" abbr=\"{}\"", esc_attr(ctx, &s.abbr));
                }
                let url = add_query_arg(&[("orderby", Some(&s.orderby)), ("order", Some(&order))], &current_url);
                display = format!(
                    "<a href=\"{}\"><span>{display}</span><span class=\"sorting-indicators\"><span class=\"sorting-indicator asc\" aria-hidden=\"true\"></span><span class=\"sorting-indicator desc\" aria-hidden=\"true\"></span></span>{order_text}</a>",
                    esc_url(ctx, &url)
                );
            }
            let tag = if key == "cb" { "td" } else { "th" };
            let scope = if tag == "th" { "scope=\"col\"" } else { "" };
            let id = if with_id { format!("id='{key}'") } else { String::new() };
            e(ctx, &format!("<{tag} {scope} {id} class='{}' {aria_sort} {abbr_attr}>{display}</{tag}>", class.join(" ")));
        }
    }

    /// `print_table_description()`.
    fn print_table_description(&mut self, ctx: &Ctx) {
        let info = self.get_column_info(ctx);
        if info.sortable.is_empty() {
            return;
        }
        let mut current_orderby = get(ctx, "orderby").unwrap_or_default();
        let mut current_order = if get(ctx, "order").as_deref() == Some("desc") { "desc".to_string() } else { "asc".to_string() };
        for key in info.columns.keys() {
            if let Some(s) = info.sortable.get(key) {
                if s.orderby_text.is_empty() {
                    return;
                }
                if current_orderby.is_empty() && !s.initial_order.is_empty() {
                    current_orderby = s.orderby.clone();
                    current_order = s.initial_order.clone();
                }
                if current_orderby == s.orderby {
                    let t = if current_order == "asc" { __(ctx, "Ascending.") } else { __(ctx, "Descending.") };
                    e(ctx, &format!("<caption class=\"screen-reader-text\">{} {t}</caption>", s.orderby_text));
                    return;
                }
            }
        }
    }

    /// `display()`.
    fn display(&mut self, ctx: &Ctx) {
        let singular = self.base().singular.clone();
        self.display_tablenav(ctx, "top");
        render_screen_reader_content(ctx, &self.base().screen, "heading_list", "h2");
        e(ctx, &format!("<table class=\"wp-list-table {}\">\n\t\t", self.get_table_classes(ctx).join(" ")));
        self.print_table_description(ctx);
        e(ctx, "\t<thead>\n\t<tr>\n\t\t");
        self.print_column_headers(ctx, true);
        e(ctx, "\t</tr>\n\t</thead>\n\n\t<tbody id=\"the-list\"\n\t\t");
        if !singular.is_empty() {
            e(ctx, &format!(" data-wp-lists='list:{singular}'"));
        }
        e(ctx, "\t\t>\n\t\t");
        self.display_rows_or_placeholder(ctx);
        e(ctx, "\t</tbody>\n\n\t<tfoot>\n\t<tr>\n\t\t");
        self.print_column_headers(ctx, false);
        e(ctx, "\t</tr>\n\t</tfoot>\n\n</table>\n\t\t");
        self.display_tablenav(ctx, "bottom");
    }

    /// `display_tablenav( $which )`.
    fn display_tablenav(&mut self, ctx: &Ctx, which: &str) {
        if which == "bottom" && !self.has_items() {
            return;
        }
        if which == "top" {
            e(ctx, &crate::util::wp_nonce_field(ctx, &format!("bulk-{}", self.base().plural), "_wpnonce", true));
        }
        e(ctx, &format!("\t<div class=\"tablenav {}\">\n\n\t\t", esc_attr(ctx, which)));
        let visibility = if self.has_items() { "" } else { " hidden" };
        e(ctx, &format!("\t\t<div class=\"alignleft actions bulkactions{visibility}\">\n\t\t\t"));
        self.bulk_actions(ctx, which);
        e(ctx, "\t\t</div>\n\t\t");
        self.extra_tablenav(ctx, which);
        self.pagination(ctx, which);
        e(ctx, "\n\t\t<br class=\"clear\" />\n\t</div>\n\t\t");
    }

    /// `display_rows_or_placeholder()`.
    fn display_rows_or_placeholder(&mut self, ctx: &Ctx) {
        if self.has_items() {
            self.display_rows(ctx);
        } else {
            let n = self.get_column_count(ctx);
            e(ctx, &format!("<tr class=\"no-items\"><td class=\"colspanchange\" colspan=\"{n}\">"));
            self.no_items(ctx);
            e(ctx, "</td></tr>");
        }
    }

    /// `single_row_columns( $item )` with the cell contents supplied by `cell`
    /// (`column_cb()`, `_column_{name}()`, `column_{name}()`/`column_default()`), the
    /// primary column's aria label and `handle_row_actions()` output.
    fn single_row_columns(
        &mut self,
        ctx: &Ctx,
        aria_label: &str,
        cell: &mut dyn FnMut(&str, &str, &str, &str) -> Cell,
        row_actions: &mut dyn FnMut(&str, &str) -> String,
    ) {
        let info = self.get_column_info(ctx);
        for (name, display) in &info.columns {
            let mut classes = format!("{name} column-{name}");
            if info.primary == *name {
                classes.push_str(" has-row-actions column-primary");
            }
            if info.hidden.contains(name) {
                classes.push_str(" hidden");
            }
            let data = format!("data-colname=\"{}\"", esc_attr(ctx, &wp_strip_all_tags(display)));
            let attributes = format!("class='{classes}' {data}");
            match cell(name, &classes, &data, &info.primary) {
                Cell::Cb(s) => {
                    e(ctx, "<td class=\"check-column\">");
                    e(ctx, &s);
                    e(ctx, "</td>");
                }
                Cell::Raw(s) => e(ctx, &s),
                Cell::Content(s) => {
                    let is_primary = info.primary == *name;
                    let tag = if is_primary { "th" } else { "td" };
                    let scope = if is_primary { " scope=\"row\"" } else { "" };
                    let aria = if is_primary && !aria_label.is_empty() { format!(" aria-label=\"{}\"", esc_attr(ctx, aria_label)) } else { String::new() };
                    e(ctx, &format!("<{tag} {attributes}{scope}{aria}>"));
                    e(ctx, &s);
                    e(ctx, &row_actions(name, &info.primary));
                    e(ctx, &format!("</{tag}>"));
                }
            }
        }
    }
}

/// `WP_List_Table::get_default_primary_column_name()` (the base implementation).
pub fn base_default_primary_column_name(columns: &IndexMap<String, String>) -> String {
    columns.keys().find(|k| *k != "cb").cloned().unwrap_or_default()
}

/// `WP_List_Table::current_action()` (the base implementation).
pub fn base_current_action(ctx: &Ctx) -> Option<String> {
    if req_nonempty(ctx, "filter_action") {
        return None;
    }
    match req(ctx, "action") {
        Some(a) if a != "-1" => Some(a),
        _ => None,
    }
}

/// `WP_List_Table::handle_row_actions()` (the base implementation).
pub fn base_handle_row_actions(ctx: &Ctx, column_name: &str, primary: &str) -> String {
    if column_name == primary {
        format!("<button type=\"button\" class=\"toggle-row\"><span class=\"screen-reader-text\">{}</span></button>", __(ctx, "Show more details"))
    } else {
        String::new()
    }
}
