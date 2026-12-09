//! `WP_Media_List_Table` and the list mode of `upload.php`.

use crate::posts_list::{months_dropdown, view_switcher};
use crate::util::*;
use indexmap::IndexMap;
use rf_admin::bootstrap::{finish, redirect_exit};
use rf_admin::header::{admin_footer, admin_header};
use rf_admin::list_table::{Cell, ListTable, ListTableBase, row_actions};
use rf_admin::screen::{HelpTab, get_current_screen};
use rf_admin::template::{NoticeArgs, wp_admin_notice};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::add_query_arg;
use rf_core::{Ctx, Map, Response, RfResult, Value, json};
use rf_models::types::Post;
use std::collections::HashMap;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

fn media_trash(ctx: &Ctx) -> bool {
    ctx.constant("MEDIA_TRASH").is_some_and(|v| truthy(&v))
}

/// `get_available_post_mime_types( $type )`.
pub fn get_available_post_mime_types(ctx: &Ctx, post_type: &str) -> RfResult<Vec<String>> {
    let pre = apply_filters(ctx, "pre_get_available_post_mime_types", Value::Null, &[json!(post_type)]);
    if let Value::Array(a) = pre {
        return Ok(a.iter().map(to_php_string).collect());
    }
    let sql = format!("SELECT DISTINCT post_mime_type FROM {}posts WHERE post_type = ?", ctx.db().prefix);
    let v = ctx.db().get_col(&sql, (post_type.to_string(),))?;
    Ok(v.into_iter().filter(|s| !s.is_empty()).collect())
}

/// `WP_Media_List_Table`.
pub struct WpMediaListTable {
    pub base: ListTableBase,
    detached: bool,
    is_trash: bool,
    post_mime_types: Value,
    avail_post_mime_types: Vec<String>,
    comment_pending_count: HashMap<u64, i64>,
    has_items_cache: bool,
}

