//! `wp-admin/edit.php` — the posts / pages / custom post type list screen.

use crate::posts_list::{WpPostsListTable, cap, label, pto};
use crate::util::*;
use rf_admin::bootstrap::{admin_bootstrap, check_admin_referer, die, die_status, finish, redirect_exit};
use rf_admin::header::{admin_footer, admin_header};
use rf_admin::list_table::ListTable;
use rf_admin::screen::{HelpTab, add_screen_option, get_current_screen};
use rf_core::hooks::{apply_filters, apply_filters_str};
use rf_core::php::{absint, to_php_string};
use rf_core::util::{add_query_arg, remove_query_arg};
use rf_core::{Ctx, Response, RfResult, Value, json};

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// The `$_REQUEST['post'] / ['media'] / ['ids']` list of a bulk request.
fn request_ids(ctx: &Ctx, name: &str) -> Vec<String> {
    match ctx.req.param_value(name) {
        Some(Value::Array(a)) => a.iter().map(to_php_string).collect(),
        Some(Value::Object(m)) => m.values().map(to_php_string).collect(),
        Some(v) => vec![to_php_string(v)],
        None => Vec::new(),
    }
}

/// `$_REQUEST` (`$_GET` overlaid with `$_POST`).
pub fn request_map(ctx: &Ctx) -> rf_core::Map<String, Value> {
    let mut m = ctx.req.get.as_object().cloned().unwrap_or_default();
    if let Some(p) = ctx.req.post.as_object() {
        for (k, v) in p {
            m.insert(k.clone(), v.clone());
        }
    }
    m
}

/// `$_POST` as a map.
pub fn post_map(ctx: &Ctx) -> rf_core::Map<String, Value> {
    ctx.req.post.as_object().cloned().unwrap_or_default()
}

