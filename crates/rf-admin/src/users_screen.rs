//! `wp-admin/users.php` and `WP_Users_List_Table`
//! (wp-admin/includes/class-wp-users-list-table.php).

use crate::bootstrap::*;
use crate::header::{admin_footer, admin_header};
use crate::list_table::{ListTable, ListTableBase, get_views_links, row_actions};
use crate::screen::{HelpTab, add_screen_option, get_current_screen};
use crate::template::{NoticeArgs, wp_get_admin_notice};
use crate::util::*;
use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::util::{add_query_arg, remove_query_arg, urlencode};
use rf_core::{Ctx, Response, RfResult, Value, json};
use rf_models::types::User;

fn e(ctx: &Ctx, s: &str) {
    ctx.echo(s);
}

/// `WP_Users_List_Table`.
pub struct WpUsersListTable {
    pub base: ListTableBase,
    /// `$this->items` (`ID => WP_User`).
    pub items: IndexMap<u64, User>,
    /// `$this->is_site_users` (network screen; always false on a single site).
    pub is_site_users: bool,
    /// `$this->site_id`.
    pub site_id: u64,
    /// The `global $role` / `$usersearch` set by `prepare_items()`.
    pub role: String,
    pub usersearch: String,
}

impl WpUsersListTable {
    /// `new WP_Users_List_Table( $args )`.
    pub fn new(ctx: &Ctx, screen: Option<&str>) -> Self {
        let columns = users_columns(ctx, false);
        let base = ListTableBase::new(ctx, "users", "user", false, screen, columns);
        let is_site_users = base.screen_id() == "site-users-network";
        let site_id = if is_site_users { req_int(ctx, "id").max(0) as u64 } else { 0 };
        WpUsersListTable { base, items: IndexMap::new(), is_site_users, site_id, role: String::new(), usersearch: String::new() }
    }

    /// `ajax_user_can()`.
    pub fn ajax_user_can(&self, ctx: &Ctx) -> bool {
        if self.is_site_users { can(ctx, "manage_sites") } else { can(ctx, "list_users") }
    }

    /// `prepare_items()`.
    pub fn prepare_items(&mut self, ctx: &Ctx) -> RfResult<()> {
        self.usersearch = req(ctx, "s").map(|s| s.trim().to_string()).unwrap_or_default();
        self.role = req(ctx, "role").unwrap_or_default();
        let per_page_opt = if self.is_site_users { "site_users_network_per_page" } else { "users_per_page" };
        let per_page = self.get_items_per_page(ctx, per_page_opt, 20);
        let paged = self.get_pagenum(ctx);
        let mut args = if self.role == "none" {
            let none = rf_models::users::wp_get_users_with_no_role(ctx)?;
            json!({"number": per_page, "offset": (paged - 1) * per_page, "include": none, "search": self.usersearch, "fields": "all_with_meta"})
        } else {
            json!({"number": per_page, "offset": (paged - 1) * per_page, "role": self.role, "search": self.usersearch, "fields": "all_with_meta"})
        };
        if !self.usersearch.is_empty() {
            args["search"] = json!(format!("*{}*", self.usersearch));
        }
        if self.is_site_users {
            args["blog_id"] = json!(self.site_id);
        }
        if let Some(v) = ctx.req.param_value("orderby") {
            args["orderby"] = v.clone();
        }
        if let Some(v) = ctx.req.param_value("order") {
            args["order"] = v.clone();
        }
        let args = apply_filters(ctx, "users_list_table_query_args", args, &[]);
        let q = rf_models::users::query::UserQuery::new(ctx, &args)?;
        self.items = match q.get_results() {
            rf_models::users::query::UserQueryResult::UsersById(m) => m.clone(),
            other => other.users().into_iter().map(|u| (u.id, u)).collect(),
        };
        let total = q.get_total() as i64;
        self.set_pagination_args(ctx, total, per_page, None)
    }