impl WpMediaListTable {
    /// `new WP_Media_List_Table()`.
    pub fn new(ctx: &Ctx) -> Self {
        let detached = req(ctx, "attachment-filter").as_deref() == Some("detached");
        let mut t = WpMediaListTable {
            base: ListTableBase::new(ctx, "media", "", false, None, IndexMap::new()),
            detached,
            is_trash: false,
            post_mime_types: json!({}),
            avail_post_mime_types: Vec::new(),
            comment_pending_count: HashMap::new(),
            has_items_cache: false,
        };
        let mut modes = IndexMap::new();
        modes.insert("list".to_string(), __(ctx, "List view"));
        modes.insert("grid".to_string(), __(ctx, "Grid view"));
        t.base.modes = modes;
        let cols = t.get_columns(ctx);
        let id = t.base.screen_id();
        let cols_v = Value::Object(cols.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        rf_core::hooks::remove_filter(ctx, &format!("manage_{id}_columns"), "WP_List_Table::get_columns", Some(0));
        rf_core::hooks::add_filter(ctx, &format!("manage_{id}_columns"), "WP_List_Table::get_columns", 0, move |_, _, _| cols_v.clone());
        t
    }

    /// `prepare_items()`.
    pub fn prepare_items(&mut self, ctx: &Ctx) -> RfResult<()> {
        let q = crate::edit_screen::request_map(ctx);
        let qv = crate::media_screens::wp_edit_attachments_query_vars(ctx, q);
        crate::post_helpers::wp(ctx, &Value::Object(qv))?;
        self.post_mime_types = rf_models::posts::counts::get_post_mime_types(ctx);
        self.avail_post_mime_types = get_available_post_mime_types(ctx, "attachment")?;
        self.is_trash = req(ctx, "attachment-filter").as_deref() == Some("trash");
        let q = rf_query::the_main_query(ctx);
        let per_page = value_intval(q.data().query_vars.get("posts_per_page").unwrap_or(&Value::Null));
        let found = q.found_posts() as i64;
        let pages = q.max_num_pages() as i64;
        self.has_items_cache = q.post_count() > 0;
        self.set_pagination_args(ctx, found, per_page, Some(pages))?;
        Ok(())
    }

    fn column_title(&self, ctx: &Ctx, post: &Post) -> RfResult<String> {
        let mime = post.post_mime_type.split('/').next().unwrap_or_default().to_string();
        let mut attachment_id = post.id;
        if let Some(t) = rf_models::attachments::get_post_thumbnail_id(ctx, post.id)?.filter(|t| *t > 0) {
            attachment_id = t as u64;
        }
        let title = crate::post_helpers::draft_or_post_title(ctx, Some(post));
        let thumb = rf_media::img::wp_get_attachment_image(ctx, attachment_id, &rf_models::attachments::ImageSize::Dims(60, 60), true, &json!({"alt": ""}))?;
        let (mut ls, mut le) = (String::new(), String::new());
        if can_id(ctx, "edit_post", post.id) && !self.is_trash {
            ls = format!("<a href=\"{}\">", get_edit_post_link(ctx, post.id, "display").unwrap_or_default());
            le = "</a>".into();
        }
        let class = if thumb.is_empty() { "" } else { " class=\"has-media-icon\"" };
        let mut out = format!("\t\t<strong{class}>\n\t\t\t{ls}");
        if !thumb.is_empty() {
            out.push_str(&format!(
                "\t\t\t\t<span class=\"media-icon {}\">{thumb}</span>\n\t\t\t\t",
                sanitize_html_class(ctx, &format!("{mime}-icon"), "")
            ));
        }
        out.push_str(&title);
        out.push_str(&le);
        let states = rf_media::js::get_media_states(ctx, post.id);
        if !states.is_empty() {
            out.push_str(" &mdash; ");
            let n = states.len();
            for (i, s) in states.iter().enumerate() {
                let sep = if i + 1 < n { ", " } else { "" };
                out.push_str(&format!("<span class='post-state'>{s}{sep}</span>"));
            }
        }
        let file = rf_models::attachments::get_attached_file(ctx, post.id, false)?.unwrap_or_default();
        out.push_str(&format!(
            "\t\t</strong>\n\t\t<p class=\"filename\">\n\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t{}\t\t\t</span>\n\t\t\t{}\t\t</p>\n\t\t",
            __(ctx, "File name:"),
            esc_html(ctx, &basename(&file, ""))
        ));
        Ok(out)
    }

    fn column_author(&self, ctx: &Ctx) -> String {
        let author = rf_query::author_template::get_the_author(ctx);
        if author.is_empty() {
            return format!("<span aria-hidden=\"true\">&#8212;</span><span class=\"screen-reader-text\">{}</span>", __(ctx, "(no author)"));
        }
        let id = rf_query::author_template::get_the_author_meta(ctx, "ID", 0);
        format!(
            "<a href=\"{}\">{}</a>",
            esc_url(ctx, &add_query_arg(&[("author", Some(&id))], "upload.php")),
            esc_html(ctx, &author)
        )
    }

    fn column_date(&self, ctx: &Ctx, post: &Post) -> String {
        let h_time = if post.post_date == "0000-00-00 00:00:00" {
            __(ctx, "Unpublished")
        } else {
            let time = rf_query::general_template::get_post_timestamp(ctx, Some(post), "date").unwrap_or(0);
            let diff = ctx.time() - time;
            if time != 0 && diff > 0 && diff < 86400 {
                sprintf(&__(ctx, "%s ago"), &[&rf_l10n::human_time_diff(ctx, time, None)])
            } else {
                rf_query::general_template::get_the_time(ctx, &__(ctx, "Y/m/d"), Some(post)).unwrap_or_default()
            }
        };
        to_php_string(&apply_filters(ctx, "media_date_column_time", json!(h_time), &[post.to_value(), json!("date")]))
    }

    fn column_parent(&self, ctx: &Ctx, post: &Post) -> String {
        let can_edit = can_id(ctx, "edit_post", post.id);
        let parent = if post.post_parent > 0 { get_post(ctx, post.post_parent) } else { None };
        let mut out = String::new();
        if let Some(parent) = parent {
            let title = crate::post_helpers::draft_or_post_title(ctx, Some(&parent));
            let pt = rf_models::post_types::get_post_type_object(ctx, &parent.post_type);
            if pt.is_some_and(|p| p.show_ui) && can_id(ctx, "edit_post", parent.id) {
                out.push_str(&format!("<strong><a href=\"{}\">{title}</a></strong>", get_edit_post_link(ctx, parent.id, "display").unwrap_or_default()));
            } else if pt.is_some() && can_id(ctx, "read_post", parent.id) {
                out.push_str(&format!("<strong>{title}</strong>"));
            } else {
                out.push_str(&__(ctx, "(Private post)"));
            }
            if can_edit {
                let nonce = wp_create_nonce(ctx, &format!("bulk-{}", self.base.plural));
                let url = add_query_arg(
                    &[("parent_post_id", Some(&parent.id.to_string())), ("media[]", Some(&post.id.to_string())), ("_wpnonce", Some(&nonce))],
                    "upload.php",
                );
                out.push_str(&format!(
                    "<br /><a href=\"{url}\" class=\"hide-if-no-js detach-from-parent\" aria-label=\"{}\">{}</a>",
                    esc_attr(ctx, &sprintf(&__(ctx, "Detach from &#8220;%s&#8221;"), &[&title])),
                    __(ctx, "Detach")
                ));
            }
        } else {
            out.push_str(&__(ctx, "(Unattached)"));
            out.push_str("\t\t\t");
            if can_edit {
                let title = crate::post_helpers::draft_or_post_title(ctx, None);
                out.push_str(&format!(
                    "<br /><a href=\"#the-list\" onclick=\"findPosts.open( 'media[]', '{}' ); return false;\" class=\"hide-if-no-js aria-button-if-js\" aria-label=\"{}\">{}</a>",
                    post.id,
                    esc_attr(ctx, &sprintf(&__(ctx, "Attach &#8220;%s&#8221; to existing content"), &[&title])),
                    __(ctx, "Attach")
                ));
            }
        }
        out
    }

    fn column_default(&self, ctx: &Ctx, post: &Post, column: &str) -> String {
        let taxonomy = match column {
            "categories" => Some("category".to_string()),
            "tags" => Some("post_tag".to_string()),
            c => c.strip_prefix("taxonomy-").map(str::to_string),
        };
        if let Some(tax) = taxonomy {
            let terms = rf_query::category_template::get_the_terms(ctx, post.id, &tax);
            return match terms {
                Some(terms) if !terms.is_empty() => {
                    let out: Vec<String> = terms
                        .iter()
                        .map(|t| {
                            let url = add_query_arg(&[("taxonomy", Some(&tax)), ("term", Some(&t.slug))], "upload.php");
                            let name = rf_models::terms::sanitize_term_field(ctx, "name", json!(t.name), t.term_id, &tax, "display");
                            format!("<a href=\"{}\">{}</a>", esc_url(ctx, &url), esc_html(ctx, &to_php_string(&name)))
                        })
                        .collect();
                    out.join(&rf_l10n::wp_get_list_item_separator(ctx))
                }
                _ => {
                    let no = rf_models::taxonomies::get_taxonomy(ctx, &tax).and_then(|t| t.labels.get("no_terms").cloned()).unwrap_or_default();
                    format!("<span aria-hidden=\"true\">&#8212;</span><span class=\"screen-reader-text\">{no}</span>")
                }
            };
        }
        ctx.capture(|| do_action(ctx, "manage_media_custom_column", &[json!(column), json!(post.id)]))
    }

    fn get_row_actions(&self, ctx: &Ctx, post: &Post, att_title: &str) -> String {
        let mut a: IndexMap<String, String> = IndexMap::new();
        let empty_trash = empty_trash_days(ctx) != 0;
        let mt = media_trash(ctx);
        if !self.is_trash && can_id(ctx, "edit_post", post.id) {
            a.insert(
                "edit".into(),
                format!(
                    "<a href=\"{}\" aria-label=\"{}\">{}</a>",
                    esc_url(ctx, &get_edit_post_link(ctx, post.id, "display").unwrap_or_default()),
                    esc_attr(ctx, &sprintf(&__(ctx, "Edit &#8220;%s&#8221;"), &[att_title])),
                    __(ctx, "Edit")
                ),
            );
        }
        if can_id(ctx, "delete_post", post.id) {
            let link = |action: &str| esc_url(ctx, &wp_nonce_url(ctx, &format!("post.php?action={action}&amp;post={}", post.id), &format!("{action}-post_{}", post.id)));
            if self.is_trash {
                a.insert(
                    "untrash".into(),
                    format!(
                        "<a href=\"{}\" class=\"submitdelete aria-button-if-js\" aria-label=\"{}\">{}</a>",
                        link("untrash"),
                        esc_attr(ctx, &sprintf(&__(ctx, "Restore &#8220;%s&#8221; from the Trash"), &[att_title])),
                        __(ctx, "Restore")
                    ),
                );
            } else if empty_trash && mt {
                a.insert(
                    "trash".into(),
                    format!(
                        "<a href=\"{}\" class=\"submitdelete aria-button-if-js\" aria-label=\"{}\">{}</a>",
                        link("trash"),
                        esc_attr(ctx, &sprintf(&__(ctx, "Move &#8220;%s&#8221; to the Trash"), &[att_title])),
                        _x(ctx, "Trash", "verb")
                    ),
                );
            }
            if self.is_trash || !empty_trash || !mt {
                let confirm = if !self.is_trash && !mt { " onclick='return showNotice.warn();'" } else { "" };
                a.insert(
                    "delete".into(),
                    format!(
                        "<a href=\"{}\" class=\"submitdelete aria-button-if-js\"{confirm} aria-label=\"{}\">{}</a>",
                        link("delete"),
                        esc_attr(ctx, &sprintf(&__(ctx, "Delete &#8220;%s&#8221; permanently"), &[att_title])),
                        __(ctx, "Delete Permanently")
                    ),
                );
            }
        }
        let url = rf_models::attachments::wp_get_attachment_url(ctx, post.id).ok().flatten();
        if !self.is_trash {
            let permalink = get_permalink(ctx, post.id);
            if !permalink.is_empty() {
                a.insert(
                    "view".into(),
                    format!(
                        "<a href=\"{}\" aria-label=\"{}\" rel=\"bookmark\">{}</a>",
                        esc_url(ctx, &permalink),
                        esc_attr(ctx, &sprintf(&__(ctx, "View &#8220;%s&#8221;"), &[att_title])),
                        __(ctx, "View")
                    ),
                );
            }
            if let Some(u) = &url {
                a.insert(
                    "copy".into(),
                    format!(
                        "<span class=\"copy-to-clipboard-container\"><button type=\"button\" class=\"button-link copy-attachment-url media-library\" data-clipboard-text=\"{}\" aria-label=\"{}\">{}</button><span class=\"success hidden\" aria-hidden=\"true\">{}</span></span>",
                        esc_url(ctx, u),
                        esc_attr(ctx, &sprintf(&__(ctx, "Copy &#8220;%s&#8221; URL to clipboard"), &[att_title])),
                        __(ctx, "Copy URL"),
                        __(ctx, "Copied!")
                    ),
                );
            }
        }
        if let Some(u) = &url {
            a.insert(
                "download".into(),
                format!(
                    "<a href=\"{}\" aria-label=\"{}\" download>{}</a>",
                    esc_url(ctx, u),
                    esc_attr(ctx, &sprintf(&__(ctx, "Download &#8220;%s&#8221;"), &[att_title])),
                    __(ctx, "Download file")
                ),
            );
        }
        if self.detached && can_id(ctx, "edit_post", post.id) {
            a.insert(
                "attach".into(),
                format!(
                    "<a href=\"#the-list\" onclick=\"findPosts.open( 'media[]', '{}' ); return false;\" class=\"hide-if-no-js aria-button-if-js\" aria-label=\"{}\">{}</a>",
                    post.id,
                    esc_attr(ctx, &sprintf(&__(ctx, "Attach &#8220;%s&#8221; to existing content"), &[att_title])),
                    __(ctx, "Attach")
                ),
            );
        }
        let v = apply_filters(
            ctx,
            "media_row_actions",
            Value::Object(a.into_iter().map(|(k, v)| (k, json!(v))).collect()),
            &[post.to_value(), json!(self.detached)],
        );
        let actions: IndexMap<String, String> = v.as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), to_php_string(v))).collect()).unwrap_or_default();
        row_actions(ctx, &actions, false)
    }

    /// `views()` (the filter bar with the view switcher, type filter and search form).
    pub fn media_views(&mut self, ctx: &Ctx) -> RfResult<()> {
        let views = self.get_views(ctx);
        rf_admin::screen::render_screen_reader_content(ctx, &self.base.screen, "heading_views", "h2");
        e(ctx, "\t\t<div class=\"wp-filter\">\n\t\t\t<div class=\"filter-items\">\n\t\t\t\t");
        view_switcher(ctx, &self.base.modes, "list");
        e(ctx, &format!(
            "\n\t\t\t\t<label for=\"attachment-filter\" class=\"screen-reader-text\">\n\t\t\t\t\t{}\t\t\t\t</label>\n\t\t\t\t<select class=\"attachment-filters\" name=\"attachment-filter\" id=\"attachment-filter\">\n\t\t\t\t\t",
            __(ctx, "Filter by type")
        ));
        for v in views.values() {
            e(ctx, &format!("\t{v}\n"));
        }
        e(ctx, "\t\t\t\t</select>\n\n\t\t\t\t");
        self.extra_tablenav_bar(ctx)?;
        let id = self.base.screen_id();
        let extra = apply_filters(ctx, &format!("views_{id}"), json!([]), &[]);
        if let Value::Object(m) = &extra
            && !m.is_empty() {
                e(ctx, "<ul class=\"filter-links\">");
                for (k, v) in m {
                    e(ctx, &format!("<li class='{k}'>{}</li>", to_php_string(v)));
                }
                e(ctx, "</ul>");
            }
        let search = req(ctx, "s").map(|s| esc_attr(ctx, &s)).unwrap_or_default();
        e(ctx, &format!(
            "\t\t\t</div>\n\n\t\t\t<div class=\"search-form\">\n\t\t\t\t<p class=\"search-box\">\n\t\t\t\t\t<label class=\"screen-reader-text\" for=\"media-search-input\">\n\t\t\t\t\t{}\t\t\t\t\t</label>\n\t\t\t\t\t<input type=\"search\" id=\"media-search-input\" class=\"search\" name=\"s\" value=\"{search}\">\n\t\t\t\t\t<input id=\"search-submit\" type=\"submit\" class=\"button button-compact\" value=\"{}\">\n\t\t\t\t</p>\n\t\t\t</div>\n\t\t</div>\n\t\t",
            esc_html__(ctx, "Search Media"),
            esc_attr__(ctx, "Search Media")
        ));
        Ok(())
    }

    fn extra_tablenav_bar(&mut self, ctx: &Ctx) -> RfResult<()> {
        e(ctx, "\t\t<div class=\"actions\">\n\t\t\t");
        if !self.is_trash {
            months_dropdown(ctx, "attachment")?;
        }
        let pt = self.base.screen.borrow().post_type.clone();
        do_action(ctx, "restrict_manage_posts", &[json!(pt), json!("bar")]);
        e(ctx, &rf_admin::template::get_submit_button_attrs(ctx, &__(ctx, "Filter"), "compact", "filter_action", false, &[("id", "post-query-submit")]));
        if self.is_trash && self.has_items() && can(ctx, "edit_others_posts") {
            rf_admin::template::submit_button(ctx, &__(ctx, "Empty Trash"), "apply compact", "delete_all", false, None);
        }
        e(ctx, "\t\t</div>\n\t\t");
        Ok(())
    }

    fn single_row(&mut self, ctx: &Ctx, post: &Post) -> RfResult<()> {
        let owner = if current_user_id(ctx) == post.post_author { "self" } else { "other" };
        e(ctx, &format!("\t\t\t<tr id=\"post-{}\" class=\"{}\">\n\t\t\t\t", post.id, format!(" author-{owner} status-{}", post.post_status).trim()));
        let aria = {
            let t = crate::post_helpers::draft_or_post_title(ctx, Some(post));
            wp_strip_all_tags(&rf_assets::scripts::html_entity_decode(&t))
        };
        let title_html = self.column_title(ctx, post)?;
        let p = post.clone();
        let att_title = crate::post_helpers::draft_or_post_title(ctx, Some(post));
        let actions_html = self.get_row_actions(ctx, post, &att_title);
        let cell = |name: &str, _c: &str, _d: &str, _p: &str| -> Cell {
            match name {
                "cb" => Cell::Cb(self_cb(ctx, &p)),
                "title" => Cell::Content(title_html.clone()),
                _ => Cell::Content(String::new()),
            }
        };
        // Columns other than cb/title are rendered by the closure below (needs &self).
        let mut contents: HashMap<String, String> = HashMap::new();
        let info_cols: Vec<String> = self.get_column_info(ctx).columns.keys().cloned().collect();
        for c in &info_cols {
            let v = match c.as_str() {
                "cb" | "title" => continue,
                "author" => self.column_author(ctx),
                "date" => self.column_date(ctx, post),
                "parent" => self.column_parent(ctx, post),
                "comments" => {
                    let pending = self.comment_pending_count.get(&post.id).copied().unwrap_or(0);
                    format!("<div class=\"post-com-count-wrapper\">{}</div>", rf_admin::comments_screen::comments_bubble(ctx, post.id, pending))
                }
                other => self.column_default(ctx, post, other),
            };
            contents.insert(c.clone(), v);
        }
        let mut cell2 = |name: &str, c: &str, d: &str, p: &str| -> Cell {
            match contents.get(name) {
                Some(v) => Cell::Content(v.clone()),
                None => cell(name, c, d, p),
            }
        };
        let mut ra = |name: &str, primary: &str| if name == primary { actions_html.clone() } else { String::new() };
        self.single_row_columns(ctx, &aria, &mut cell2, &mut ra);
        e(ctx, "\t\t\t</tr>\n\t\t\t");
        Ok(())
    }
}

