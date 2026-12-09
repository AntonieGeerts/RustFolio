//! `WP_Posts_List_Table` (wp-admin/includes/class-wp-posts-list-table.php), plus the
//! `WP_List_Table::months_dropdown()` / `view_switcher()` helpers the content tables share.

use crate::post_helpers::{draft_or_post_title, get_inline_data, page_template_dropdown, post_states_html, wp_terms_checklist};
use crate::state::{get_var, mode, with_state};
use crate::util::*;
use indexmap::IndexMap;
use rf_admin::list_table::{Cell, ListTable, ListTableBase, row_actions};
use rf_core::hooks::{apply_filters, apply_filters_bool, apply_filters_str, do_action, has_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::add_query_arg;
use rf_core::{Ctx, RfResult, Value, json};
use rf_models::types::{Post, PostType};
use std::collections::HashMap;

/// `WP_Posts_List_Table`.
pub struct WpPostsListTable {
    pub base: ListTableBase,
    /// `$this->screen->post_type`.
    pub post_type: String,
    pub hierarchical_display: bool,
    pub comment_pending_count: HashMap<u64, i64>,
    pub user_posts_count: i64,
    pub sticky_posts_count: i64,
    pub is_trash: bool,
    pub current_level: i64,
    /// `have_posts()` of the main query after `prepare_items()`.
    pub has_items_cache: bool,
}

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// `get_post_type_object( $post_type )` (cloned).
pub fn pto(ctx: &Ctx, post_type: &str) -> Option<PostType> {
    rf_models::post_types::get_post_type_object(ctx, post_type).cloned()
}

/// `$post_type_object->labels->{$key}`.
pub fn label(p: &PostType, key: &str) -> String {
    p.labels.get(key).cloned().unwrap_or_default()
}

/// `$post_type_object->cap->{$key}`.
pub fn cap(p: &PostType, key: &str) -> String {
    p.cap.get(key).cloned().unwrap_or_else(|| key.to_string())
}

/// The `sticky_posts` option as ids.
pub fn sticky_ids(ctx: &Ctx) -> Vec<u64> {
    match opt_value(ctx, "sticky_posts") {
        Value::Array(a) => a.iter().map(rf_core::php::absint).collect(),
        Value::Object(m) => m.values().map(rf_core::php::absint).collect(),
        Value::Null | Value::Bool(false) => Vec::new(),
        Value::String(s) if s.is_empty() => Vec::new(),
        v => vec![rf_core::php::absint(&v)],
    }
}

/// `WP_List_Table::months_dropdown( $post_type )` (echoes).
pub fn months_dropdown(ctx: &Ctx, post_type: &str) -> RfResult<()> {
    if truthy(&apply_filters(ctx, "disable_months_dropdown", json!(false), &[json!(post_type)])) {
        return Ok(());
    }
    let months_v = apply_filters(ctx, "pre_months_dropdown_query", json!(false), &[json!(post_type)]);
    let mut months: Vec<(i64, i64)> = Vec::new();
    if let Value::Array(a) = &months_v {
        for m in a {
            months.push((value_intval(m.get("year").unwrap_or(&Value::Null)), value_intval(m.get("month").unwrap_or(&Value::Null))));
        }
    } else {
        let db = ctx.db();
        let status = get_var(ctx, "post_status").map(|v| to_php_string(&v));
        let mut extra_checks = "AND post_status != 'auto-draft'".to_string();
        let mut params: Vec<String> = vec![post_type.to_string()];
        if status.as_deref() != Some("trash") {
            extra_checks.push_str(" AND post_status != 'trash'");
        } else {
            extra_checks = " AND post_status = ?".into();
            params.push("trash".into());
        }
        let sql = format!(
            "SELECT DISTINCT YEAR( post_date ) AS year, MONTH( post_date ) AS month\n\t\t\t\t\tFROM {}posts\n\t\t\t\t\tWHERE post_type = ?\n\t\t\t\t\t{extra_checks}\n\t\t\t\t\tORDER BY post_date DESC",
            db.prefix
        );
        let rows = if params.len() == 2 { db.get_results(&sql, (params[0].clone(), params[1].clone()))? } else { db.get_results(&sql, (params[0].clone(),))? };
        months = rows.iter().map(|r| (r.i64("year"), r.i64("month"))).collect();
    }
    if has_filter(ctx, "months_dropdown_results") {
        let v = Value::Array(months.iter().map(|(y, m)| json!({"year": y.to_string(), "month": m.to_string()})).collect());
        if let Value::Array(a) = apply_filters(ctx, "months_dropdown_results", v, &[json!(post_type)]) {
            months = a
                .iter()
                .map(|m| (value_intval(m.get("year").unwrap_or(&Value::Null)), value_intval(m.get("month").unwrap_or(&Value::Null))))
                .collect();
        }
    }
    if months.is_empty() || (months.len() == 1 && months[0].1 == 0) {
        return Ok(());
    }
    let selected_month = get_var(ctx, "m").map(|v| value_intval(&v)).unwrap_or(0);
    let filter_label = pto(ctx, post_type).map(|p| label(&p, "filter_by_date")).unwrap_or_default();
    e(
        ctx,
        &format!(
            "\t\t<label for=\"filter-by-date\" class=\"screen-reader-text\">{filter_label}</label>\n\t\t<select name=\"m\" id=\"filter-by-date\">\n\t\t\t<option{} value=\"0\">{}</option>\n\t\t",
            selected(&selected_month.to_string(), "0"),
            __(ctx, "All dates")
        ),
    );
    let locale = rf_l10n::wp_locale(ctx);
    for (year, month) in months {
        if year == 0 {
            continue;
        }
        let m = rf_l10n::zeroise(month, 2);
        let ym = format!("{year}{m}");
        let name = sprintf(&__(ctx, "%1$s %2$d"), &[locale.get_month(&m), &year.to_string()]);
        e(ctx, &format!("<option {} value='{}'>{}</option>\n", selected(&selected_month.to_string(), &ym), esc_attr(ctx, &ym), esc_html(ctx, &name)));
    }
    e(ctx, "\t\t</select>\n\t\t");
    Ok(())
}

/// `WP_List_Table::view_switcher( $current_mode )` (echoes).
pub fn view_switcher(ctx: &Ctx, modes: &IndexMap<String, String>, current_mode: &str) {
    e(ctx, &format!("\t\t<input type=\"hidden\" name=\"mode\" value=\"{}\" />\n\t\t<div class=\"view-switch\">\n\t\t", esc_attr(ctx, current_mode)));
    let uri = rf_admin::state::request_uri(ctx);
    for (mode, title) in modes {
        let mut classes = vec![format!("view-{mode}")];
        let mut aria = "";
        if current_mode == mode {
            classes.push("current".into());
            aria = " aria-current=\"page\"";
        }
        let url = rf_core::util::remove_query_arg(&["attachment-filter"], &add_query_arg(&[("mode", Some(mode))], &uri));
        e(
            ctx,
            &format!(
                "<a href='{}' class='{}' id='view-switch-{mode}'{aria}><span class='screen-reader-text'>{title}</span></a>\n",
                esc_url(ctx, &url),
                classes.join(" ")
            ),
        );
    }
    e(ctx, "\t\t</div>\n\t\t");
}

impl WpPostsListTable {
    /// `new WP_Posts_List_Table( array( 'screen' => $screen ) )`.
    pub fn new(ctx: &Ctx, screen: Option<&str>) -> RfResult<Self> {
        // The columns depend on the screen's post type: build the base first with an empty
        // column set, then register the real `get_columns()` like the PHP constructor does.
        let screen_ref = match screen {
            Some(s) => rf_admin::screen::convert_to_screen(ctx, s),
            None => rf_admin::screen::get_current_screen(ctx).unwrap_or_else(|| rf_admin::screen::convert_to_screen(ctx, "")),
        };
        let post_type = screen_ref.borrow().post_type.clone();
        let mut t = WpPostsListTable {
            base: ListTableBase::new(ctx, "posts", "", false, screen, IndexMap::new()),
            post_type: post_type.clone(),
            hierarchical_display: false,
            comment_pending_count: HashMap::new(),
            user_posts_count: 0,
            sticky_posts_count: 0,
            is_trash: false,
            current_level: 0,
            has_items_cache: false,
        };
        let cols = t.get_columns(ctx);
        let id = t.base.screen_id();
        let cols_v = Value::Object(cols.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        rf_core::hooks::remove_filter(ctx, &format!("manage_{id}_columns"), "WP_List_Table::get_columns", Some(0));
        rf_core::hooks::add_filter(ctx, &format!("manage_{id}_columns"), "WP_List_Table::get_columns", 0, move |_, _, _| cols_v.clone());

        let Some(pto) = pto(ctx, &post_type) else { return Ok(t) };
        let exclude = rf_models::post_types::get_post_stati(ctx, &json!({"show_in_admin_all_list": false}), "and");
        let db = ctx.db();
        let uid = current_user_id(ctx);
        let sql = format!(
            "SELECT COUNT( 1 )\n\t\t\t\tFROM {}posts\n\t\t\t\tWHERE post_type = ?\n\t\t\t\tAND post_status NOT IN ( '{}' )\n\t\t\t\tAND post_author = ?",
            db.prefix,
            exclude.join("','")
        );
        t.user_posts_count = db.get_var(&sql, (post_type.clone(), uid))?.and_then(|s| s.parse().ok()).unwrap_or(0);
        if t.user_posts_count > 0
            && !can(ctx, &cap(&pto, "edit_others_posts"))
            && !req_nonempty(ctx, "post_status")
            && !req_nonempty(ctx, "all_posts")
            && !req_nonempty(ctx, "author")
            && !req_nonempty(ctx, "show_sticky")
        {
            with_state(ctx, |s| {
                s.get_overlay.insert("author".into(), json!(uid));
            });
        }
        let sticky = sticky_ids(ctx);
        if post_type == "post" && !sticky.is_empty() {
            let list: Vec<String> = sticky.iter().map(|i| i.to_string()).collect();
            let sql = format!(
                "SELECT COUNT( 1 )\n\t\t\t\t\tFROM {}posts\n\t\t\t\t\tWHERE post_type = ?\n\t\t\t\t\tAND post_status NOT IN ('trash', 'auto-draft')\n\t\t\t\t\tAND ID IN ({})",
                db.prefix,
                list.join(", ")
            );
            t.sticky_posts_count = db.get_var(&sql, (post_type.clone(),))?.and_then(|s| s.parse().ok()).unwrap_or(0);
        }
        Ok(t)
    }

    /// `prepare_items()`.
    pub fn prepare_items(&mut self, ctx: &Ctx) -> RfResult<()> {
        let mode = match req(ctx, "mode").filter(|m| !m.is_empty() && m != "0") {
            Some(m) => {
                let m = if m == "excerpt" { "excerpt" } else { "list" };
                rf_admin::usersettings::set_user_setting(ctx, "posts_list_mode", m);
                m.to_string()
            }
            None => rf_admin::usersettings::get_user_setting(ctx, "posts_list_mode", "list"),
        };
        with_state(ctx, |s| s.mode = mode);
        let q = crate::state::get_all(ctx);
        let avail = crate::post_helpers::wp_edit_posts_query(ctx, &q)?;
        with_state(ctx, |s| s.avail_post_stati = avail.clone());
        let wpq = rf_query::the_main_query(ctx);
        let orderby = wpq.data().query.as_ref().and_then(|m| m.get("orderby").map(to_php_string)).unwrap_or_default();
        self.hierarchical_display = rf_models::post_types::is_post_type_hierarchical(ctx, &self.post_type) && orderby == "menu_order title";
        let per_page = self.get_items_per_page(ctx, &format!("edit_{}_per_page", self.post_type), 20);
        let per_page = value_intval(&apply_filters(ctx, "edit_posts_per_page", json!(per_page), &[json!(self.post_type)]));
        with_state(ctx, |s| s.per_page = per_page);
        let total_items = if self.hierarchical_display {
            wpq.post_count()
        } else if wpq.found_posts() > 0 || self.get_pagenum(ctx) == 1 {
            wpq.found_posts()
        } else {
            let counts = rf_models::posts::counts::wp_count_posts(ctx, &self.post_type, "readable")?;
            let cnt = |k: &str| counts.get(k).map(value_intval).unwrap_or(0);
            let ps = req(ctx, "post_status");
            if let Some(ps) = ps.filter(|p| avail.contains(p)) {
                cnt(&ps)
            } else if req_nonempty(ctx, "show_sticky") {
                self.sticky_posts_count
            } else if get_var(ctx, "author").is_some_and(|a| value_intval(&a) == current_user_id(ctx) as i64) {
                self.user_posts_count
            } else {
                let mut total: i64 = counts.as_object().map(|m| m.values().map(value_intval).sum()).unwrap_or(0);
                for s in rf_models::post_types::get_post_stati(ctx, &json!({"show_in_admin_all_list": false}), "and") {
                    total -= cnt(&s);
                }
                total
            }
        };
        self.is_trash = req(ctx, "post_status").as_deref() == Some("trash");
        self.has_items_cache = rf_query::conditionals::have_posts(ctx);
        self.set_pagination_args(ctx, total_items, per_page, None)
    }

    /// `is_base_request()`.
    fn is_base_request(&self, ctx: &Ctx) -> bool {
        let mut vars = crate::state::get_all(ctx);
        vars.shift_remove("paged");
        if vars.is_empty() {
            return true;
        }
        if vars.len() == 1 && vars.get("post_type").is_some_and(truthy) {
            return to_php_string(&vars["post_type"]) == self.post_type;
        }
        vars.len() == 1 && vars.get("mode").is_some_and(truthy)
    }

    /// `get_edit_link( $args, $link_text, $css_class )`.
    fn get_edit_link(&self, ctx: &Ctx, args: &[(&str, String)], link_text: &str, css_class: &str) -> String {
        let a: Vec<(&str, Option<&str>)> = args.iter().map(|(k, v)| (*k, Some(v.as_str()))).collect();
        let url = add_query_arg(&a, "edit.php");
        let mut class_html = String::new();
        let mut aria = "";
        if !css_class.is_empty() {
            class_html = format!(" class=\"{}\"", esc_attr(ctx, css_class));
            if css_class == "current" {
                aria = " aria-current=\"page\"";
            }
        }
        format!("<a href=\"{}\"{class_html}{aria}>{link_text}</a>", esc_url(ctx, &url))
    }

    /// `categories_dropdown( $post_type )`.
    fn categories_dropdown(&self, ctx: &Ctx) {
        if apply_filters(ctx, "disable_categories_dropdown", json!(false), &[json!(self.post_type)]) != json!(false) {
            return;
        }
        if rf_models::taxonomies::is_object_in_taxonomy(ctx, &self.post_type, "category") {
            let tax = rf_models::taxonomies::get_taxonomy(ctx, "category");
            let l = |k: &str| tax.as_ref().and_then(|t| t.labels.get(k).cloned()).unwrap_or_default();
            let cat = rf_query::conditionals::get_query_var(ctx, "cat", json!(""));
            e(ctx, &format!("<label class=\"screen-reader-text\" for=\"cat\">{}</label>", l("filter_by_item")));
            rf_query::category_template::wp_dropdown_categories(
                ctx,
                &json!({"show_option_all": l("all_items"), "hide_empty": 0, "hierarchical": 1, "show_count": 0, "orderby": "name", "selected": cat}),
            );
        }
    }

    /// `formats_dropdown( $post_type )`.
    fn formats_dropdown(&self, ctx: &Ctx) {
        if truthy(&apply_filters(ctx, "disable_formats_dropdown", json!(false), &[json!(self.post_type)])) {
            return;
        }
        if !rf_models::taxonomies::is_object_in_taxonomy(ctx, &self.post_type, "post_format") || self.is_trash {
            return;
        }
        let used = match rf_models::terms::query::get_terms(ctx, &json!({"taxonomy": "post_format", "hide_empty": true})) {
            Ok(Ok(rf_models::terms::query::TermsResult::Terms(t))) => t,
            _ => Vec::new(),
        };
        if used.is_empty() {
            return;
        }
        let displayed = get_var(ctx, "post_format").map(|v| to_php_string(&v)).unwrap_or_default();
        e(
            ctx,
            &format!(
                "\t\t<label for=\"filter-by-format\" class=\"screen-reader-text\">\n\t\t\t{}\t\t</label>\n\t\t<select name=\"post_format\" id=\"filter-by-format\">\n\t\t\t<option{} value=\"\">{}</option>\n\t\t\t",
                __(ctx, "Filter by post format"),
                selected(&displayed, ""),
                __(ctx, "All formats")
            ),
        );
        for f in used {
            let slug = f.slug.replace("post-format-", "");
            let pretty = rf_models::posts::formats::get_post_format_string_i18n(ctx, &slug);
            if slug == "standard" {
                continue;
            }
            e(
                ctx,
                &format!(
                    "\t\t\t\t<option{} value=\"{}\">{}</option>\n\t\t\t\t",
                    selected(&displayed, &slug),
                    esc_attr(ctx, &slug),
                    esc_html(ctx, &pretty)
                ),
            );
        }
        e(ctx, "\t\t</select>\n\t\t");
    }

    /// `get_no_title_excerpt( $post )`.
    fn get_no_title_excerpt(&self, ctx: &Ctx, post: &Post) -> String {
        if mode(ctx) == "excerpt"
            || !rf_query::post_template::get_the_title(ctx, Some(post)).is_empty()
            || rf_query::post_template::post_password_required(ctx, Some(post))
            || !can_id(ctx, "read_post", post.id)
        {
            return String::new();
        }
        let excerpt = rf_query::post_template::get_the_excerpt(ctx, Some(post));
        if excerpt.is_empty() {
            return String::new();
        }
        esc_html(ctx, &rf_formatting::text::wp_trim_words(ctx, &excerpt, 15, None))
    }

    /// `column_cb( $post )`.
    fn column_cb(&self, ctx: &Ctx, post: &Post) -> String {
        let show = can_id(ctx, "edit_post", post.id);
        if !apply_filters_bool(ctx, "wp_list_table_show_post_checkbox", show, &[post.to_value()]) {
            return String::new();
        }
        let mut post_title = draft_or_post_title(ctx, Some(post));
        let nte = self.get_no_title_excerpt(ctx, post);
        if !nte.is_empty() {
            post_title.push(' ');
            post_title.push_str(&nte);
        }
        let id = post.id;
        format!(
            "\t\t\t<input id=\"cb-select-{id}\" type=\"checkbox\" name=\"post[]\" value=\"{id}\" />\n\t\t\t<label for=\"cb-select-{id}\">\n\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t{}\t\t\t\t</span>\n\t\t\t</label>\n\t\t\t<div class=\"locked-indicator\">\n\t\t\t\t<span class=\"locked-indicator-icon\" aria-hidden=\"true\"></span>\n\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t{}\t\t\t\t</span>\n\t\t\t</div>\n\t\t\t",
            sprintf(&__(ctx, "Select %s"), &[&post_title]),
            sprintf(&__(ctx, "&#8220;%s&#8221; is locked"), &[&post_title])
        )
    }

    /// `get_primary_column_aria_label( $post )`.
    fn primary_aria_label(&self, ctx: &Ctx, post: &Post) -> String {
        if post.post_title.is_empty() || post.post_title == "0" { __(ctx, "no title") } else { post.post_title.clone() }
    }

    /// `column_title( $post )` (returns what PHP echoes).
    fn column_title(&mut self, ctx: &Ctx, post: &Post) -> String {
        ctx.capture(|| self.column_title_echo(ctx, post))
    }

    fn column_title_echo(&mut self, ctx: &Ctx, post: &Post) {
        let mut parent_name: Option<String> = None;
        if self.hierarchical_display && self.current_level == 0 && post.post_parent > 0 {
            let mut find_main_page = post.post_parent;
            while find_main_page > 0 {
                let Some(parent) = get_post(ctx, find_main_page) else { break };
                self.current_level += 1;
                find_main_page = parent.post_parent;
                if parent_name.is_none() {
                    parent_name = Some(apply_filters_str(ctx, "the_title", parent.post_title.clone(), &[json!(parent.id)]));
                }
            }
        }
        let can_edit_post = can_id(ctx, "edit_post", post.id);
        if can_edit_post && post.post_status != "trash" {
            let (avatar, text) = match rf_models::posts::extras::wp_check_post_lock(ctx, post.id).ok().flatten() {
                Some(holder) => {
                    let u = rf_models::users::get_userdata(ctx, holder).ok().flatten();
                    let av = rf_rewrite::avatar::get_avatar(ctx, &rf_rewrite::avatar::AvatarSubject::Id(holder), 18, "", "", &json!({})).unwrap_or_default();
                    let name = u.map(|u| u.display_name).unwrap_or_default();
                    (av, esc_html(ctx, &sprintf(&__(ctx, "%s is currently editing"), &[&name])))
                }
                None => (String::new(), String::new()),
            };
            e(ctx, &format!("<div class=\"locked-info\"><span class=\"locked-avatar\">{avatar}</span> <span class=\"locked-text\">{text}</span></div>\n"));
        }
        let pad = "<span aria-hidden=\"true\">&#8212;</span> ".repeat(self.current_level.max(0) as usize);
        let (mut described_by, mut linked, mut nolink) = (String::new(), String::new(), String::new());
        if post.post_parent > 0
            && let Some(parent) = get_post(ctx, post.post_parent)
        {
            let parent_title = apply_filters_str(ctx, "the_title", parent.post_title.clone(), &[json!(parent.id)]);
            let hid = format!("post-hierarchy-{}", post.id);
            let child = esc_html(ctx, &sprintf(&__(ctx, "Child of %s"), &[&wp_strip_all_tags(&parent_title)]));
            described_by = format!(" aria-describedby=\"{}\"", esc_attr(ctx, &hid));
            linked = format!("<span id=\"{}\" class=\"hidden\">{child}</span>", esc_attr(ctx, &hid));
            nolink = format!("<span id=\"{}\" class=\"screen-reader-text\"> ({child})</span>", esc_attr(ctx, &hid));
        }
        e(ctx, "<strong>");
        let mut title = draft_or_post_title(ctx, Some(post));
        let nte = self.get_no_title_excerpt(ctx, post);
        if !nte.is_empty() {
            title.push_str(&format!(" <span class=\"trimmed-post-excerpt\">{nte}</span>"));
        }
        if can_edit_post && post.post_status != "trash" {
            let link = get_edit_post_link(ctx, post.id, "display").unwrap_or_default();
            e(ctx, &format!("{pad}<a class=\"row-title\" href=\"{link}\"{described_by}>{title}</a>{linked}"));
        } else {
            e(ctx, &format!("{pad}<span>{title}{nolink}</span>"));
        }
        e(ctx, &post_states_html(ctx, post));
        if let Some(pn) = parent_name {
            let p = pto(ctx, &post.post_type).map(|p| label(&p, "parent_item_colon")).unwrap_or_default();
            e(ctx, &format!(" | {p} {}", esc_html(ctx, &pn)));
        }
        e(ctx, "</strong>\n");
        if mode(ctx) == "excerpt" && !rf_models::post_types::is_post_type_hierarchical(ctx, &self.post_type) && can_id(ctx, "read_post", post.id) {
            let ex = rf_query::post_template::get_the_excerpt(ctx, Some(post));
            if rf_query::post_template::post_password_required(ctx, Some(post)) {
                e(ctx, &format!("<span class=\"protected-post-excerpt\">{}</span>", esc_html(ctx, &ex)));
            } else {
                e(ctx, &esc_html(ctx, &ex));
            }
        }
        if apply_filters_bool(ctx, "quick_edit_enabled_for_post_type", true, &[json!(post.post_type)]) {
            get_inline_data(ctx, post);
        }
    }

    /// `column_date( $post )`.
    fn column_date(&self, ctx: &Ctx, post: &Post) -> String {
        let mode = mode(ctx);
        let (t_time, time_diff) = if post.post_date == "0000-00-00 00:00:00" {
            (__(ctx, "Unpublished"), 0)
        } else {
            let d = rf_query::general_template::get_the_time(ctx, &__(ctx, "Y/m/d"), Some(post)).unwrap_or_default();
            let t = rf_query::general_template::get_the_time(ctx, &__(ctx, "g:i a"), Some(post)).unwrap_or_default();
            let ts = rf_query::general_template::get_post_timestamp(ctx, Some(post), "date").unwrap_or(0);
            (sprintf(&__(ctx, "%1$s at %2$s"), &[&d, &t]), ctx.time() - ts)
        };
        let status = if post.post_status == "publish" {
            __(ctx, "Published")
        } else if post.post_status == "future" {
            if time_diff > 0 { format!("<strong class=\"error-message\">{}</strong>", __(ctx, "Missed schedule")) } else { __(ctx, "Scheduled") }
        } else {
            __(ctx, "Last Modified")
        };
        let status = apply_filters(ctx, "post_date_column_status", json!(status), &[post.to_value(), json!("date"), json!(mode)]);
        let mut out = String::new();
        if truthy(&status) {
            out.push_str(&to_php_string(&status));
            out.push_str("<br />");
        }
        out.push_str(&to_php_string(&apply_filters(ctx, "post_date_column_time", json!(t_time), &[post.to_value(), json!("date"), json!(mode)])));
        out
    }

    /// `column_comments( $post )`.
    fn column_comments(&self, ctx: &Ctx, post: &Post) -> String {
        let pending = self.comment_pending_count.get(&post.id).copied().unwrap_or(0);
        format!(
            "\t\t<div class=\"post-com-count-wrapper\">\n\t\t{}\t\t</div>\n\t\t",
            rf_admin::comments_screen::comments_bubble(ctx, post.id, pending)
        )
    }

    /// `column_author( $post )`.
    fn column_author(&self, ctx: &Ctx, post: &Post) -> String {
        let author = rf_query::author_template::get_the_author(ctx);
        if !author.is_empty() {
            let id = rf_query::author_template::get_the_author_meta(ctx, "ID", 0);
            self.get_edit_link(ctx, &[("post_type", post.post_type.clone()), ("author", id)], &esc_html(ctx, &author), "")
        } else {
            format!("<span aria-hidden=\"true\">&#8212;</span><span class=\"screen-reader-text\">{}</span>", __(ctx, "(no author)"))
        }
    }

    /// `column_default( $post, $column_name )`.
    fn column_default(&self, ctx: &Ctx, post: &Post, column_name: &str) -> String {
        let taxonomy = match column_name {
            "categories" => Some("category".to_string()),
            "tags" => Some("post_tag".to_string()),
            c if c.starts_with("taxonomy-") => Some(c[9..].to_string()),
            _ => None,
        };
        if let Some(taxonomy) = taxonomy {
            let tax = rf_models::taxonomies::get_taxonomy(ctx, &taxonomy);
            match rf_query::category_template::get_the_terms(ctx, post.id, &taxonomy) {
                Some(terms) => {
                    let mut links: Vec<String> = Vec::new();
                    for t in &terms {
                        let mut qv: Vec<(&str, String)> = Vec::new();
                        if post.post_type != "post" {
                            qv.push(("post_type", post.post_type.clone()));
                        }
                        let query_var = tax.as_ref().map(|t| t.query_var.clone()).unwrap_or(Value::Bool(false));
                        let qvs = to_php_string(&query_var);
                        if truthy(&query_var) {
                            qv.push((qvs.as_str(), t.slug.clone()));
                            let name = to_php_string(&rf_models::terms::sanitize_term_field(ctx, "name", json!(t.name), t.term_id, &taxonomy, "display"));
                            links.push(self.get_edit_link(ctx, &qv, &esc_html(ctx, &name), ""));
                        } else {
                            qv.push(("taxonomy", taxonomy.clone()));
                            qv.push(("term", t.slug.clone()));
                            let name = to_php_string(&rf_models::terms::sanitize_term_field(ctx, "name", json!(t.name), t.term_id, &taxonomy, "display"));
                            links.push(self.get_edit_link(ctx, &qv, &esc_html(ctx, &name), ""));
                        }
                    }
                    if has_filter(ctx, "post_column_taxonomy_links") {
                        let tv = Value::Array(terms.iter().map(|t| serde_json::to_value(t).unwrap_or_default()).collect());
                        if let Value::Array(a) = apply_filters(ctx, "post_column_taxonomy_links", json!(links), &[json!(taxonomy), tv]) {
                            links = a.iter().map(to_php_string).collect();
                        }
                    }
                    return links.join(&rf_l10n::wp_get_list_item_separator(ctx));
                }
                None => {
                    let nt = tax.as_ref().and_then(|t| t.labels.get("no_terms").cloned()).unwrap_or_default();
                    return format!("<span aria-hidden=\"true\">&#8212;</span><span class=\"screen-reader-text\">{nt}</span>");
                }
            }
        }
        ctx.capture(|| {
            if rf_models::post_types::is_post_type_hierarchical(ctx, &post.post_type) {
                do_action(ctx, "manage_pages_custom_column", &[json!(column_name), json!(post.id)]);
            } else {
                do_action(ctx, "manage_posts_custom_column", &[json!(column_name), json!(post.id)]);
            }
            do_action(ctx, &format!("manage_{}_posts_custom_column", post.post_type), &[json!(column_name), json!(post.id)]);
        })
    }

    /// `handle_row_actions( $post, $column_name, $primary )`.
    fn handle_row_actions(&self, ctx: &Ctx, post: &Post, column_name: &str, primary: &str) -> String {
        if column_name != primary {
            return String::new();
        }
        let Some(p) = pto(ctx, &post.post_type) else { return String::new() };
        let can_edit_post = can_id(ctx, "edit_post", post.id);
        let mut actions: IndexMap<String, String> = IndexMap::new();
        let title = draft_or_post_title(ctx, Some(post));
        if can_edit_post && post.post_status != "trash" {
            actions.insert(
                "edit".into(),
                format!(
                    "<a href=\"{}\" aria-label=\"{}\">{}</a>",
                    get_edit_post_link(ctx, post.id, "display").unwrap_or_default(),
                    esc_attr(ctx, &sprintf(&__(ctx, "Edit &#8220;%s&#8221;"), &[&title])),
                    __(ctx, "Edit")
                ),
            );
            if apply_filters_bool(ctx, "quick_edit_enabled_for_post_type", true, &[json!(post.post_type)]) && post.post_type != "wp_block" {
                actions.insert(
                    "inline hide-if-no-js".into(),
                    format!(
                        "<button type=\"button\" class=\"button-link editinline\" aria-label=\"{}\" aria-expanded=\"false\">{}</button>",
                        esc_attr(ctx, &sprintf(&__(ctx, "Quick edit &#8220;%s&#8221; inline"), &[&title])),
                        __(ctx, "Quick&nbsp;Edit")
                    ),
                );
            }
        }
        let etd = empty_trash_days(ctx);
        if can_id(ctx, "delete_post", post.id) {
            if post.post_status == "trash" {
                let url = admin_url(ctx, &format!("{}&amp;action=untrash", p.edit_link.replace("%d", &post.id.to_string())));
                actions.insert(
                    "untrash".into(),
                    format!(
                        "<a href=\"{}\" aria-label=\"{}\">{}</a>",
                        wp_nonce_url(ctx, &url, &format!("untrash-post_{}", post.id)),
                        esc_attr(ctx, &sprintf(&__(ctx, "Restore &#8220;%s&#8221; from the Trash"), &[&title])),
                        __(ctx, "Restore")
                    ),
                );
            } else if etd != 0 {
                actions.insert(
                    "trash".into(),
                    format!(
                        "<a href=\"{}\" class=\"submitdelete\" aria-label=\"{}\">{}</a>",
                        rf_rewrite::links::get_delete_post_link(ctx, rf_rewrite::links::PostArg::Id(post.id), false).unwrap_or_default(),
                        esc_attr(ctx, &sprintf(&__(ctx, "Move &#8220;%s&#8221; to the Trash"), &[&title])),
                        _x(ctx, "Trash", "verb")
                    ),
                );
            }
            if post.post_status == "trash" || etd == 0 {
                actions.insert(
                    "delete".into(),
                    format!(
                        "<a href=\"{}\" class=\"submitdelete\" aria-label=\"{}\">{}</a>",
                        rf_rewrite::links::get_delete_post_link(ctx, rf_rewrite::links::PostArg::Id(post.id), true).unwrap_or_default(),
                        esc_attr(ctx, &sprintf(&__(ctx, "Delete &#8220;%s&#8221; permanently"), &[&title])),
                        __(ctx, "Delete Permanently")
                    ),
                );
            }
        }
        if rf_models::post_types::is_post_type_object_viewable(ctx, &p) {
            if ["pending", "draft", "future"].contains(&post.post_status.as_str()) {
                if can_edit_post {
                    let preview = rf_rewrite::links::get_preview_post_link(ctx, rf_rewrite::links::PostArg::Post(post), &[], "").unwrap_or_default();
                    actions.insert(
                        "view".into(),
                        format!(
                            "<a href=\"{}\" rel=\"bookmark\" aria-label=\"{}\">{}</a>",
                            esc_url(ctx, &preview),
                            esc_attr(ctx, &sprintf(&__(ctx, "Preview &#8220;%s&#8221;"), &[&title])),
                            _x(ctx, "Preview", "verb")
                        ),
                    );
                }
            } else if post.post_status != "trash" {
                actions.insert(
                    "view".into(),
                    format!(
                        "<a href=\"{}\" rel=\"bookmark\" aria-label=\"{}\">{}</a>",
                        get_permalink(ctx, post.id),
                        esc_attr(ctx, &sprintf(&__(ctx, "View &#8220;%s&#8221;"), &[&title])),
                        __(ctx, "View")
                    ),
                );
            }
        }
        if post.post_type == "wp_block" {
            actions.insert(
                "export".into(),
                format!(
                    "<button type=\"button\" class=\"wp-list-reusable-blocks__export button-link\" data-id=\"{}\" aria-label=\"{}\">{}</button>",
                    post.id,
                    esc_attr(ctx, &sprintf(&__(ctx, "Export &#8220;%s&#8221; as JSON"), &[&title])),
                    __(ctx, "Export as JSON")
                ),
            );
        }
        let tag = if rf_models::post_types::is_post_type_hierarchical(ctx, &post.post_type) { "page_row_actions" } else { "post_row_actions" };
        if has_filter(ctx, tag) {
            let v = Value::Object(actions.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
            actions = rf_admin::screen::value_to_str_map(&apply_filters(ctx, tag, v, &[post.to_value()]));
        }
        row_actions(ctx, &actions, false)
    }

    /// `single_row( $post, $level )`.
    pub fn single_row(&mut self, ctx: &Ctx, post_id: u64, level: i64) {
        let global = rf_query::state::global_post(ctx);
        let Some(post) = get_post(ctx, post_id) else { return };
        self.current_level = level;
        rf_query::state::set_global_post(ctx, Some(post.clone()));
        rf_query::conditionals::setup_postdata(ctx, &post);
        let mut classes = format!("iedit author-{}", if current_user_id(ctx) == post.post_author { "self" } else { "other" });
        if rf_models::posts::extras::wp_check_post_lock(ctx, post.id).ok().flatten().is_some() {
            classes.push_str(" wp-locked");
        }
        if post.post_parent > 0 {
            let count = rf_models::posts::query::get_post_ancestors(ctx, post.id).map(|a| a.len()).unwrap_or(0);
            classes.push_str(&format!(" level-{count}"));
        } else {
            classes.push_str(" level-0");
        }
        let pc = rf_query::post_template::get_post_class(ctx, &json!(classes), Some(&post));
        e(ctx, &format!("\t\t<tr id=\"post-{}\" class=\"{}\">\n\t\t\t", post.id, pc.join(" ")));
        let aria = self.primary_aria_label(ctx, &post);
        let info = self.get_column_info(ctx);
        // single_row_columns() with the `_column_title()` override.
        for (name, display) in &info.columns {
            let mut cls = format!("{name} column-{name}");
            if info.primary == *name {
                cls.push_str(" has-row-actions column-primary");
            }
            if info.hidden.contains(name) {
                cls.push_str(" hidden");
            }
            let data = format!("data-colname=\"{}\"", esc_attr(ctx, &wp_strip_all_tags(display)));
            let cell = match name.as_str() {
                "cb" => Cell::Cb(self.column_cb(ctx, &post)),
                "title" => {
                    let aria_attr = if aria.is_empty() { String::new() } else { format!(" aria-label=\"{}\"", esc_attr(ctx, &aria)) };
                    let mut s = format!("<th scope=\"row\" class=\"{cls} page-title\" {data}{aria_attr}>");
                    s.push_str(&self.column_title(ctx, &post));
                    s.push_str(&self.handle_row_actions(ctx, &post, "title", &info.primary));
                    s.push_str("</th>");
                    Cell::Raw(s)
                }
                "date" => Cell::Content(self.column_date(ctx, &post)),
                "comments" => Cell::Content(self.column_comments(ctx, &post)),
                "author" => Cell::Content(self.column_author(ctx, &post)),
                other => Cell::Content(self.column_default(ctx, &post, other)),
            };
            match cell {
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
                    let aria_attr = if is_primary && !aria.is_empty() { format!(" aria-label=\"{}\"", esc_attr(ctx, &aria)) } else { String::new() };
                    e(ctx, &format!("<{tag} class='{cls}' {data}{scope}{aria_attr}>"));
                    e(ctx, &s);
                    e(ctx, &self.handle_row_actions(ctx, &post, name, &info.primary));
                    e(ctx, &format!("</{tag}>"));
                }
            }
        }
        e(ctx, "\t\t</tr>\n\t\t");
        rf_query::state::set_global_post(ctx, global);
    }

    /// `display_rows( array( get_post( $post_id ) ), $level )` (the Quick Edit response).
    pub fn display_given_rows(&mut self, ctx: &Ctx, post_id: u64, level: i64) {
        if !has_filter_id(ctx, "the_title", "esc_html") {
            rf_core::hooks::add_filter(ctx, "the_title", "esc_html", 10, |ctx, v, _| json!(esc_html(ctx, &to_php_string(&v))));
        }
        let posts: Vec<Post> = get_post(ctx, post_id).into_iter().collect();
        if posts.is_empty() {
            // `$posts` empty: PHP falls back to `$wp_query->posts` (none in an Ajax request).
            return;
        }
        self.display_rows_flat(ctx, &posts, level);
    }

    /// `_display_rows( $posts, $level )`.
    fn display_rows_flat(&mut self, ctx: &Ctx, posts: &[Post], level: i64) {
        let ids: Vec<u64> = posts.iter().map(|p| p.id).collect();
        if rf_models::post_types::post_type_supports(ctx, &self.post_type, "comments") {
            self.comment_pending_count = rf_admin::comments_screen::get_pending_comments_num(ctx, &ids).unwrap_or_default();
        }
        rf_query::query::update_post_author_caches(ctx, posts);
        for p in posts {
            self.single_row(ctx, p.id, level);
        }
    }

    /// `_display_rows_hierarchical( $pages, $pagenum, $per_page )`.
    fn display_rows_hierarchical(&mut self, ctx: &Ctx, pages: &[Post], pagenum: i64, per_page: i64) {
        let mut pages: Vec<(u64, u64)> = pages.iter().map(|p| (p.id, p.post_parent)).collect();
        if pages.is_empty() {
            let all = rf_models::posts::query::get_pages(ctx, &json!({"sort_column": "menu_order"})).ok().flatten().unwrap_or_default();
            if all.is_empty() {
                return;
            }
            pages = all.iter().map(|p| (p.id, p.post_parent)).collect();
        }
        let mut children: Option<IndexMap<u64, Vec<(u64, u64)>>> = None;
        if !req_nonempty(ctx, "s") {
            let mut top = Vec::new();
            let mut ch: IndexMap<u64, Vec<(u64, u64)>> = IndexMap::new();
            for (id, mut parent) in pages.iter().copied() {
                if parent == id {
                    parent = 0;
                    let _ = ctx.db().query(&format!("UPDATE {}posts SET post_parent = 0 WHERE ID = ?", ctx.db().prefix), (id,));
                    let _ = rf_models::posts::clean_post_cache(ctx, id);
                }
                if parent > 0 {
                    ch.entry(parent).or_default().push((id, parent));
                } else {
                    top.push((id, parent));
                }
            }
            pages = top;
            children = Some(ch);
        }
        let mut count: i64 = 0;
        let start = (pagenum - 1) * per_page;
        let end = start + per_page;
        let mut to_display: IndexMap<u64, i64> = IndexMap::new();
        let level = 0;
        for (id, _) in &pages {
            if count >= end {
                break;
            }
            if count >= start {
                to_display.insert(*id, level);
            }
            count += 1;
            if let Some(ch) = children.as_mut() {
                page_rows(ctx, ch, &mut count, *id, level + 1, pagenum, per_page, &mut to_display);
            }
        }
        if let Some(ch) = &children
            && count < end
        {
            'outer: for orphans in ch.values() {
                for (op, _) in orphans {
                    if count >= end {
                        break 'outer;
                    }
                    if count >= start {
                        to_display.insert(*op, 0);
                    }
                    count += 1;
                }
            }
        }
        let posts: Vec<Post> = to_display.keys().filter_map(|id| get_post(ctx, *id)).collect();
        rf_query::query::update_post_author_caches(ctx, &posts);
        if rf_query::state::global_post(ctx).is_none()
            && let Some(first) = posts.first()
        {
            rf_query::state::set_global_post(ctx, Some(first.clone()));
        }
        for (id, level) in to_display {
            e(ctx, "\t");
            self.single_row(ctx, id, level);
        }
    }

    /// `inline_edit()`.
    pub fn inline_edit(&mut self, ctx: &Ctx) -> RfResult<()> {
        let screen_id = self.base.screen_id();
        let pt = self.post_type.clone();
        let post = match rf_models::posts::extras::get_default_post_to_edit(ctx, &pt, false)? {
            Ok(d) => d.post,
            Err(_) => Post::default(),
        };
        let Some(p) = pto(ctx, &pt) else { return Ok(()) };
        let mut hier = Vec::new();
        let mut flat = Vec::new();
        for tn in rf_models::taxonomies::get_object_taxonomies(ctx, &[&pt]) {
            let Some(t) = rf_models::taxonomies::get_taxonomy(ctx, &tn) else { continue };
            if !truthy(&apply_filters(ctx, "quick_edit_show_taxonomy", json!(t.show_in_quick_edit), &[json!(tn), json!(pt)])) {
                continue;
            }
            if t.hierarchical {
                hier.push(t);
            } else {
                flat.push(t);
            }
        }
        let m = if mode(ctx) == "excerpt" { "excerpt" } else { "list" };
        let can_publish = can(ctx, &cap(&p, "publish_posts"));
        let core_columns = ["cb", "date", "title", "categories", "tags", "comments", "author"];
        let supports = |f: &str| rf_models::post_types::post_type_supports(ctx, &pt, f);
        e(ctx, "\n\t\t<form method=\"get\">\n\t\t<table style=\"display: none\"><tbody id=\"inlineedit\">\n\t\t");
        let hclass = if hier.is_empty() { "page" } else { "post" };
        let inline_edit_classes = format!("inline-edit-row inline-edit-row-{hclass}");
        let bulk_edit_classes = format!("bulk-edit-row bulk-edit-row-{hclass} bulk-edit-{pt}");
        let quick_edit_classes = format!("quick-edit-row quick-edit-row-{hclass} inline-edit-{pt}");
        for bulk in [false, true] {
            let classes = format!("{inline_edit_classes} {}", if bulk { &bulk_edit_classes } else { &quick_edit_classes });
            let colcount = self.get_column_count(ctx);
            let which = if bulk { "bulk" } else { "quick" };
            e(ctx, &format!(
                "\t\t\t<tr id=\"{}\" class=\"{classes}\" style=\"display: none\">\n\t\t\t<td colspan=\"{colcount}\" class=\"colspanchange\">\n\t\t\t<div class=\"inline-edit-wrapper\" role=\"region\" aria-labelledby=\"{which}-edit-legend\">\n\t\t\t<fieldset class=\"inline-edit-col-left\">\n\t\t\t\t<legend class=\"inline-edit-legend\" id=\"{which}-edit-legend\">{}</legend>\n\t\t\t\t<div class=\"inline-edit-col\">\n\n\t\t\t\t",
                if bulk { "bulk-edit" } else { "inline-edit" },
                if bulk { __(ctx, "Bulk Edit") } else { __(ctx, "Quick Edit") }
            ));
            if supports("title") {
                e(ctx, "\n\t\t\t\t\t");
                if bulk {
                    e(ctx, "\n\t\t\t\t\t\t<div id=\"bulk-title-div\">\n\t\t\t\t\t\t\t<div id=\"bulk-titles\"></div>\n\t\t\t\t\t\t</div>\n\n\t\t\t\t\t");
                } else {
                    e(ctx, &format!(
                        "\n\t\t\t\t\t\t<label>\n\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t<span class=\"input-text-wrap\"><input type=\"text\" name=\"post_title\" class=\"ptitle\" value=\"\" /></span>\n\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t",
                        __(ctx, "Title")
                    ));
                    if rf_models::post_types::is_post_type_viewable(ctx, &pt) {
                        e(ctx, &format!(
                            "\n\t\t\t\t\t\t\t<label>\n\t\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t\t<span class=\"input-text-wrap\"><input type=\"text\" name=\"post_name\" value=\"\" autocomplete=\"off\" spellcheck=\"false\" /></span>\n\t\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t",
                            __(ctx, "Slug")
                        ));
                    }
                    e(ctx, "\n\t\t\t\t\t");
                }
                e(ctx, "\n\t\t\t\t");
            }
            e(ctx, "\n\t\t\t\t");
            if !bulk {
                e(ctx, &format!("\t\t\t\t\t<fieldset class=\"inline-edit-date\">\n\t\t\t\t\t\t<legend><span class=\"title\">{}</span></legend>\n\t\t\t\t\t\t", __(ctx, "Date")));
                // touch_time() reads the global `$post` (the main query's first post).
                let gp = rf_query::state::global_post(ctx).unwrap_or_else(|| post.clone());
                crate::comment_edit::touch_time(ctx, true, crate::comment_edit::TouchTarget::Post(&gp), 0, true);
                e(ctx, "\t\t\t\t\t</fieldset>\n\t\t\t\t\t<br class=\"clear\" />\n\t\t\t\t");
            }
            e(ctx, "\n\t\t\t\t");
            let mut authors_dropdown = String::new();
            if supports("author") {
                if can(ctx, &cap(&p, "edit_others_posts")) {
                    if rf_admin::users_screen::wp_is_large_user_count(ctx) {
                        authors_dropdown = "<select name=\"post_author\" class=\"authors hidden\"></select>".into();
                    } else {
                        let mut users_opt = json!({
                            "hide_if_only_one_author": false,
                            "capability": [cap(&p, "edit_posts")],
                            "name": "post_author",
                            "class": "authors",
                            "multi": 1,
                            "echo": 0,
                            "show": "display_name_with_login",
                        });
                        if bulk {
                            users_opt["show_option_none"] = json!(__(ctx, "&mdash; No Change &mdash;"));
                        }
                        let mut users_opt = apply_filters(ctx, "quick_edit_dropdown_authors_args", users_opt, &[json!(bulk)]);
                        // wp_dropdown_users()' `selected` default is `is_author() ? get_query_var( 'author' ) : 0`
                        // (rf-admin cannot see the main query).
                        if users_opt.get("selected").is_none() && rf_query::conditionals::is_author(ctx, &Value::Null) {
                            users_opt["selected"] = rf_query::conditionals::get_query_var(ctx, "author", json!(0));
                        }
                        let authors = rf_admin::dropdowns::wp_dropdown_users(ctx, &users_opt);
                        if !authors.is_empty() {
                            authors_dropdown = format!("<label class=\"inline-edit-author\"><span class=\"title\">{}</span>{authors}</label>", __(ctx, "Author"));
                        }
                    }
                }
                if !bulk {
                    e(ctx, &authors_dropdown);
                }
            }
            e(ctx, "\n\t\t\t\t");
            if !bulk && can_publish {
                e(ctx, &format!(
                    "\n\t\t\t\t\t<div class=\"inline-edit-group wp-clearfix\">\n\t\t\t\t\t\t<label class=\"alignleft\">\n\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t<span class=\"input-text-wrap\"><input type=\"text\" name=\"post_password\" class=\"inline-edit-password-input ltr\" value=\"\" /></span>\n\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t<span class=\"alignleft inline-edit-or\">\n\t\t\t\t\t\t\t{}\t\t\t\t\t\t</span>\n\t\t\t\t\t\t<label class=\"alignleft inline-edit-private\">\n\t\t\t\t\t\t\t<input type=\"checkbox\" name=\"keep_private\" value=\"private\" />\n\t\t\t\t\t\t\t<span class=\"checkbox-title\">{}</span>\n\t\t\t\t\t\t</label>\n\t\t\t\t\t</div>\n\n\t\t\t\t",
                    __(ctx, "Password"),
                    __(ctx, "&ndash;OR&ndash;"),
                    __(ctx, "Private")
                ));
            }
            e(ctx, "\n\t\t\t\t</div>\n\t\t\t</fieldset>\n\n\t\t\t");
            if !hier.is_empty() && !bulk {
                e(ctx, "\n\t\t\t\t<fieldset class=\"inline-edit-col-center inline-edit-categories\">\n\t\t\t\t\t<div class=\"inline-edit-col\">\n\n\t\t\t\t\t");
                for t in &hier {
                    let name = if t.name == "category" { "post_category[]".to_string() } else { format!("tax_input[{}][]", esc_attr(ctx, &t.name)) };
                    e(ctx, &format!(
                        "\n\t\t\t\t\t\t<span class=\"title inline-edit-categories-label\">{}</span>\n\t\t\t\t\t\t<input type=\"hidden\" name=\"{name}\" value=\"0\" />\n\t\t\t\t\t\t<ul class=\"cat-checklist {}-checklist\">\n\t\t\t\t\t\t\t",
                        esc_html(ctx, &t.labels.get("name").cloned().unwrap_or_default()),
                        esc_attr(ctx, &t.name)
                    ));
                    e(ctx, &wp_terms_checklist(ctx, 0, &json!({"taxonomy": t.name})));
                    e(ctx, "\t\t\t\t\t\t</ul>\n\n\t\t\t\t\t");
                }
                e(ctx, "\n\t\t\t\t\t</div>\n\t\t\t\t</fieldset>\n\n\t\t\t");
            }
            e(ctx, "\n\t\t\t<fieldset class=\"inline-edit-col-right\">\n\t\t\t\t<div class=\"inline-edit-col\">\n\n\t\t\t\t");
            if supports("author") && bulk {
                e(ctx, &authors_dropdown);
            }
            e(ctx, "\n\t\t\t\t");
            if supports("page-attributes") {
                e(ctx, "\n\t\t\t\t\t");
                if p.hierarchical {
                    e(ctx, &format!("\n\t\t\t\t\t\t<label>\n\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t", __(ctx, "Parent")));
                    let mut dropdown_args = json!({
                        "post_type": p.name,
                        "selected": post.post_parent,
                        "name": "post_parent",
                        "show_option_none": __(ctx, "Main Page (no parent)"),
                        "option_none_value": 0,
                        "sort_column": "menu_order, post_title",
                    });
                    if bulk {
                        dropdown_args["show_option_no_change"] = json!(__(ctx, "&mdash; No Change &mdash;"));
                        dropdown_args["id"] = json!("bulk_edit_post_parent");
                    }
                    let dropdown_args = apply_filters(ctx, "quick_edit_dropdown_pages_args", dropdown_args, &[json!(bulk)]);
                    rf_query::post_template::wp_dropdown_pages(ctx, &dropdown_args);
                    e(ctx, "\t\t\t\t\t\t</label>\n\n\t\t\t\t\t");
                }
                e(ctx, "\n\t\t\t\t\t");
                if !bulk {
                    e(ctx, &format!(
                        "\n\t\t\t\t\t\t<label>\n\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t<span class=\"input-text-wrap\"><input type=\"text\" name=\"menu_order\" class=\"inline-edit-menu-order-input\" value=\"{}\" /></span>\n\t\t\t\t\t\t</label>\n\n\t\t\t\t\t",
                        __(ctx, "Order"),
                        post.menu_order
                    ));
                }
                e(ctx, "\n\t\t\t\t");
            }
            e(ctx, "\n\t\t\t\t");
            if !crate::post_helpers::get_page_templates(ctx, None, &pt).is_empty() {
                e(ctx, &format!("\n\t\t\t\t\t<label>\n\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t<select name=\"page_template\">\n\t\t\t\t\t\t\t", __(ctx, "Template")));
                if bulk {
                    e(ctx, &format!("\t\t\t\t\t\t\t<option value=\"-1\">{}</option>\n\t\t\t\t\t\t\t", __(ctx, "&mdash; No Change &mdash;")));
                }
                let default_title = apply_filters_str(ctx, "default_page_template_title", __(ctx, "Default template"), &[json!("quick-edit")]);
                e(ctx, &format!("\t\t\t\t\t\t\t\t\t\t\t\t\t\t<option value=\"default\">{}</option>\n\t\t\t\t\t\t\t", esc_html(ctx, &default_title)));
                e(ctx, &page_template_dropdown(ctx, "", &pt));
                e(ctx, "\t\t\t\t\t\t</select>\n\t\t\t\t\t</label>\n\n\t\t\t\t");
            }
            e(ctx, "\n\t\t\t\t");
            if !flat.is_empty() && !bulk {
                e(ctx, "\n\t\t\t\t\t");
                for t in &flat {
                    e(ctx, "\n\t\t\t\t\t\t");
                    if can(ctx, &t.cap.get("assign_terms").cloned().unwrap_or_default()) {
                        let tn = esc_attr(ctx, &t.name);
                        e(ctx, &format!(
                            "\t\t\t\t\t\t\t\t\t\t\t\t\t\t<div class=\"inline-edit-tags-wrap\">\n\t\t\t\t\t\t\t<label class=\"inline-edit-tags\">\n\t\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t\t<textarea data-wp-taxonomy=\"{tn}\" cols=\"22\" rows=\"1\" name=\"tax_input[{tn}]\" class=\"tax_input_{tn}\" aria-describedby=\"inline-edit-{tn}-desc\"></textarea>\n\t\t\t\t\t\t\t</label>\n\t\t\t\t\t\t\t<p class=\"howto\" id=\"inline-edit-{tn}-desc\">{}</p>\n\t\t\t\t\t\t\t</div>\n\t\t\t\t\t\t",
                            esc_html(ctx, &t.labels.get("name").cloned().unwrap_or_default()),
                            esc_html(ctx, &t.labels.get("separate_items_with_commas").cloned().unwrap_or_default())
                        ));
                    }
                    e(ctx, "\n\t\t\t\t\t");
                }
                e(ctx, "\n\t\t\t\t");
            }
            e(ctx, "\n\t\t\t\t");
            if supports("comments") || supports("trackbacks") {
                e(ctx, "\n\t\t\t\t\t");
                e(ctx, "\n\t\t\t\t\t\t<div class=\"inline-edit-group wp-clearfix\">\n\n\t\t\t\t\t\t");
                if bulk {
                    if supports("comments") {
                        e(ctx, &format!(
                            "\n\t\t\t\t\t\t\t<label class=\"alignleft\">\n\t\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t\t<select name=\"comment_status\">\n\t\t\t\t\t\t\t\t\t<option value=\"\">{}</option>\n\t\t\t\t\t\t\t\t\t<option value=\"open\">{}</option>\n\t\t\t\t\t\t\t\t\t<option value=\"closed\">{}</option>\n\t\t\t\t\t\t\t\t</select>\n\t\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t",
                            __(ctx, "Comments"), __(ctx, "&mdash; No Change &mdash;"), __(ctx, "Allow"), __(ctx, "Do not allow")
                        ));
                    }
                    e(ctx, "\n\t\t\t\t\t\t");
                    if supports("trackbacks") {
                        e(ctx, &format!(
                            "\n\t\t\t\t\t\t\t<label class=\"alignright\">\n\t\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t\t<select name=\"ping_status\">\n\t\t\t\t\t\t\t\t\t<option value=\"\">{}</option>\n\t\t\t\t\t\t\t\t\t<option value=\"open\">{}</option>\n\t\t\t\t\t\t\t\t\t<option value=\"closed\">{}</option>\n\t\t\t\t\t\t\t\t</select>\n\t\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t",
                            __(ctx, "Pings"), __(ctx, "&mdash; No Change &mdash;"), __(ctx, "Allow"), __(ctx, "Do not allow")
                        ));
                    }
                } else {
                    if supports("comments") {
                        e(ctx, &format!(
                            "\n\t\t\t\t\t\t\t<label class=\"alignleft\">\n\t\t\t\t\t\t\t\t<input type=\"checkbox\" name=\"comment_status\" value=\"open\" />\n\t\t\t\t\t\t\t\t<span class=\"checkbox-title\">{}</span>\n\t\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t",
                            __(ctx, "Allow Comments")
                        ));
                    }
                    e(ctx, "\n\t\t\t\t\t\t");
                    if supports("trackbacks") {
                        e(ctx, &format!(
                            "\n\t\t\t\t\t\t\t<label class=\"alignleft\">\n\t\t\t\t\t\t\t\t<input type=\"checkbox\" name=\"ping_status\" value=\"open\" />\n\t\t\t\t\t\t\t\t<span class=\"checkbox-title\">{}</span>\n\t\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t",
                            __(ctx, "Allow Pings")
                        ));
                    }
                }
                e(ctx, "\n\t\t\t\t\t\t</div>\n\n\t\t\t\t\t");
                e(ctx, "\n\t\t\t\t");
            }
            e(ctx, &format!(
                "\n\t\t\t\t\t<div class=\"inline-edit-group wp-clearfix\">\n\n\t\t\t\t\t\t<label class=\"inline-edit-status alignleft\">\n\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t<select name=\"_status\">\n\t\t\t\t\t\t\t\t",
                __(ctx, "Status")
            ));
            let mut statuses: IndexMap<String, String> = IndexMap::new();
            if bulk {
                statuses.insert("-1".into(), __(ctx, "&mdash; No Change &mdash;"));
            }
            if can_publish {
                statuses.insert("publish".into(), __(ctx, "Published"));
                statuses.insert("future".into(), __(ctx, "Scheduled"));
                if bulk {
                    statuses.insert("private".into(), __(ctx, "Private"));
                }
            }
            statuses.insert("pending".into(), __(ctx, "Pending Review"));
            statuses.insert("draft".into(), __(ctx, "Draft"));
            if has_filter(ctx, "quick_edit_statuses") {
                let v = Value::Object(statuses.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
                statuses = rf_admin::screen::value_to_str_map(&apply_filters(ctx, "quick_edit_statuses", v, &[json!(pt), json!(bulk), json!(can_publish)]));
            }
            for (k, v) in &statuses {
                e(ctx, &format!("\t\t\t\t\t\t\t\t\t<option value=\"{}\">{}</option>\n\t\t\t\t\t\t\t\t\t", esc_attr(ctx, k), esc_attr(ctx, v)));
            }
            e(ctx, "\t\t\t\t\t\t\t</select>\n\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t");
            if pt == "post" && can_publish && can(ctx, &cap(&p, "edit_others_posts")) {
                e(ctx, "\n\t\t\t\t\t\t\t");
                if bulk {
                    e(ctx, &format!(
                        "\n\t\t\t\t\t\t\t\t<label class=\"alignright\">\n\t\t\t\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t\t\t\t<select name=\"sticky\">\n\t\t\t\t\t\t\t\t\t\t<option value=\"-1\">{}</option>\n\t\t\t\t\t\t\t\t\t\t<option value=\"sticky\">{}</option>\n\t\t\t\t\t\t\t\t\t\t<option value=\"unsticky\">{}</option>\n\t\t\t\t\t\t\t\t\t</select>\n\t\t\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t\t",
                        __(ctx, "Sticky"), __(ctx, "&mdash; No Change &mdash;"), __(ctx, "Sticky"), __(ctx, "Not Sticky")
                    ));
                } else {
                    e(ctx, &format!(
                        "\n\t\t\t\t\t\t\t\t<label class=\"alignleft\">\n\t\t\t\t\t\t\t\t\t<input type=\"checkbox\" name=\"sticky\" value=\"sticky\" />\n\t\t\t\t\t\t\t\t\t<span class=\"checkbox-title\">{}</span>\n\t\t\t\t\t\t\t\t</label>\n\n\t\t\t\t\t\t\t",
                        __(ctx, "Make this post sticky")
                    ));
                }
                e(ctx, "\n\t\t\t\t\t\t");
            }
            e(ctx, "\n\t\t\t\t\t</div>\n\n\t\t\t\t");
            if bulk && rf_theme::supports::current_theme_supports(ctx, "post-formats", &[]) && supports("post-formats") {
                let formats = rf_theme::supports::get_theme_support(ctx, "post-formats");
                e(ctx, &format!(
                    "\t\t\t\t\t\n\t\t\t\t\t<label class=\"alignleft\">\n\t\t\t\t\t\t<span class=\"title\">{}</span>\n\t\t\t\t\t\t<select name=\"post_format\">\n\t\t\t\t\t\t\t<option value=\"-1\">{}</option>\n\t\t\t\t\t\t\t<option value=\"0\">{}</option>\n\t\t\t\t\t\t\t",
                    _x(ctx, "Format", "post format"),
                    __(ctx, "&mdash; No Change &mdash;"),
                    rf_models::posts::formats::get_post_format_string_i18n(ctx, "standard")
                ));
                if let Some(Value::Array(list)) = formats.get(0).cloned().or_else(|| formats.get("0").cloned()) {
                    e(ctx, "\t\t\t\t\t\t\t\t");
                    for f in list {
                        let f = to_php_string(&f);
                        e(ctx, &format!(
                            "\t\t\t\t\t\t\t\t\t<option value=\"{}\">{}</option>\n\t\t\t\t\t\t\t\t",
                            esc_attr(ctx, &f),
                            esc_html(ctx, &rf_models::posts::formats::get_post_format_string_i18n(ctx, &f))
                        ));
                    }
                    e(ctx, "\t\t\t\t\t\t\t");
                }
                e(ctx, "\t\t\t\t\t\t</select>\n\t\t\t\t\t</label>\n\n\t\t\t\t");
            }
            e(ctx, "\n\t\t\t\t</div>\n\t\t\t</fieldset>\n\n\t\t\t");
            let info = self.get_column_info(ctx);
            for col in info.columns.keys() {
                if core_columns.contains(&col.as_str()) {
                    continue;
                }
                if bulk {
                    do_action(ctx, "bulk_edit_custom_box", &[json!(col), json!(pt)]);
                } else {
                    do_action(ctx, "quick_edit_custom_box", &[json!(col), json!(pt), json!("")]);
                }
            }
            e(ctx, "\n\t\t\t<div class=\"submit inline-edit-save\">\n\t\t\t\t");
            if !bulk {
                e(ctx, "\t\t\t\t\t");
                e(ctx, &wp_nonce_field(ctx, "inlineeditnonce", "_inline_edit", false));
                e(ctx, &format!("\t\t\t\t\t<button type=\"button\" class=\"button button-primary save\">{}</button>\n\t\t\t\t", __(ctx, "Update")));
            } else {
                e(ctx, "\t\t\t\t\t");
                rf_admin::template::submit_button(ctx, &__(ctx, "Update"), "primary", "bulk_edit", false, None);
                e(ctx, "\t\t\t\t");
            }
            e(ctx, &format!("\n\t\t\t\t<button type=\"button\" class=\"button cancel\">{}</button>\n\n\t\t\t\t", __(ctx, "Cancel")));
            if !bulk {
                e(ctx, "\t\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t");
            }
            e(ctx, &format!(
                "\n\t\t\t\t<input type=\"hidden\" name=\"post_view\" value=\"{}\" />\n\t\t\t\t<input type=\"hidden\" name=\"screen\" value=\"{}\" />\n\t\t\t\t",
                esc_attr(ctx, m),
                esc_attr(ctx, &screen_id)
            ));
            if !bulk && !supports("author") {
                e(ctx, &format!("\t\t\t\t\t<input type=\"hidden\" name=\"post_author\" value=\"{}\" />\n\t\t\t\t", esc_attr(ctx, &if post.id == 0 { String::new() } else { post.post_author.to_string() })));
            }
            e(ctx, "\n\t\t\t\t");
            rf_admin::template::wp_admin_notice(
                ctx,
                "<p class=\"error\"></p>",
                &rf_admin::template::NoticeArgs {
                    kind: "error".into(),
                    additional_classes: vec!["notice-alt".into(), "inline".into(), "hidden".into()],
                    paragraph_wrap: false,
                    ..Default::default()
                },
            );
            e(ctx, "\t\t\t</div>\n\t\t</div> <!-- end of .inline-edit-wrapper -->\n\n\t\t\t</td></tr>\n\n\t\t\t");
        }
        e(ctx, "\t\t</tbody></table>\n\t\t</form>\n\t\t");
        Ok(())
    }
}

/// `_page_rows()`.
fn page_rows(
    ctx: &Ctx,
    children: &mut IndexMap<u64, Vec<(u64, u64)>>,
    count: &mut i64,
    parent_page: u64,
    level: i64,
    pagenum: i64,
    per_page: i64,
    to_display: &mut IndexMap<u64, i64>,
) {
    let Some(list) = children.get(&parent_page).cloned() else { return };
    let start = (pagenum - 1) * per_page;
    let end = start + per_page;
    for (id, parent) in list {
        if *count >= end {
            break;
        }
        if *count == start && parent > 0 {
            let mut my_parents: Vec<Post> = Vec::new();
            let mut my_parent = parent;
            while my_parent > 0 {
                let Some(pp) = get_post(ctx, my_parent) else { break };
                let next = pp.post_parent;
                my_parents.push(pp);
                if next == 0 {
                    break;
                }
                my_parent = next;
            }
            let mut num = my_parents.len() as i64;
            while let Some(pp) = my_parents.pop() {
                to_display.insert(pp.id, level - num);
                num -= 1;
            }
        }
        if *count >= start {
            to_display.insert(id, level);
        }
        *count += 1;
        page_rows(ctx, children, count, id, level + 1, pagenum, per_page, to_display);
    }
    children.shift_remove(&parent_page);
}

impl ListTable for WpPostsListTable {
    fn base(&self) -> &ListTableBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ListTableBase {
        &mut self.base
    }

    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String> {
        let pt = self.post_type.clone();
        let mut cols: IndexMap<String, String> = IndexMap::new();
        cols.insert("cb".into(), "<input type=\"checkbox\" />".into());
        cols.insert("title".into(), _x(ctx, "Title", "column name"));
        if rf_models::post_types::post_type_supports(ctx, &pt, "author") {
            cols.insert("author".into(), __(ctx, "Author"));
        }
        let mut taxonomies: Vec<String> = rf_models::taxonomies::get_object_taxonomies(ctx, &[&pt])
            .into_iter()
            .filter(|t| rf_models::taxonomies::get_taxonomy(ctx, t).is_some_and(|t| t.show_admin_column))
            .collect();
        let tag = format!("manage_taxonomies_for_{pt}_columns");
        if has_filter(ctx, &tag) {
            let v = apply_filters(ctx, &tag, json!(taxonomies), &[json!(pt)]);
            taxonomies = rf_admin::screen::value_to_str_list(&v);
        }
        for t in taxonomies.iter().filter(|t| rf_models::taxonomies::taxonomy_exists(ctx, t)) {
            let key = match t.as_str() {
                "category" => "categories".to_string(),
                "post_tag" => "tags".to_string(),
                _ => format!("taxonomy-{t}"),
            };
            let name = rf_models::taxonomies::get_taxonomy(ctx, t).and_then(|t| t.labels.get("name").cloned()).unwrap_or_default();
            cols.insert(key, name);
        }
        let post_status = req(ctx, "post_status").filter(|s| !s.is_empty() && s != "0").unwrap_or_else(|| "all".into());
        if rf_models::post_types::post_type_supports(ctx, &pt, "comments") && !["pending", "draft", "future"].contains(&post_status.as_str()) {
            cols.insert(
                "comments".into(),
                format!(
                    "<span class=\"vers comment-grey-bubble\" title=\"{}\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">{}</span>",
                    esc_attr__(ctx, "Comments"),
                    __(ctx, "Comments")
                ),
            );
        }
        cols.insert("date".into(), __(ctx, "Date"));
        let mut v = Value::Object(cols.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        if pt == "page" {
            v = apply_filters(ctx, "manage_pages_columns", v, &[]);
        } else {
            v = apply_filters(ctx, "manage_posts_columns", v, &[json!(pt)]);
        }
        v = apply_filters(ctx, &format!("manage_{pt}_posts_columns"), v, &[]);
        rf_admin::screen::value_to_str_map(&v)
    }

    fn has_items(&self) -> bool {
        self.has_items_cache
    }

    fn display_rows(&mut self, ctx: &Ctx) {
        let posts = rf_query::the_main_query(ctx).posts();
        if !has_filter_id(ctx, "the_title", "esc_html") {
            rf_core::hooks::add_filter(ctx, "the_title", "esc_html", 10, |ctx, v, _| json!(esc_html(ctx, &to_php_string(&v))));
        }
        if self.hierarchical_display {
            let per_page = crate::state::state(ctx).per_page;
            let pagenum = self.get_pagenum(ctx);
            self.display_rows_hierarchical(ctx, &posts, pagenum, per_page);
        } else {
            self.display_rows_flat(ctx, &posts, 0);
        }
    }

    fn get_sortable_columns(&self, ctx: &Ctx) -> Value {
        if self.post_type == "page" {
            let tot = if get_var(ctx, "orderby").is_some() { __(ctx, "Table ordered by Title.") } else { __(ctx, "Table ordered by Hierarchical Menu Order and Title.") };
            json!({
                "title": ["title", false, __(ctx, "Title"), tot, "asc"],
                "parent": ["parent", false],
                "comments": ["comment_count", false, __(ctx, "Comments"), __(ctx, "Table ordered by Comments.")],
                "date": ["date", true, __(ctx, "Date"), __(ctx, "Table ordered by Date.")],
            })
        } else {
            json!({
                "title": ["title", false, __(ctx, "Title"), __(ctx, "Table ordered by Title.")],
                "parent": ["parent", false],
                "comments": ["comment_count", false, __(ctx, "Comments"), __(ctx, "Table ordered by Comments.")],
                "date": ["date", true, __(ctx, "Date"), __(ctx, "Table ordered by Date."), "desc"],
            })
        }
    }

    fn get_bulk_actions(&self, ctx: &Ctx) -> Value {
        let mut actions = rf_core::Map::new();
        let Some(p) = pto(ctx, &self.post_type) else { return Value::Object(actions) };
        if can(ctx, &cap(&p, "edit_posts")) {
            if self.is_trash {
                actions.insert("untrash".into(), json!(__(ctx, "Restore")));
            } else {
                actions.insert("edit".into(), json!(_x(ctx, "Bulk edit", "verb")));
            }
        }
        if can(ctx, &cap(&p, "delete_posts")) {
            if self.is_trash || empty_trash_days(ctx) == 0 {
                actions.insert("delete".into(), json!(__(ctx, "Delete permanently")));
            } else {
                actions.insert("trash".into(), json!(__(ctx, "Move to Trash")));
            }
        }
        Value::Object(actions)
    }

    fn get_views(&self, ctx: &Ctx) -> IndexMap<String, String> {
        let pt = self.post_type.clone();
        let avail = crate::state::state(ctx).avail_post_stati;
        let num_posts = rf_models::posts::counts::wp_count_posts(ctx, &pt, "readable").unwrap_or(json!({}));
        let n = |k: &str| num_posts.get(k).map(value_intval).unwrap_or(0);
        let mut total_posts: i64 = num_posts.as_object().map(|m| m.values().map(value_intval).sum()).unwrap_or(0);
        let uid = current_user_id(ctx) as i64;
        let mut all_args: Vec<(&str, String)> = vec![("post_type", pt.clone())];
        for s in rf_models::post_types::get_post_stati(ctx, &json!({"show_in_admin_all_list": false}), "and") {
            total_posts -= n(&s);
        }
        let author_is_me = get_var(ctx, "author").is_some_and(|a| value_intval(&a) == uid);
        // PHP sets `$class = 'current'` for "Mine" and resets it before the "All" link.
        let class = String::new();
        let mut mine: Option<(String, String, String, bool)> = None;
        if self.user_posts_count > 0 && self.user_posts_count != total_posts {
            let url = esc_url(ctx, &add_query_arg(&[("post_type", Some(&pt)), ("author", Some(&uid.to_string()))], "edit.php"));
            let label = sprintf(
                &_nx(ctx, "Mine <span class=\"count\">(%s)</span>", "Mine <span class=\"count\">(%s)</span>", self.user_posts_count, "posts"),
                &[&number_format_i18n(ctx, self.user_posts_count)],
            );
            mine = Some(("mine".into(), url, label, author_is_me));
            all_args.push(("all_posts", "1".into()));
        }
        let all_label = sprintf(
            &_nx(ctx, "All <span class=\"count\">(%s)</span>", "All <span class=\"count\">(%s)</span>", total_posts, "posts"),
            &[&number_format_i18n(ctx, total_posts)],
        );
        let a: Vec<(&str, Option<&str>)> = all_args.iter().map(|(k, v)| (*k, Some(v.as_str()))).collect();
        let mut links: Vec<(String, String, String, bool)> = vec![(
            "all".into(),
            esc_url(ctx, &add_query_arg(&a, "edit.php")),
            all_label,
            class.is_empty() && (self.is_base_request(ctx) || req_isset(ctx, "all_posts")),
        )];
        if let Some(m) = mine {
            links.push(m);
        }
        let cur_status = req(ctx, "post_status");
        for status in rf_models::post_types::get_post_stati_objects(ctx, &json!({"show_in_admin_status_list": true}), "and") {
            let name = status.name.clone();
            if !avail.contains(&name) || n(&name) == 0 {
                continue;
            }
            let nooped = rf_l10n::NoopedPlural { singular: status.label_count.0.clone(), plural: status.label_count.1.clone(), context: None, domain: None };
            let label = sprintf(&rf_l10n::translate_nooped_plural(ctx, &nooped, n(&name), "default"), &[&number_format_i18n(ctx, n(&name))]);
            links.push((
                name.clone(),
                esc_url(ctx, &add_query_arg(&[("post_status", Some(&name)), ("post_type", Some(&pt))], "edit.php")),
                label,
                cur_status.as_deref() == Some(name.as_str()),
            ));
        }
        if self.sticky_posts_count > 0 {
            let label = sprintf(
                &_nx(ctx, "Sticky <span class=\"count\">(%s)</span>", "Sticky <span class=\"count\">(%s)</span>", self.sticky_posts_count, "posts"),
                &[&number_format_i18n(ctx, self.sticky_posts_count)],
            );
            let link = (
                "sticky".to_string(),
                esc_url(ctx, &add_query_arg(&[("post_type", Some(&pt)), ("show_sticky", Some("1"))], "edit.php")),
                label,
                req_nonempty(ctx, "show_sticky"),
            );
            let key = if links.iter().any(|l| l.0 == "publish") { "publish" } else { "all" };
            let split = links.iter().position(|l| l.0 == key).map(|i| i + 1).unwrap_or(0);
            links.insert(split, link);
        }
        rf_admin::list_table::get_views_links(ctx, &links)
    }

    fn no_items(&self, ctx: &Ctx) {
        let p = pto(ctx, &self.post_type);
        let key = if req(ctx, "post_status").as_deref() == Some("trash") { "not_found_in_trash" } else { "not_found" };
        e(ctx, &p.map(|p| label(&p, key)).unwrap_or_default());
    }

    fn extra_tablenav(&mut self, ctx: &Ctx, which: &str) {
        e(ctx, "\t\t<div class=\"alignleft actions\">\n\t\t");
        if which == "top" {
            let output = ctx.capture(|| {
                let _ = months_dropdown(ctx, &self.post_type);
                self.categories_dropdown(ctx);
                self.formats_dropdown(ctx);
                do_action(ctx, "restrict_manage_posts", &[json!(self.post_type), json!(which)]);
            });
            if !output.is_empty() {
                e(ctx, &output);
                e(ctx, &rf_admin::template::get_submit_button_attrs(ctx, &__(ctx, "Filter"), "compact", "filter_action", false, &[("id", "post-query-submit")]));
            }
        }
        if self.is_trash
            && self.has_items()
            && pto(ctx, &self.post_type).is_some_and(|p| can(ctx, &cap(&p, "edit_others_posts")))
        {
            rf_admin::template::submit_button(ctx, &__(ctx, "Empty Trash"), "apply", "delete_all", false, None);
        }
        e(ctx, "\t\t</div>\n\t\t");
        do_action(ctx, "manage_posts_extra_tablenav", &[json!(which)]);
    }

    fn get_default_primary_column_name(&self, _ctx: &Ctx) -> String {
        "title".into()
    }

    fn get_table_classes(&self, ctx: &Ctx) -> Vec<String> {
        vec![
            "widefat".into(),
            "fixed".into(),
            "striped".into(),
            esc_attr(ctx, &format!("table-view-{}", mode(ctx))),
            if rf_models::post_types::is_post_type_hierarchical(ctx, &self.post_type) { "pages".into() } else { "posts".into() },
        ]
    }

    fn current_action(&self, ctx: &Ctx) -> Option<String> {
        if req_isset(ctx, "delete_all") || req_isset(ctx, "delete_all2") {
            return Some("delete_all".into());
        }
        rf_admin::list_table::base_current_action(ctx)
    }
}

/// Whether `tag` has a callback registered under `id`.
fn has_filter_id(ctx: &Ctx, tag: &str, id: &str) -> bool {
    rf_core::hooks::get_callback(ctx, tag, id).is_some()
}