    /// `get_role_list( $user_object )`.
    pub fn get_role_list(&self, ctx: &Ctx, user: &User) -> IndexMap<String, String> {
        let names = rf_models::roles::wp_roles(ctx).borrow().role_names.clone();
        let mut list = IndexMap::new();
        for role in &user.roles {
            if let Some(n) = names.get(role) {
                list.insert(role.clone(), rf_l10n::translate_user_role(ctx, n, "default"));
            }
        }
        if list.is_empty() {
            list.insert("none".into(), _x(ctx, "None", "no user roles"));
        }
        let v = Value::Object(list.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        crate::screen::value_to_str_map(&apply_filters(ctx, "get_role_list", v, &[json!(user.id)]))
    }

    /// `single_row( $user_object, $style, $role, $numposts )` (returns the row markup).
    pub fn single_row(&mut self, ctx: &Ctx, user: &User, numposts: i64) -> String {
        let email = user.user_email.clone();
        let url = if self.is_site_users { format!("site-users.php?id={}&amp;", self.site_id) } else { "users.php?".to_string() };
        let user_roles = self.get_role_list(ctx, user);
        let mut actions: IndexMap<String, String> = IndexMap::new();
        let mut checkbox = String::new();
        let super_admin = "";
        let edit;
        let me = ctx.current_user_id();
        if can(ctx, "list_users") {
            let edit_link = esc_url(
                ctx,
                &add_query_arg(&[("wp_http_referer", Some(&urlencode(&ctx.request_uri())))], &crate::links::get_edit_user_link(ctx, user.id)),
            );
            if can_id(ctx, "edit_user", user.id) {
                edit = format!("<strong><a href=\"{edit_link}\">{}</a>{super_admin}</strong><br />", esc_html(ctx, &user.user_login));
                actions.insert("edit".into(), format!("<a href=\"{edit_link}\">{}</a>", __(ctx, "Edit")));
            } else {
                edit = format!("<strong>{}{super_admin}</strong><br />", esc_html(ctx, &user.user_login));
            }
            if !is_multisite() && me != user.id && can_id(ctx, "delete_user", user.id) {
                actions.insert(
                    "delete".into(),
                    format!(
                        "<a class='submitdelete' href='{}'>{}</a>",
                        rf_auth::nonces::wp_nonce_url(ctx, &format!("users.php?action=delete&amp;user={}", user.id), "bulk-users", "_wpnonce"),
                        __(ctx, "Delete")
                    ),
                );
            }
            if is_multisite() && can_id(ctx, "remove_user", user.id) {
                actions.insert(
                    "remove".into(),
                    format!(
                        "<a class='submitdelete' href='{}'>{}</a>",
                        rf_auth::nonces::wp_nonce_url(ctx, &format!("{url}action=remove&amp;user={}", user.id), "bulk-users", "_wpnonce"),
                        __(ctx, "Remove")
                    ),
                );
            }
            let author_url = crate::links::get_author_posts_url(ctx, user.id);
            if !author_url.is_empty() {
                actions.insert(
                    "view".into(),
                    format!(
                        "<a href=\"{}\" aria-label=\"{}\">{}</a>",
                        esc_url(ctx, &author_url),
                        esc_attr(ctx, &sprintf(&__(ctx, "View posts by %s"), &[&user.display_name])),
                        __(ctx, "View")
                    ),
                );
            }
            if me != user.id && can_id(ctx, "edit_user", user.id) && password_reset_allowed(ctx, user.id) {
                actions.insert(
                    "resetpassword".into(),
                    format!(
                        "<a class='resetpassword' href='{}'>{}</a>",
                        rf_auth::nonces::wp_nonce_url(ctx, &format!("users.php?action=resetpassword&amp;users={}", user.id), "bulk-users", "_wpnonce"),
                        __(ctx, "Send password reset")
                    ),
                );
            }
            let av = Value::Object(actions.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
            actions = crate::screen::value_to_str_map(&apply_filters(ctx, "user_row_actions", av, &[json!(user.id)]));
            let role_classes = esc_attr(ctx, &user_roles.keys().cloned().collect::<Vec<_>>().join(" "));
            checkbox = format!(
                "<input type=\"checkbox\" name=\"users[]\" id=\"user_{id}\" class=\"{role_classes}\" value=\"{id}\" /><label for=\"user_{id}\"><span class=\"screen-reader-text\">{}</span></label>",
                sprintf(&__(ctx, "Select %s"), &[&esc_html(ctx, &user.user_login)]),
                id = user.id
            );
        } else {
            edit = format!("<strong>{}{super_admin}</strong>", esc_html(ctx, &user.user_login));
        }
        let avatar = crate::avatar::get_avatar_user(ctx, user.id, 32);
        let roles_list = user_roles.values().cloned().collect::<Vec<_>>().join(", ");
        let mut row = format!("<tr id='user-{}'>", user.id);
        let info = self.get_column_info(ctx);
        for (name, display) in &info.columns {
            let mut classes = format!("{name} column-{name}");
            if info.primary == *name {
                classes.push_str(" has-row-actions column-primary");
            }
            if name == "posts" {
                classes.push_str(" num");
            }
            if info.hidden.contains(name) {
                classes.push_str(" hidden");
            }
            let data = format!("data-colname=\"{}\"", esc_attr(ctx, &wp_strip_all_tags(display)));
            let attributes = format!("class='{classes}' {data}");
            if name == "cb" {
                row.push_str(&format!("<td class='check-column'>{checkbox}</td>"));
                continue;
            }
            let is_primary = info.primary == *name;
            let tag = if is_primary { "th" } else { "td" };
            let scope = if is_primary { " scope=\"row\"" } else { "" };
            let aria = if is_primary { format!(" aria-label=\"{}\"", esc_attr(ctx, &user.user_login)) } else { String::new() };
            row.push_str(&format!("<{tag} {attributes}{scope}{aria}>"));
            match name.as_str() {
                "username" => row.push_str(&format!("{avatar} {edit}")),
                "name" => {
                    let first = to_php_string(&rf_models::users::get_user_meta(ctx, user.id, "first_name", true));
                    let last = to_php_string(&rf_models::users::get_user_meta(ctx, user.id, "last_name", true));
                    let (f, l) = (truthy(&json!(first)), truthy(&json!(last)));
                    if f && l {
                        row.push_str(&sprintf(&_x(ctx, "%1$s %2$s", "Display name based on first name and last name"), &[&first, &last]));
                    } else if f {
                        row.push_str(&first);
                    } else if l {
                        row.push_str(&last);
                    } else {
                        row.push_str(&format!(
                            "<span aria-hidden=\"true\">&#8212;</span><span class=\"screen-reader-text\">{}</span>",
                            _x(ctx, "Unknown", "name")
                        ));
                    }
                }
                "email" => row.push_str(&format!("<a href='{}'>{email}</a>", esc_url(ctx, &format!("mailto:{email}")))),
                "role" => row.push_str(&esc_html(ctx, &roles_list)),
                "posts" => {
                    if numposts > 0 {
                        row.push_str(&format!(
                            "<a href=\"{}\" class=\"edit\"><span aria-hidden=\"true\">{numposts}</span><span class=\"screen-reader-text\">{}</span></a>",
                            format_args!("edit.php?author={}", user.id),
                            sprintf(&_n(ctx, "%s post by this author", "%s posts by this author", numposts), &[&number_format_i18n(ctx, numposts)])
                        ));
                    } else {
                        row.push('0');
                    }
                }
                other => row.push_str(&to_php_string(&apply_filters(
                    ctx,
                    "manage_users_custom_column",
                    json!(""),
                    &[json!(other), json!(user.id)],
                ))),
            }
            if is_primary {
                row.push_str(&row_actions(ctx, &actions, false));
            }
            row.push_str(&format!("</{tag}>"));
        }
        row.push_str("</tr>");
        row
    }
}

/// `wp_is_password_reset_allowed_for_user( $user )` (filter `allow_password_reset`)
/// `=== true`.
fn password_reset_allowed(ctx: &Ctx, user_id: u64) -> bool {
    if !rf_core::hooks::has_filter(ctx, "allow_password_reset") {
        return true;
    }
    apply_filters(ctx, "allow_password_reset", json!(true), &[json!(user_id)]) == json!(true)
}

fn users_columns(ctx: &Ctx, is_site_users: bool) -> IndexMap<String, String> {
    let mut c = IndexMap::new();
    c.insert("cb".into(), "<input type=\"checkbox\" />".into());
    c.insert("username".into(), __(ctx, "Username"));
    c.insert("name".into(), __(ctx, "Name"));
    c.insert("email".into(), __(ctx, "Email"));
    c.insert("role".into(), __(ctx, "Role"));
    if !is_site_users {
        c.insert("posts".into(), _x(ctx, "Posts", "post type general name"));
    }
    c
}

/// `wp_is_large_user_count()`.
pub fn wp_is_large_user_count(ctx: &Ctx) -> bool {
    let count = value_intval(&rf_core::options::get_option_or(ctx, "user_count", json!(-1)));
    rf_core::hooks::apply_filters_bool(ctx, "wp_is_large_user_count", count > 10000, &[json!(count), Value::Null])
}

impl ListTable for WpUsersListTable {
    fn base(&self) -> &ListTableBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ListTableBase {
        &mut self.base
    }
    fn get_columns(&self, ctx: &Ctx) -> IndexMap<String, String> {
        users_columns(ctx, self.is_site_users)
    }
    fn has_items(&self) -> bool {
        !self.items.is_empty()
    }
    fn no_items(&self, ctx: &Ctx) {
        e(ctx, &__(ctx, "No users found."));
    }
    fn get_sortable_columns(&self, ctx: &Ctx) -> Value {
        json!({
            "username": ["login", false, __(ctx, "Username"), __(ctx, "Table ordered by Username."), "asc"],
            "email": ["email", false, __(ctx, "E-mail"), __(ctx, "Table ordered by E-mail.")],
        })
    }
    fn get_bulk_actions(&self, ctx: &Ctx) -> Value {
        let mut a = rf_core::Map::new();
        if is_multisite() {
            if can(ctx, "remove_users") {
                a.insert("remove".into(), json!(__(ctx, "Remove")));
            }
        } else if can(ctx, "delete_users") {
            a.insert("delete".into(), json!(__(ctx, "Delete")));
        }
        if can(ctx, "edit_users") {
            a.insert("resetpassword".into(), json!(__(ctx, "Send password reset")));
        }
        Value::Object(a)
    }
    fn get_views(&self, ctx: &Ctx) -> IndexMap<String, String> {
        let count_users = !wp_is_large_user_count(ctx);
        let url = if self.is_site_users { format!("site-users.php?id={}", self.site_id) } else { "users.php".to_string() };
        let mut links: Vec<(String, String, String, bool)> = Vec::new();
        let mut all_text = __(ctx, "All");
        let mut avail: IndexMap<String, i64> = IndexMap::new();
        if count_users {
            let (total, roles) = rf_models::users::count_users(ctx, "time").unwrap_or_default();
            avail = roles;
            all_text = sprintf(
                &_nx(ctx, "All <span class=\"count\">(%s)</span>", "All <span class=\"count\">(%s)</span>", total, "users"),
                &[&number_format_i18n(ctx, total)],
            );
        }
        links.push(("all".into(), url.clone(), all_text, self.role.is_empty()));
        let names = rf_models::roles::wp_roles(ctx).borrow().role_names.clone();
        for (r, name) in names {
            if count_users && !avail.contains_key(&r) {
                continue;
            }
            let mut name = rf_l10n::translate_user_role(ctx, &name, "default");
            if count_users {
                name = sprintf(&__(ctx, "%1$s <span class=\"count\">(%2$s)</span>"), &[&name, &number_format_i18n(ctx, avail[&r])]);
            }
            let u = esc_url(ctx, &add_query_arg(&[("role", Some(&r))], &url));
            let current = r == self.role;
            links.push((r, u, name, current));
        }
        if avail.get("none").is_some_and(|n| *n != 0) {
            let name = sprintf(&__(ctx, "%1$s <span class=\"count\">(%2$s)</span>"), &[&__(ctx, "No role"), &number_format_i18n(ctx, avail["none"])]);
            links.push(("none".into(), esc_url(ctx, &add_query_arg(&[("role", Some("none"))], &url)), name, self.role == "none"));
        }
        get_views_links(ctx, &links)
    }
    fn extra_tablenav(&mut self, ctx: &Ctx, which: &str) {
        let id = if which == "bottom" { "new_role2" } else { "new_role" };
        let button_id = if which == "bottom" { "changeit2" } else { "changeit" };
        e(ctx, "\t<div class=\"alignleft actions\">\n\t\t");
        if can(ctx, "promote_users") && self.has_items() {
            e(ctx, &format!(
                "\t\t<label class=\"screen-reader-text\" for=\"{id}\">\n\t\t\t{}\t\t</label>\n\t\t<select name=\"{id}\" id=\"{id}\">\n\t\t\t<option value=\"\">{}</option>\n\t\t\t",
                __(ctx, "Change role to&hellip;"),
                __(ctx, "Change role to&hellip;")
            ));
            e(ctx, &crate::template::wp_dropdown_roles(ctx, ""));
            e(ctx, &format!("\t\t\t<option value=\"none\">{}</option>\n\t\t</select>\n\t\t\t", __(ctx, "&mdash; No role for this site &mdash;")));
            crate::template::submit_button(ctx, &__(ctx, "Change"), "", button_id, false, None);
        }
        crate::header::print_action(ctx, "restrict_manage_users", &[json!(which)]);
        e(ctx, "\t\t</div>\n\t\t");
        crate::header::print_action(ctx, "manage_users_extra_tablenav", &[json!(which)]);
    }
    fn current_action(&self, ctx: &Ctx) -> Option<String> {
        if req_isset(ctx, "changeit") {
            return Some("promote".into());
        }
        crate::list_table::base_current_action(ctx)
    }
    fn get_default_primary_column_name(&self, _ctx: &Ctx) -> String {
        "username".into()
    }
    fn display_rows(&mut self, ctx: &Ctx) {
        let ids: Vec<u64> = self.items.keys().copied().collect();
        let counts = if self.is_site_users {
            IndexMap::new()
        } else {
            rf_models::users::count_many_users_posts(ctx, &ids, &["post"], false).unwrap_or_default()
        };
        let items: Vec<User> = self.items.values().cloned().collect();
        for u in items {
            let n = counts.get(&u.id).map(value_intval).unwrap_or(0);
            let row = self.single_row(ctx, &u, n);
            e(ctx, &format!("\n\t{row}"));
        }
    }
}

fn notice(ctx: &Ctx, msg: &str, classes: &[&str]) -> String {
    wp_get_admin_notice(ctx, msg, &NoticeArgs {
        id: "message".into(),
        additional_classes: classes.iter().map(|s| s.to_string()).collect(),
        dismissible: true,
        ..Default::default()
    })
}

/// `wp-admin/users.php`: the list, `promote` (role change) and the bulk-action dispatch.
pub fn users_php(ctx: &Ctx) -> RfResult<Response> {
    admin_bootstrap(ctx)?;
    if !can(ctx, "list_users") {
        let m = format!("<h1>{}</h1><p>{}</p>", __(ctx, "You need a higher level of permission."), __(ctx, "Sorry, you are not allowed to list users."));
        return Err(rf_auth::die::wp_die(ctx, m.as_str(), "", 403u16));
    }
    let mut table = WpUsersListTable::new(ctx, None);
    let pagenum = table.get_pagenum(ctx);
    crate::state::set_title(ctx, &__(ctx, "Users"));
    crate::state::set_parent_file(ctx, "users.php");
    add_screen_option(ctx, "per_page", json!({}));
    if let Some(screen) = get_current_screen(ctx) {
        let mut s = screen.borrow_mut();
        s.add_help_tab(ctx, HelpTab::new("overview", &__(ctx, "Overview"), &format!(
            "<p>{}</p><p>{}</p>",
            __(ctx, "This screen lists all the existing users for your site. Each user has one of five defined roles as set by the site admin: Site Administrator, Editor, Author, Contributor, or Subscriber. Users with roles other than Administrator will see fewer options in the dashboard navigation when they are logged in, based on their role."),
            __(ctx, "To add a new user for your site, click the Add User button at the top of the screen or Add User in the Users menu section.")
        )));
        s.add_help_tab(ctx, HelpTab::new("screen-content", &__(ctx, "Screen Content"), &format!(
            "<p>{}</p><ul><li>{}</li><li>{}</li><li>{}</li></ul>",
            __(ctx, "You can customize the display of this screen in a number of ways:"),
            __(ctx, "You can hide/display columns based on your needs and decide how many users to list per screen using the Screen Options tab."),
            __(ctx, "You can filter the list of users by User Role using the text links above the users list to show All, Administrator, Editor, Author, Contributor, or Subscriber. The default view is to show all users. Unused User Roles are not listed."),
            __(ctx, "You can view all posts made by a user by clicking on the number under the Posts column.")
        )));
        let mut help = format!(
            "<p>{}</p><ul><li>{}</li>",
            __(ctx, "Hovering over a row in the users list will display action links that allow you to manage users. You can perform the following actions:"),
            __(ctx, "<strong>Edit</strong> takes you to the editable profile screen for that user. You can also reach that screen by clicking on the username.")
        );
        help.push_str(&format!("<li>{}</li>", __(ctx, "<strong>Delete</strong> brings you to the Delete Users screen for confirmation, where you can permanently remove a user from your site and delete their content. You can also delete multiple users at once by using bulk actions.")));
        help.push_str(&format!("<li>{}</li>", __(ctx, "<strong>View</strong> takes you to a public author archive which lists all the posts published by the user.")));
        if can(ctx, "edit_users") {
            help.push_str(&format!("<li>{}</li>", __(ctx, "<strong>Send password reset</strong> sends the user an email with a link to set a new password.")));
        }
        help.push_str("</ul>");
        s.add_help_tab(ctx, HelpTab::new("action-links", &__(ctx, "Available Actions"), &help));
        s.set_help_sidebar(&format!(
            "<p><strong>{}</strong></p><p>{}</p><p>{}</p><p>{}</p>",
            __(ctx, "For more information:"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/users-screen/\">Documentation on Managing Users</a>"),
            __(ctx, "<a href=\"https://wordpress.org/documentation/article/roles-and-capabilities/\">Descriptions of Roles and Capabilities</a>"),
            __(ctx, "<a href=\"https://wordpress.org/support/forums/\">Support forums</a>")
        ));
        let (a, b, c) = (__(ctx, "Filter users list"), __(ctx, "Users list navigation"), __(ctx, "Users list"));
        s.set_screen_reader_content(ctx, &[("heading_views", &a), ("heading_pagination", &b), ("heading_list", &c)]);
    }
    let redirect = if ctx.req.get.as_object().is_none_or(|m| m.is_empty()) && ctx.req.post.as_object().is_none_or(|m| m.is_empty()) {
        "users.php".to_string()
    } else if let Some(r) = req(ctx, "wp_http_referer") {
        remove_query_arg(&["wp_http_referer", "updated", "delete_count"], &r)
    } else {
        "users.php".to_string()
    };

    match table.current_action(ctx).as_deref() {
        Some("promote") => return users_promote(ctx, &redirect),
        Some("dodelete") => return users_dodelete(ctx, &redirect),
        _ => {}
    }

    if get(ctx, "_wp_http_referer").is_some_and(|r| !r.is_empty()) {
        let url = remove_query_arg(&["_wp_http_referer", "_wpnonce"], &ctx.request_uri());
        return Err(redirect_exit(ctx, &url));
    }
    if let Some(action) = table.current_action(ctx)
        && req_nonempty(ctx, "users")
    {
        let screen = table.base.screen_id();
        let sendback = rf_auth::nonces::wp_get_referer(ctx).map(Value::String).unwrap_or(Value::Bool(false));
        let ids: Vec<i64> = req_list(ctx, "users").iter().map(|s| value_intval(&json!(s))).collect();
        let sendback = apply_filters(ctx, &format!("handle_bulk_actions-{screen}"), sendback, &[json!(action), json!(ids)]);
        return Err(safe_redirect_exit(ctx, &to_php_string(&sendback)));
    }

    table.prepare_items(ctx)?;
    let total_pages = table.get_pagination_arg(ctx, "total_pages");
    if pagenum > total_pages && total_pages > 0 {
        let url = add_query_arg(&[("paged", Some(&total_pages.to_string()))], &ctx.request_uri());
        return Err(redirect_exit(ctx, &url));
    }
    admin_header(ctx)?;
    let mut messages: Vec<String> = Vec::new();
    if let Some(update) = get(ctx, "update") {
        let delete_count = get(ctx, "delete_count").map(|s| value_intval(&json!(s))).unwrap_or(0);
        let upd = |m: String| notice(ctx, &m, &["updated"]);
        match update.as_str() {
            "del" | "del_many" => {
                let m = if delete_count == 1 { __(ctx, "User deleted.") } else { _n(ctx, "%s user deleted.", "%s users deleted.", delete_count) };
                messages.push(upd(sprintf(&m, &[&number_format_i18n(ctx, delete_count)])));
            }
            "add" => {
                let mut m = __(ctx, "New user created.");
                if let Some(uid) = get(ctx, "id").filter(|s| truthy(&json!(s)))
                    && can_id(ctx, "edit_user", value_intval(&json!(uid)).max(0) as u64)
                {
                    let url = add_query_arg(
                        &[("wp_http_referer", Some(&urlencode(&ctx.request_uri())))],
                        &self_admin_url(ctx, &format!("user-edit.php?user_id={uid}")),
                    );
                    m.push_str(&format!(" <a href=\"{}\">{}</a>", esc_url(ctx, &url), __(ctx, "Edit user")));
                }
                messages.push(upd(m));
            }
            "resetpassword" => {
                let n = get(ctx, "reset_count").map(|s| value_intval(&json!(s))).unwrap_or(0);
                let m = if n == 1 {
                    __(ctx, "Password reset link sent.")
                } else {
                    _n(ctx, "Password reset links sent to %s user.", "Password reset links sent to %s users.", n)
                };
                messages.push(upd(sprintf(&m, &[&number_format_i18n(ctx, n)])));
            }
            "promote" => messages.push(upd(__(ctx, "Changed roles."))),
            "err_admin_role" => {
                messages.push(notice(ctx, &__(ctx, "You cannot change your own role to one that does not allow managing other users. Your role was not changed."), &["error"]));
                if delete_count > 0 {
                    messages.push(upd(__(ctx, "Other user roles have been changed.")));
                }
            }
            "err_admin_del" => {
                messages.push(notice(ctx, &__(ctx, "You cannot delete the current user."), &["error"]));
                if delete_count > 0 {
                    messages.push(upd(__(ctx, "Other users have been deleted.")));
                }
            }
            "err_missing_reassign" => {
                messages.push(notice(ctx, &__(ctx, "Users could not be deleted because no user was selected for content reassignment."), &["error"]));
                if delete_count > 0 {
                    messages.push(upd(__(ctx, "Other users have been deleted.")));
                }
            }
            "remove" => messages.push(notice(ctx, &__(ctx, "User removed from this site."), &["updated", "fade"])),
            "err_admin_remove" => {
                messages.push(notice(ctx, &__(ctx, "You cannot remove the current user."), &["error"]));
                messages.push(notice(ctx, &__(ctx, "Other users have been removed."), &["updated", "fade"]));
            }
            _ => {}
        }
    }
    e(ctx, "\n\t\t");
    for m in &messages {
        e(ctx, m);
    }
    let title = crate::state::read_state(ctx, |s| s.title.clone()).unwrap_or_default();
    e(ctx, &format!("\n\t\t<div class=\"wrap\">\n\t\t<h1 class=\"wp-heading-inline\">\n\t\t\t{}\t\t</h1>\n\n\t\t", esc_html(ctx, &title)));
    if can(ctx, "create_users") {
        e(ctx, &format!("<a href=\"{}\" class=\"page-title-action\">{}</a>", esc_url(ctx, &admin_url(ctx, "user-new.php")), esc_html__(ctx, "Add User")));
    }
    if !table.usersearch.is_empty() {
        e(ctx, "<span class=\"subtitle\">");
        e(ctx, &sprintf(&__(ctx, "Search results for: %s"), &[&format!("<strong>{}</strong>", esc_html(ctx, &table.usersearch))]));
        e(ctx, "</span>");
    }
    e(ctx, "\n\t\t<hr class=\"wp-header-end\">\n\n\t\t");
    table.views(ctx);
    e(ctx, "\n\t\t<form method=\"get\">\n\n\t\t");
    table.search_box(ctx, &__(ctx, "Search Users"), "user");
    e(ctx, "\n\t\t");
    if req_nonempty(ctx, "role") {
        e(ctx, &format!("\t\t\t<input type=\"hidden\" name=\"role\" value=\"{}\" />\n\t\t", esc_attr(ctx, &req(ctx, "role").unwrap_or_default())));
    }
    e(ctx, "\n\t\t");
    table.display(ctx);
    e(ctx, "\n\t\t</form>\n\n\t\t<div class=\"clear\"></div>\n\t\t</div><!-- .wrap -->\n\t\t");
    admin_footer(ctx);
    Ok(finish(ctx))
}

/// `users.php` `case 'promote'`.
fn users_promote(ctx: &Ctx, redirect: &str) -> RfResult<Response> {
    check_admin_referer(ctx, "bulk-users", "_wpnonce")?;
    if !can(ctx, "promote_users") {
        return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to edit this user."), 403));
    }
    if !req_nonempty(ctx, "users") {
        return Err(redirect_exit(ctx, redirect));
    }
    let mut editable = crate::users::get_editable_roles(ctx);
    editable.insert("none".into(), __(ctx, "&mdash; No role for this site &mdash;"));
    let mut role = req(ctx, "new_role").unwrap_or_default();
    if role.is_empty() || !editable.get(&role).is_some_and(|n| !n.is_empty()) {
        return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to give users that role."), 403));
    }
    if role == "none" {
        role.clear();
    }
    let ids: Vec<u64> = req_list(ctx, "users").iter().map(|s| value_intval(&json!(s)).max(0) as u64).collect();
    let mut update = "promote";
    let me = ctx.current_user_id();
    for id in ids {
        if !can_id(ctx, "promote_user", id) {
            return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to edit this user."), 403));
        }
        if id == me {
            if role.is_empty() {
                return Err(die_status(ctx, &__(ctx, "Sorry, you cannot remove your own role."), 403));
            }
            let has = rf_models::roles::wp_roles(ctx)
                .borrow()
                .role_objects
                .get(&role)
                .is_some_and(|r| r.capabilities.get("promote_users").copied().unwrap_or(false));
            if has {
                continue;
            }
            update = "err_admin_role";
            continue;
        }
        if let Some(mut u) = rf_models::users::get_userdata(ctx, id)? {
            rf_models::users::user_set_role(ctx, &mut u, &role)?;
        }
    }
    Err(redirect_exit(ctx, &add_query_arg(&[("update", Some(update))], redirect)))
}

/// `users.php` `case 'dodelete'`.
fn users_dodelete(ctx: &Ctx, redirect: &str) -> RfResult<Response> {
    check_admin_referer(ctx, "delete-users", "_wpnonce")?;
    if !req_nonempty(ctx, "users") {
        return Err(redirect_exit(ctx, redirect));
    }
    let ids: Vec<u64> = req_list(ctx, "users").iter().map(|s| value_intval(&json!(s)).max(0) as u64).collect();
    if !req_nonempty(ctx, "delete_option") {
        let list = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join("&users[]=");
        let url = self_admin_url(ctx, &format!("users.php?action=delete&users[]={list}&error=true"));
        let url = rf_auth::nonces::wp_nonce_url(ctx, &url, "bulk-users", "_wpnonce").replace("&amp;", "&");
        return Err(redirect_exit(ctx, &url));
    }
    if !can(ctx, "delete_users") {
        return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to delete users."), 403));
    }
    let mut update = "del";
    let mut delete_count = 0;
    let me = ctx.current_user_id();
    let opt_for = |name: &str, id: u64| -> String {
        ctx.req.param_value(name).and_then(|v| v.get(id.to_string()).cloned()).map(|v| to_php_string(&v)).unwrap_or_default()
    };
    for id in ids {
        if !can_id(ctx, "delete_user", id) {
            return Err(die_status(ctx, &__(ctx, "Sorry, you are not allowed to delete that user."), 403));
        }
        if id == me {
            update = "err_admin_del";
            continue;
        }
        let option = opt_for("delete_option", id);
        let reassign = opt_for("reassign_user", id);
        if option == "reassign" && !truthy(&json!(reassign)) {
            update = "err_missing_reassign";
            continue;
        }
        match option.as_str() {
            "delete" => {
                rf_models::users::wp_delete_user(ctx, id, None)?;
            }
            "reassign" => {
                rf_models::users::wp_delete_user(ctx, id, Some(value_intval(&json!(reassign)).max(0) as u64))?;
            }
            _ => {}
        }
        delete_count += 1;
    }
    let url = add_query_arg(&[("delete_count", Some(&delete_count.to_string())), ("update", Some(update))], redirect);
    Err(redirect_exit(ctx, &url))
}