fn self_cb(ctx: &Ctx, post: &Post) -> String {
    if !can_id(ctx, "edit_post", post.id) {
        return String::new();
    }
    format!(
        "\t\t\t<input type=\"checkbox\" name=\"media[]\" id=\"cb-select-{id}\" value=\"{id}\" />\n\t\t\t<label for=\"cb-select-{id}\">\n\t\t\t\t<span class=\"screen-reader-text\">\n\t\t\t\t{}\t\t\t\t</span>\n\t\t\t</label>\n\t\t\t",
        sprintf(&__(ctx, "Select %s"), &[&crate::post_helpers::draft_or_post_title(ctx, Some(post))]),
        id = post.id
    )
}

impl ListTable for WpMediaListTable {
    fn base(&self) -> &ListTableBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ListTableBase {
        &mut self.base
    }
    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String> {
        let mut c: IndexMap<String, String> = IndexMap::new();
        c.insert("cb".into(), "<input type=\"checkbox\" />".into());
        c.insert("title".into(), _x(ctx, "File", "column name"));
        c.insert("author".into(), __(ctx, "Author"));
        let taxes: Vec<String> = rf_admin::menu::get_taxonomies_for_attachments(ctx).iter().filter(|t| t.show_admin_column).map(|t| t.name.clone()).collect();
        let taxes = apply_filters(ctx, "manage_taxonomies_for_attachment_columns", json!(taxes), &[json!("attachment")]);
        for t in rf_admin::screen::value_to_str_list(&taxes) {
            let Some(tax) = rf_models::taxonomies::get_taxonomy(ctx, &t) else { continue };
            let key = match t.as_str() {
                "category" => "categories".to_string(),
                "post_tag" => "tags".to_string(),
                o => format!("taxonomy-{o}"),
            };
            c.insert(key, tax.labels.get("name").cloned().unwrap_or_default());
        }
        if !self.detached {
            c.insert("parent".into(), _x(ctx, "Uploaded to", "column name"));
            if rf_models::post_types::post_type_supports(ctx, "attachment", "comments") && truthy(&rf_core::options::get_option(ctx, "wp_attachment_pages_enabled")) {
                c.insert(
                    "comments".into(),
                    format!(
                        "<span class=\"vers comment-grey-bubble\" title=\"{}\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">{}</span>",
                        esc_attr__(ctx, "Comments"),
                        __(ctx, "Comments")
                    ),
                );
            }
        }
        c.insert("date".into(), _x(ctx, "Date", "column name"));
        let v = apply_filters(ctx, "manage_media_columns", Value::Object(c.iter().map(|(k, v)| (k.clone(), json!(v))).collect()), &[json!(self.detached)]);
        rf_admin::screen::value_to_str_map(&v)
    }
    fn has_items(&self) -> bool {
        self.has_items_cache
    }
    fn display_rows(&mut self, ctx: &Ctx) {
        let posts = rf_query::the_main_query(ctx).posts();
        let ids: Vec<u64> = posts.iter().map(|p| p.id).collect();
        self.comment_pending_count = rf_admin::comments_screen::get_pending_comments_num(ctx, &ids).unwrap_or_default();
        rf_core::hooks::add_filter(ctx, "the_title", "esc_html", 10, |ctx, v, _| json!(esc_html(ctx, &to_php_string(&v))));
        let global = rf_query::state::global_post(ctx);
        for post in posts.iter() {
            if (self.is_trash && post.post_status != "trash") || (!self.is_trash && post.post_status == "trash") {
                continue;
            }
            rf_query::state::set_global_post(ctx, Some(post.clone()));
            rf_query::conditionals::setup_postdata(ctx, post);
            if let Err(err) = self.single_row(ctx, post) {
                tracing::warn!("media list row {}: {err}", post.id);
            }
        }
        rf_query::state::set_global_post(ctx, global);
    }
    fn get_sortable_columns(&self, ctx: &Ctx) -> Value {
        json!({
            "title": ["title", false, _x(ctx, "File", "column name"), __(ctx, "Table ordered by File Name.")],
            "author": ["author", false, __(ctx, "Author"), __(ctx, "Table ordered by Author.")],
            "parent": ["parent", false, _x(ctx, "Uploaded to", "column name"), __(ctx, "Table ordered by Uploaded To.")],
            "comments": ["comment_count", __(ctx, "Comments"), false, __(ctx, "Table ordered by Comments.")],
            "date": ["date", true, __(ctx, "Date"), __(ctx, "Table ordered by Date."), "desc"],
        })
    }
    fn get_bulk_actions(&self, ctx: &Ctx) -> Value {
        let mut a = Map::new();
        if media_trash(ctx) {
            if self.is_trash {
                a.insert("untrash".into(), json!(__(ctx, "Restore")));
                a.insert("delete".into(), json!(__(ctx, "Delete permanently")));
            } else {
                a.insert("trash".into(), json!(__(ctx, "Move to Trash")));
            }
        } else {
            a.insert("delete".into(), json!(__(ctx, "Delete permanently")));
        }
        if self.detached {
            a.insert("attach".into(), json!(__(ctx, "Attach")));
        }
        Value::Object(a)
    }
    fn get_views(&self, ctx: &Ctx) -> IndexMap<String, String> {
        let filter = get(ctx, "attachment-filter").filter(|f| !f.is_empty() && f != "0").unwrap_or_default();
        let mut v: IndexMap<String, String> = IndexMap::new();
        v.insert("all".into(), format!("<option value=\"\"{}>{}</option>", selected_bool(filter == "1"), __(ctx, "All media items")));
        let avail: Vec<&str> = self.avail_post_mime_types.iter().map(String::as_str).collect();
        if let Value::Object(types) = &self.post_mime_types {
            for (mime, label) in types {
                if rf_models::posts::counts::wp_match_mime_types(&[mime.as_str()], &avail).is_empty() {
                    continue;
                }
                let sel = !filter.is_empty()
                    && filter.starts_with("post_mime_type:")
                    && !rf_models::posts::counts::wp_match_mime_types(&[mime.as_str()], &[filter.trim_start_matches("post_mime_type:")]).is_empty();
                v.insert(
                    mime.clone(),
                    format!("<option value=\"post_mime_type:{}\"{}>{}</option>", esc_attr(ctx, mime), selected_bool(sel), vs(label.get(0))),
                );
            }
        }
        v.insert(
            "detached".into(),
            format!("<option value=\"detached\"{}>{}</option>", if self.detached { " selected=\"selected\"" } else { "" }, _x(ctx, "Unattached", "media items")),
        );
        v.insert("mine".into(), format!("<option value=\"mine\"{}>{}</option>", selected_bool(filter == "mine"), _x(ctx, "Mine", "media items")));
        if self.is_trash || media_trash(ctx) {
            v.insert("trash".into(), format!("<option value=\"trash\"{}>{}</option>", selected_bool(filter == "trash"), _x(ctx, "Trash", "attachment filter")));
        }
        v
    }
    fn no_items(&self, ctx: &Ctx) {
        e(ctx, &if self.is_trash { __(ctx, "No media files found in Trash.") } else { __(ctx, "No media files found.") });
    }
    fn extra_tablenav(&mut self, _ctx: &Ctx, _which: &str) {}
    fn get_default_primary_column_name(&self, _ctx: &Ctx) -> String {
        "title".into()
    }
    fn current_action(&self, ctx: &Ctx) -> Option<String> {
        if req_isset(ctx, "found_post_id") && req_isset(ctx, "media") {
            return Some("attach".into());
        }
        if req_isset(ctx, "parent_post_id") && req_isset(ctx, "media") {
            return Some("detach".into());
        }
        if req_isset(ctx, "delete_all") || req_isset(ctx, "delete_all2") {
            return Some("delete_all".into());
        }
        rf_admin::list_table::base_current_action(ctx)
    }
}