/// `edit.php`.
pub fn edit_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    let typenow = rf_admin::state::typenow(ctx);
    if typenow.is_empty() {
        return Err(die(ctx, &__(ctx, "Invalid post type.")));
    }
    if !rf_models::post_types::get_post_types(ctx, &json!({"show_ui": true}), "and").contains(&typenow) {
        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to edit posts in this post type.")));
    }
    if typenow == "attachment" {
        return Err(redirect_exit(ctx, &admin_url(ctx, "upload.php")));
    }
    let post_type = typenow.clone();
    let Some(p) = pto(ctx, &post_type) else { return Err(die(ctx, &__(ctx, "Invalid post type."))) };
    if !can(ctx, &cap(&p, "edit_posts")) {
        let m = format!(
            "<h1>{}</h1><p>{}</p>",
            __(ctx, "You need a higher level of permission."),
            __(ctx, "Sorry, you are not allowed to edit posts in this post type.")
        );
        return Err(die_status(ctx, &m, 403));
    }
    let mut table = WpPostsListTable::new(ctx, None)?;
    let pagenum = table.get_pagenum(ctx);
    for r in ["p", "attachment_id", "page_id"] {
        if req_nonempty(ctx, r) {
            let id = absint(&json!(req(ctx, r).unwrap_or_default()));
            return Err(redirect_exit(ctx, &admin_url(ctx, &format!("edit-comments.php?p={id}"))));
        }
    }
    let (parent_file, submenu_file, post_new_file) = if post_type != "post" {
        (format!("edit.php?post_type={post_type}"), format!("edit.php?post_type={post_type}"), format!("post-new.php?post_type={post_type}"))
    } else {
        ("edit.php".to_string(), "edit.php".to_string(), "post-new.php".to_string())
    };
    rf_admin::state::set_parent_file(ctx, &parent_file);
    rf_admin::state::set_submenu_file(ctx, &submenu_file);

    if let Some(mut doaction) = table.current_action(ctx) {
        check_admin_referer(ctx, "bulk-posts", "_wpnonce")?;
        let referer = rf_auth::nonces::wp_get_referer(ctx).unwrap_or_default();
        let mut sendback = remove_query_arg(&["trashed", "untrashed", "deleted", "locked", "ids"], &referer);
        if sendback.is_empty() {
            sendback = admin_url(ctx, &parent_file);
        }
        sendback = add_query_arg(&[("paged", Some(&pagenum.to_string()))], &sendback);
        if sendback.contains("post.php") {
            sendback = admin_url(ctx, &post_new_file);
        }
        let mut post_ids: Vec<String> = Vec::new();
        if doaction == "delete_all" {
            let status: String = req(ctx, "post_status").unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
            if rf_models::post_types::get_post_status_object(ctx, &status).is_some() {
                let sql = format!("SELECT ID FROM {}posts WHERE post_type=? AND post_status = ?", ctx.db().prefix);
                post_ids = ctx.db().get_col(&sql, (post_type.clone(), status))?;
            }
            doaction = "delete".into();
        } else if req_isset(ctx, "media") {
            post_ids = request_ids(ctx, "media");
        } else if req_isset(ctx, "ids") {
            post_ids = req(ctx, "ids").unwrap_or_default().split(',').map(str::to_string).collect();
        } else if req_nonempty(ctx, "post") {
            post_ids = request_ids(ctx, "post").iter().map(|v| rf_core::php::intval(v).to_string()).collect();
        }
        if post_ids.is_empty() {
            return Err(redirect_exit(ctx, &sendback));
        }
        let ids_u: Vec<u64> = post_ids.iter().map(|s| absint(&json!(s))).collect();
        match doaction.as_str() {
            "trash" => {
                let (mut trashed, mut locked) = (0, 0);
                for id in &ids_u {
                    if !can_id(ctx, "delete_post", *id) {
                        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to move this item to the Trash.")));
                    }
                    if rf_models::posts::extras::wp_check_post_lock(ctx, *id)?.is_some() {
                        locked += 1;
                        continue;
                    }
                    if rf_models::posts::delete::wp_trash_post(ctx, *id)?.is_none() {
                        return Err(die(ctx, &__(ctx, "Error in moving the item to Trash.")));
                    }
                    trashed += 1;
                }
                let ids = post_ids.join(",");
                sendback = add_query_arg(
                    &[("trashed", Some(&trashed.to_string())), ("ids", Some(&ids)), ("locked", Some(&locked.to_string()))],
                    &sendback,
                );
            }
            "untrash" => {
                let mut untrashed = 0;
                let undo = get(ctx, "doaction").as_deref() == Some("undo");
                if undo {
                    rf_core::hooks::add_filter(ctx, "wp_untrash_post_status", "wp_untrash_post_set_previous_status", 10, |_, v, args| {
                        let prev = args.get(1).map(to_php_string).unwrap_or_default();
                        json!(rf_models::posts::delete::wp_untrash_post_set_previous_status(&to_php_string(&v), 0, &prev))
                    });
                }
                for id in &ids_u {
                    if !can_id(ctx, "delete_post", *id) {
                        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to restore this item from the Trash.")));
                    }
                    if rf_models::posts::delete::wp_untrash_post(ctx, *id)?.is_none() {
                        return Err(die(ctx, &__(ctx, "Error in restoring the item from Trash.")));
                    }
                    untrashed += 1;
                }
                sendback = add_query_arg(&[("untrashed", Some(&untrashed.to_string()))], &sendback);
                rf_core::hooks::remove_filter(ctx, "wp_untrash_post_status", "wp_untrash_post_set_previous_status", Some(10));
            }
            "delete" => {
                let mut deleted = 0;
                for id in &ids_u {
                    let post_del = get_post(ctx, *id);
                    if !can_id(ctx, "delete_post", *id) {
                        return Err(die(ctx, &__(ctx, "Sorry, you are not allowed to delete this item.")));
                    }
                    if post_del.as_ref().is_some_and(|p| p.post_type == "attachment") {
                        if rf_models::attachments::wp_delete_attachment(ctx, *id, false)?.is_none() {
                            return Err(die(ctx, &__(ctx, "Error in deleting the attachment.")));
                        }
                    } else if rf_models::posts::delete::wp_delete_post(ctx, *id, false)?.is_none() {
                        return Err(die(ctx, &__(ctx, "Error in deleting the item.")));
                    }
                    deleted += 1;
                }
                sendback = add_query_arg(&[("deleted", Some(&deleted.to_string()))], &sendback);
            }
            "edit" => {
                if req_isset(ctx, "bulk_edit") {
                    let data = request_map(ctx);
                    let done = crate::post_edit::bulk_edit_posts(ctx, &data)?;
                    let (u, s, l) = (done.updated.len().to_string(), done.skipped.len().to_string(), done.locked.len().to_string());
                    sendback = add_query_arg(&[("updated", Some(&u)), ("skipped", Some(&s)), ("locked", Some(&l))], &sendback);
                }
            }
            _ => {
                let screen = get_current_screen(ctx).map(|s| s.borrow().id.clone()).unwrap_or_default();
                sendback = apply_filters_str(
                    ctx,
                    &format!("handle_bulk_actions-{screen}"),
                    sendback,
                    &[json!(doaction), json!(post_ids)],
                );
            }
        }
        sendback = remove_query_arg(
            &["action", "action2", "tags_input", "post_author", "comment_status", "ping_status", "_status", "post", "bulk_edit", "post_view"],
            &sendback,
        );
        return Err(redirect_exit(ctx, &sendback));
    } else if req_nonempty(ctx, "_wp_http_referer") {
        let uri = remove_query_arg(&["_wp_http_referer", "_wpnonce"], &rf_admin::state::request_uri(ctx));
        return Err(redirect_exit(ctx, &uri));
    }

    table.prepare_items(ctx)?;
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "inline-edit-post");
    rf_assets::scripts::wp_enqueue_script_handle(ctx, "heartbeat");
    if post_type == "wp_block" {
        rf_assets::scripts::wp_enqueue_script_handle(ctx, "wp-list-reusable-blocks");
        rf_assets::styles::wp_enqueue_style_handle(ctx, "wp-list-reusable-blocks");
    }
    rf_admin::state::set_title(ctx, &label(&p, "name"));
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        let sidebar = |doc: &str| {
            format!(
                "<p><strong>{}</strong></p><p>{}</p><p>{}</p>",
                __(ctx, "For more information:"),
                __(ctx, doc),
                __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
            )
        };
        if post_type == "post" {
            s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!("<p>{}</p>", __(ctx, "This screen provides access to all of your posts. You can customize the display of this screen to suit your workflow."))));
            s.add_help_tab(ctx, HelpTab::new("screen-content", &__(ctx, "Screen Content"), &format!(
                "<p>{}</p><ul><li>{}</li><li>{}</li><li>{}</li><li>{}</li></ul>",
                __(ctx, "You can customize the display of this screen&#8217;s contents in a number of ways:"),
                __(ctx, "You can hide/display columns based on your needs and decide how many posts to list per screen using the Screen Options tab."),
                __(ctx, "You can filter the list of posts by post status using the text links above the posts list to only show posts with that status. The default view is to show all posts."),
                __(ctx, "You can view posts in a simple title list or with an excerpt using the Screen Options tab."),
                __(ctx, "You can refine the list to show only posts in a specific category or from a specific month by using the dropdown menus above the posts list. Click the Filter button after making your selection. You also can refine the list by clicking on the post author, category or tag in the posts list.")
            )));
            s.add_help_tab(ctx, HelpTab::new("action-links", &__(ctx, "Available Actions"), &format!(
                "<p>{}</p><ul><li>{}</li><li>{}</li><li>{}</li><li>{}</li></ul>",
                __(ctx, "Hovering over a row in the posts list will display action links that allow you to manage your post. You can perform the following actions:"),
                __(ctx, "<strong>Edit</strong> takes you to the editing screen for that post. You can also reach that screen by clicking on the post title."),
                __(ctx, "<strong>Quick Edit</strong> provides inline access to the metadata of your post, allowing you to update post details without leaving this screen."),
                __(ctx, "<strong>Trash</strong> removes your post from this list and places it in the Trash, from which you can permanently delete it."),
                __(ctx, "<strong>Preview</strong> will show you what your draft post will look like if you publish it. View will take you to your live site to view the post. Which link is available depends on your post&#8217;s status.")
            )));
            s.add_help_tab(ctx, HelpTab::new("bulk-actions", &__(ctx, "Bulk actions"), &format!(
                "<p>{}</p><p>{}</p>",
                __(ctx, "You can also edit or move multiple posts to the Trash at once. Select the posts you want to act on using the checkboxes, then select the action you want to take from the Bulk actions menu and click Apply."),
                sprintf(
                    &__(ctx, "When using Bulk Edit, you can change the metadata (categories, author, etc.) for all selected posts at once. To remove a post from the grouping, just click the %s<span class=\"screen-reader-text\">remove</span> button next to its name in the Bulk Edit area that appears."),
                    &["<span class=\"dashicons dashicons-dismiss\" aria-hidden=\"true\" style=\"font-size: 16px; width: 16px; vertical-align: middle;\"></span>"]
                )
            )));
            s.set_help_sidebar(&sidebar("<a href=\"https://wordpress.org/documentation/article/posts-screen/\">Documentation on Managing Posts</a>"));
        } else if post_type == "page" {
            s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!("<p>{}</p>", __(ctx, "Pages are similar to posts in that they have a title, body text, and associated metadata, but they are different in that they are not part of the chronological blog stream, kind of like permanent posts. Pages are not categorized or tagged, but can have a hierarchy. You can nest pages under other pages by making one the &#8220;Parent&#8221; of the other, creating a group of pages."))));
            s.add_help_tab(ctx, HelpTab::new("managing-pages", &__(ctx, "Managing Pages"), &format!(
                "<p>{}</p><p>{}</p>",
                __(ctx, "Managing pages is very similar to managing posts, and the screens can be customized in the same way."),
                __(ctx, "You can also perform the same types of actions, including narrowing the list by using the filters, acting on a page using the action links that appear when you hover over a row, or using the Bulk actions menu to edit the metadata for multiple pages at once.")
            )));
            s.set_help_sidebar(&sidebar("<a href=\"https://wordpress.org/documentation/article/pages-screen/\">Documentation on Managing Pages</a>"));
        }
        let (a, b, c) = (label(&p, "filter_items_list"), label(&p, "items_list_navigation"), label(&p, "items_list"));
        s.set_screen_reader_content(ctx, &[("heading_views", &a), ("heading_pagination", &b), ("heading_list", &c)]);
    }
    add_screen_option(ctx, "per_page", json!({"default": 20, "option": format!("edit_{post_type}_per_page")}));

    let count = |k: &str| if req_isset(ctx, k) { absint(&json!(req(ctx, k).unwrap_or_default())) as i64 } else { 0 };
    let bulk_counts: Vec<(&str, i64)> =
        vec![("updated", count("updated")), ("locked", count("locked")), ("deleted", count("deleted")), ("trashed", count("trashed")), ("untrashed", count("untrashed"))];
    let n = |k: &str| bulk_counts.iter().find(|(x, _)| *x == k).map(|(_, v)| *v).unwrap_or(0);
    let msgs = |one: &str, ones: &str, many_locked1: &str, many_locked: &str, many_locked_pl: &str, del: &str, dels: &str, tr: &str, trs: &str, un: &str, uns: &str| {
        json!({
            "updated": _n(ctx, one, ones, n("updated")),
            "locked": if n("locked") == 1 { __(ctx, many_locked1) } else { _n(ctx, many_locked, many_locked_pl, n("locked")) },
            "deleted": _n(ctx, del, dels, n("deleted")),
            "trashed": _n(ctx, tr, trs, n("trashed")),
            "untrashed": _n(ctx, un, uns, n("untrashed")),
        })
    };
    let bulk_messages = json!({
        "post": msgs("%s post updated.", "%s posts updated.", "1 post not updated, somebody is editing it.", "%s post not updated, somebody is editing it.", "%s posts not updated, somebody is editing them.", "%s post permanently deleted.", "%s posts permanently deleted.", "%s post moved to the Trash.", "%s posts moved to the Trash.", "%s post restored from the Trash.", "%s posts restored from the Trash."),
        "page": msgs("%s page updated.", "%s pages updated.", "1 page not updated, somebody is editing it.", "%s page not updated, somebody is editing it.", "%s pages not updated, somebody is editing them.", "%s page permanently deleted.", "%s pages permanently deleted.", "%s page moved to the Trash.", "%s pages moved to the Trash.", "%s page restored from the Trash.", "%s pages restored from the Trash."),
        "wp_block": msgs("%s pattern updated.", "%s patterns updated.", "1 pattern not updated, somebody is editing it.", "%s pattern not updated, somebody is editing it.", "%s patterns not updated, somebody is editing them.", "%s pattern permanently deleted.", "%s patterns permanently deleted.", "%s pattern moved to the Trash.", "%s patterns moved to the Trash.", "%s pattern restored from the Trash.", "%s patterns restored from the Trash."),
    });
    let counts_v = Value::Object(bulk_counts.iter().map(|(k, v)| (k.to_string(), json!(v))).collect());
    let bulk_messages = apply_filters(ctx, "bulk_post_updated_messages", bulk_messages, &[counts_v]);
    let bulk_counts: Vec<(&str, i64)> = bulk_counts.into_iter().filter(|(_, v)| *v != 0).collect();

    admin_header(ctx)?;
    e(ctx, &format!("<div class=\"wrap\">\n<h1 class=\"wp-heading-inline\">\n{}</h1>\n\n", esc_html(ctx, &label(&p, "name"))));
    if can(ctx, &cap(&p, "create_posts")) {
        e(ctx, &format!(" <a href=\"{}\" class=\"page-title-action\">{}</a>", esc_url(ctx, &admin_url(ctx, &post_new_file)), esc_html(ctx, &label(&p, "add_new_item"))));
    }
    if req(ctx, "s").is_some_and(|s| !s.is_empty()) {
        e(ctx, "<span class=\"subtitle\">");
        e(ctx, &sprintf(&__(ctx, "Search results for: %s"), &[&format!("<strong>{}</strong>", rf_query::general_template::get_search_query(ctx, true))]));
        e(ctx, "</span>");
    }
    e(ctx, "\n<hr class=\"wp-header-end\">\n\n");
    let mut messages: Vec<String> = Vec::new();
    for (message, count) in &bulk_counts {
        let m = bulk_messages.get(&post_type).and_then(|m| m.get(*message)).or_else(|| bulk_messages.get("post").and_then(|m| m.get(*message)));
        if let Some(m) = m {
            messages.push(sprintf(&to_php_string(m), &[&number_format_i18n(ctx, *count)]));
        }
        if *message == "trashed" && req_isset(ctx, "ids") {
            let ids: String = req(ctx, "ids").unwrap_or_default().chars().filter(|c| c.is_ascii_digit() || *c == ',').collect();
            let url = wp_nonce_url(ctx, &format!("edit.php?post_type={post_type}&doaction=undo&action=untrash&ids={ids}"), "bulk-posts");
            messages.push(format!("<a href=\"{}\">{}</a>", esc_url(ctx, &url), __(ctx, "Undo")));
        }
        if *message == "untrashed" && req_isset(ctx, "ids") {
            let ids: Vec<String> = req(ctx, "ids").unwrap_or_default().split(',').map(str::to_string).collect();
            let first = absint(&json!(ids[0]));
            if ids.len() == 1 && can_id(ctx, "edit_post", first) {
                let pt = get_post(ctx, first).map(|p| p.post_type).unwrap_or_default();
                let edit_item = pto(ctx, &pt).map(|p| label(&p, "edit_item")).unwrap_or_default();
                messages.push(format!(
                    "<a href=\"{}\">{}</a>",
                    esc_url(ctx, &get_edit_post_link(ctx, first, "display").unwrap_or_default()),
                    esc_html(ctx, &edit_item)
                ));
            }
        }
    }
    if !messages.is_empty() {
        rf_admin::template::wp_admin_notice(
            ctx,
            &messages.join(" "),
            &rf_admin::template::NoticeArgs { id: "message".into(), additional_classes: vec!["updated".into()], dismissible: true, ..Default::default() },
        );
    }
    let uri = remove_query_arg(&["locked", "skipped", "updated", "deleted", "trashed", "untrashed"], &rf_admin::state::request_uri(ctx));
    rf_admin::state::set_request_uri(ctx, &uri);
    e(ctx, "\n");
    table.views(ctx);
    e(ctx, "\n<form id=\"posts-filter\" method=\"get\">\n\n");
    table.search_box(ctx, &label(&p, "search_items"), "post");
    let ps = req(ctx, "post_status").filter(|s| !s.is_empty() && s != "0").map(|s| esc_attr(ctx, &s)).unwrap_or_else(|| "all".into());
    e(ctx, &format!(
        "\n<input type=\"hidden\" name=\"post_status\" class=\"post_status_page\" value=\"{ps}\" />\n<input type=\"hidden\" name=\"post_type\" class=\"post_type_page\" value=\"{}\" />\n\n",
        esc_attr(ctx, &post_type)
    ));
    if req_nonempty(ctx, "author") {
        e(ctx, &format!("<input type=\"hidden\" name=\"author\" value=\"{}\" />\n", esc_attr(ctx, &req(ctx, "author").unwrap_or_default())));
    }
    e(ctx, "\n");
    if req_nonempty(ctx, "show_sticky") {
        e(ctx, "<input type=\"hidden\" name=\"show_sticky\" value=\"1\" />\n");
    }
    e(ctx, "\n");
    table.display(ctx);
    e(ctx, "\n</form>\n\n");
    if table.has_items() {
        table.inline_edit(ctx)?;
    }
    e(ctx, "\n<div id=\"ajax-response\"></div>\n<div class=\"clear\"></div>\n</div>\n\n");
    admin_footer(ctx);
    Ok(finish(ctx))
}