/// `find_posts_div( $found_action )`.
pub fn find_posts_div(ctx: &Ctx, found_action: &str) {
    e(ctx, &format!(
        "\t<div id=\"find-posts\" class=\"find-box\" style=\"display: none;\">\n\t\t<div id=\"find-posts-head\" class=\"find-box-head\">\n\t\t\t{}\t\t\t<button type=\"button\" id=\"find-posts-close\"><span class=\"screen-reader-text\">\n\t\t\t\t{}\t\t\t</span></button>\n\t\t</div>\n\t\t<div class=\"find-box-inside\">\n\t\t\t<div class=\"find-box-search\">\n\t\t\t\t",
        __(ctx, "Attach to existing content"),
        __(ctx, "Close media attachment panel")
    ));
    if !found_action.is_empty() {
        e(ctx, &format!("\t\t\t\t\t<input type=\"hidden\" name=\"found_action\" value=\"{}\" />\n\t\t\t\t", esc_attr(ctx, found_action)));
    }
    e(ctx, &format!(
        "\t\t\t\t<input type=\"hidden\" name=\"affected\" id=\"affected\" value=\"\" />\n\t\t\t\t{}\t\t\t\t<label class=\"screen-reader-text\" for=\"find-posts-input\">\n\t\t\t\t\t{}\t\t\t\t</label>\n\t\t\t\t<input type=\"text\" id=\"find-posts-input\" name=\"ps\" value=\"\" />\n\t\t\t\t<span class=\"spinner\"></span>\n\t\t\t\t<input type=\"button\" id=\"find-posts-search\" value=\"{}\" class=\"button\" />\n\t\t\t\t<div class=\"clear\"></div>\n\t\t\t</div>\n\t\t\t<div id=\"find-posts-response\"></div>\n\t\t</div>\n\t\t<div class=\"find-box-buttons\">\n\t\t\t",
        wp_nonce_field(ctx, "find-posts", "_ajax_nonce", false),
        __(ctx, "Search"),
        esc_attr__(ctx, "Search")
    ));
    rf_admin::template::submit_button(ctx, &__(ctx, "Select"), "primary alignright", "find-posts-submit", false, None);
    e(ctx, "\t\t\t<div class=\"clear\"></div>\n\t\t</div>\n\t</div>\n\t");
}

/// The list mode of `upload.php`.
pub fn upload_list(ctx: &Ctx, title: &str, message: &str) -> RfResult<Response> {
    let mut table = WpMediaListTable::new(ctx);
    let _pagenum = table.get_pagenum(ctx);
    if let Some(doaction) = table.current_action(ctx) {
        return Err(crate::media_screens::upload_bulk_action(ctx, &doaction)?);
    }
    if get(ctx, "_wp_http_referer").is_some_and(|v| !v.is_empty()) {
        let uri = rf_core::util::remove_query_arg(&["_wp_http_referer", "_wpnonce"], &ctx.request_uri());
        return Err(redirect_exit(ctx, &uri));
    }
    table.prepare_items(ctx)?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "media");
    rf_admin::screen::add_screen_option(ctx, "per_page", json!([]));
    if let Some(s) = get_current_screen(ctx) {
        let mut s = s.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!(
            "<p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "All the files you&#8217;ve uploaded are listed in the Media Library, with the most recent uploads listed first. You can use the Screen Options tab to customize the display of this screen."),
            __(ctx, "You can narrow the list by file type/status or by date using the dropdown menus above the media table."),
            __(ctx, "You can view your media in a simple visual grid or a list with columns. Switch between these views using the icons to the left above the media.")
        )));
        s.add_help_tab(ctx, HelpTab::new("actions-links", &__(ctx, "Available Actions"), &format!(
            "<p>{}</p><ul><li>{}</li><li>{}</li><li>{}</li><li>{}</li><li>{}</li></ul>",
            __(ctx, "Hovering over a row reveals action links that allow you to manage media items. You can perform the following actions:"),
            __(ctx, "<strong>Edit</strong> takes you to a simple screen to edit that individual file&#8217;s metadata. You can also reach that screen by clicking on the media file name or thumbnail."),
            __(ctx, "<strong>Delete Permanently</strong> will delete the file from the media library (as well as from any posts to which it is currently attached)."),
            __(ctx, "<strong>View</strong> will take you to a public display page for that file."),
            __(ctx, "<strong>Copy URL</strong> copies the URL for the media file to your clipboard."),
            __(ctx, "<strong>Download file</strong> downloads the original media file to your device.")
        )));
        s.add_help_tab(ctx, HelpTab::new("attaching-files", &__(ctx, "Attaching Files"), &format!(
            "<p>{}</p>",
            __(ctx, "If a media file has not been attached to any content, you will see that in the Uploaded To column, and can click on Attach to launch a small popup that will allow you to search for existing content and attach the file.")
        )));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/media-library-screen/\">Documentation on Media Library</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
        s.set_screen_reader_content(ctx, &[
            ("heading_views", &__(ctx, "Filter media items list")),
            ("heading_pagination", &__(ctx, "Media items list navigation")),
            ("heading_list", &__(ctx, "Media items list")),
        ]);
    }
    admin_header(ctx)?;
    e(ctx, &format!("\n<div class=\"wrap\">\n<h1 class=\"wp-heading-inline\">{}</h1>\n\n", esc_html(ctx, title)));
    if can(ctx, "upload_files") {
        e(ctx, &format!(
            "\t<a href=\"{}\" class=\"page-title-action\">{}</a>\n\t\t\t\t\t\t",
            esc_url(ctx, &admin_url(ctx, "media-new.php")),
            esc_html__(ctx, "Add Media File")
        ));
    }
    if let Some(s) = req(ctx, "s").filter(|s| !s.is_empty()) {
        let _ = s;
        e(ctx, "<span class=\"subtitle\">");
        e(ctx, &sprintf(&__(ctx, "Search results for: %s"), &[&format!("<strong>{}</strong>", rf_query::general_template::get_search_query(ctx, true))]));
        e(ctx, "</span>");
    }
    e(ctx, "\n<hr class=\"wp-header-end\">\n\n");
    if !message.is_empty() {
        wp_admin_notice(ctx, message, &NoticeArgs { id: "message".into(), additional_classes: vec!["updated".into()], dismissible: true, ..Default::default() });
    }
    e(ctx, "\n<form id=\"posts-filter\" method=\"get\">\n\n");
    table.media_views(ctx)?;
    e(ctx, "\n");
    table.display(ctx);
    e(ctx, "\n<div id=\"ajax-response\"></div>\n");
    find_posts_div(ctx, "");
    e(ctx, "</form>\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}
