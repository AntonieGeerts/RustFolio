//! The Blogger, MetaWeblog and MovableType APIs of `wp_xmlrpc_server` (`blogger.*`,
//! `metaWeblog.*`, `mt.*`).

use crate::bridges;
use crate::compat::{self, sprintf, t};
use crate::methods::date_created;
use crate::php;
use crate::prepare::{post_category_ids, post_tags};
use crate::server::{
    MethodResult, WpXmlrpcServer, arg, ixr_error, login_or_return, min_args_or_return, s,
};
use rf_core::hooks::{apply_filters, do_action};
use rf_core::{Ctx, RfResult, Value};
use rf_models::Post;
use rf_models::capabilities::current_user_can;
use serde_json::{Map, json};

fn can(ctx: &Ctx, cap: &str) -> bool {
    current_user_can(ctx, cap, &[])
}

fn can_id(ctx: &Ctx, cap: &str, id: impl Into<Value>) -> bool {
    current_user_can(ctx, cap, &[id.into()])
}

fn get_post(ctx: &Ctx, id: i64) -> RfResult<Option<Post>> {
    if id <= 0 {
        return Ok(None);
    }
    rf_models::posts::get_post(ctx, id as u64)
}

/// `mt_allow_comments` / `mt_allow_pings` → comment/ping status (`mw_newPost()` /
/// `mw_editPost()`). `comments`: true for comments (0 and 2 mean closed), false for pings.
fn allow_status(ctx: &Ctx, v: &Value, post_type: &str, comments: bool) -> String {
    let default = || {
        rf_models::posts::insert::get_default_comment_status(
            ctx,
            post_type,
            if comments { "comment" } else { "pingback" },
        )
    };
    if !php::is_numeric_value(v) {
        match s(v).as_str() {
            "closed" => "closed".into(),
            "open" => "open".into(),
            _ => default(),
        }
    } else {
        match php::int_cast(v) {
            0 => "closed".into(),
            2 if comments => "closed".into(),
            1 => "open".into(),
            _ => default(),
        }
    }
}

/// `implode( ',', wp_get_post_categories( $post_id ) )`.
fn category_csv(ctx: &Ctx, post_id: u64) -> RfResult<String> {
    Ok(post_category_ids(ctx, post_id)?
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(","))
}

/// The tag names of a post joined with ", " (`''` without tags).
fn tag_names(ctx: &Ctx, post_id: u64) -> RfResult<String> {
    Ok(post_tags(ctx, post_id)?
        .into_iter()
        .map(|t| t.name)
        .collect::<Vec<_>>()
        .join(", "))
}

/// `get_cat_ID()` for each category name of a `categories` array.
fn category_ids(ctx: &Ctx, cs: &Value) -> RfResult<Vec<Value>> {
    let mut out = Vec::new();
    let names = php::index(cs, "categories");
    if php::is_array(&names) {
        for cat in php::values(&names) {
            out.push(json!(rf_models::terms::get_cat_ID(ctx, &s(&cat))?));
        }
    }
    Ok(out)
}

/// `mt_tb_ping_urls` → the `to_ping` string.
fn to_ping(cs: &Value) -> String {
    let v = php::index(cs, "mt_tb_ping_urls");
    if php::is_array(&v) {
        php::values(&v).iter().map(s).collect::<Vec<_>>().join(" ")
    } else {
        s(&v)
    }
}

impl WpXmlrpcServer {
    // ---------------------------------------------------------------------------------------
    // Blogger API
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::blogger_getUsersBlogs( $args )` (single site).
    pub fn blogger_get_users_blogs(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 3);
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "blogger.getUsersBlogs", &args);
        let is_admin = can(ctx, "manage_options");
        Ok(json!([{
            "isAdmin": is_admin,
            "url": format!("{}/", rf_core::options::get_option_str(ctx, "home")),
            "blogid": "1",
            "blogName": rf_core::options::get_option(ctx, "blogname"),
            "xmlrpc": rf_core::links::site_url_scheme(ctx, "xmlrpc.php", Some("rpc")),
        }]))
    }

    /// `wp_xmlrpc_server::blogger_getUserInfo( $args )`.
    pub fn blogger_get_user_info(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let user = login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you are not allowed to access user data on this site.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "blogger.getUserInfo", &args);
        Ok(json!({
            "nickname": compat::user_meta(ctx, user.id, "nickname"),
            "userid": user.id,
            "url": user.user_url,
            "lastname": compat::user_meta(ctx, user.id, "last_name"),
            "firstname": compat::user_meta(ctx, user.id, "first_name"),
        }))
    }

    /// `wp_xmlrpc_server::blogger_getPost( $args )`.
    pub fn blogger_get_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 1));
        login_or_return!(self, ctx, arg(&args, 2), arg(&args, 3));
        let Some(post) = get_post(ctx, post_id)? else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this post."),
            ));
        }
        self.xmlrpc_call(ctx, "blogger.getPost", &args);
        self.blogger_struct(ctx, &post)
    }

    /// The struct of `blogger_getPost()` / `blogger_getRecentPosts()`.
    fn blogger_struct(&self, ctx: &Ctx, post: &Post) -> RfResult<Value> {
        let content = format!(
            "<title>{}</title><category>{}</category>{}",
            php::wp_unslash(&post.post_title),
            category_csv(ctx, post.id)?,
            php::wp_unslash(&post.post_content)
        );
        Ok(json!({
            "userid": post.post_author.to_string(),
            "dateCreated": Self::convert_date(ctx, &post.post_date),
            "content": content,
            "postid": post.id.to_string(),
        }))
    }

    /// `wp_xmlrpc_server::blogger_getRecentPosts( $args )`.
    pub fn blogger_get_recent_posts(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let query = if php::isset(&args, "4") {
            json!({"numberposts": php::absint(&arg(&args, 4))})
        } else {
            json!({})
        };
        login_or_return!(self, ctx, arg(&args, 2), arg(&args, 3));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit posts."),
            ));
        }
        self.xmlrpc_call(ctx, "blogger.getRecentPosts", &args);
        let posts = rf_models::posts::query::wp_get_recent_posts(ctx, &query)?;
        if posts.is_empty() {
            self.error = ixr_error(
                500,
                &t(
                    ctx,
                    "No posts found or an error occurred while retrieving posts.",
                ),
            );
            return Ok(self.error.clone());
        }
        let mut out = Vec::new();
        for p in &posts {
            if !can_id(ctx, "edit_post", p.id) {
                continue;
            }
            out.push(self.blogger_struct(ctx, p)?);
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::blogger_newPost( $args )`.
    pub fn blogger_new_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let content_v = arg(&args, 4);
        let content = s(&content_v);
        let publish = php::truthy(&arg(&args, 5));
        let user = login_or_return!(self, ctx, arg(&args, 2), arg(&args, 3));
        self.xmlrpc_call(ctx, "blogger.newPost", &args);
        let cap = if publish {
            "publish_posts"
        } else {
            "edit_posts"
        };
        let create = rf_models::post_types::get_post_type_object(ctx, "post")
            .map(|p| p.cap_of("create_posts").to_string())
            .unwrap_or_default();
        if !can(ctx, &create) || !can(ctx, cap) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to post on this site."),
            ));
        }
        // `xmlrpc_getposttitle()`: `preg_match()` on an array / object.
        crate::server::php_string_arg(ctx, "preg_match", &content_v)?;
        let post_content = compat::xmlrpc_removepostdata(&content);
        let category = match compat::xmlrpc_getpostcategory(&content) {
            Some(c) => json!(c),
            None => json!(false),
        };
        let data = json!({
            "post_author": user.id,
            "post_date": rf_l10n::current_time(ctx, "mysql", false),
            "post_date_gmt": rf_l10n::current_time(ctx, "mysql", true),
            "post_content": post_content,
            "post_title": compat::xmlrpc_getposttitle(&content),
            "post_category": category,
            "post_status": if publish { "publish" } else { "draft" },
        });
        let post_id = match rf_models::posts::insert::wp_insert_post(ctx, &data, true)? {
            Ok(id) if id != 0 => id,
            _ => {
                return Ok(ixr_error(
                    500,
                    &t(ctx, "Sorry, the post could not be created."),
                ));
            }
        };
        self.attach_uploads(ctx, post_id, &post_content)?;
        do_action(
            ctx,
            "xmlrpc_call_success_blogger_newPost",
            &[json!(post_id), php::wp_slash_value(&args)],
        );
        Ok(json!(post_id))
    }

    /// `wp_xmlrpc_server::blogger_editPost( $args )`.
    pub fn blogger_edit_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 1));
        let content_v = arg(&args, 4);
        let content = s(&content_v);
        let publish = php::truthy(&arg(&args, 5));
        login_or_return!(self, ctx, arg(&args, 2), arg(&args, 3));
        self.xmlrpc_call(ctx, "blogger.editPost", &args);
        let Some(actual) = get_post(ctx, post_id)?.filter(|p| p.post_type == "post") else {
            return Ok(ixr_error(404, &t(ctx, "Sorry, no such post.")));
        };
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this post."),
            ));
        }
        if actual.post_status == "publish" && !can(ctx, "publish_posts") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to publish this post."),
            ));
        }
        // `xmlrpc_removepostdata()`: `trim()` of what `preg_replace()` returned.
        crate::server::php_string_arg(ctx, "trim", &content_v)?;
        let post_content = compat::xmlrpc_removepostdata(&content);
        let category = match compat::xmlrpc_getpostcategory(&content) {
            Some(c) => json!(c),
            None => json!(false),
        };
        let data = json!({
            "ID": actual.id,
            "post_content": post_content,
            "post_title": compat::xmlrpc_getposttitle(&content),
            "post_category": category,
            "post_status": if publish { "publish" } else { "draft" },
            "post_excerpt": actual.post_excerpt,
        });
        match rf_models::posts::insert::wp_update_post(ctx, &data, true)? {
            Ok(id) if id != 0 => {}
            _ => {
                return Ok(ixr_error(
                    500,
                    &t(ctx, "Sorry, the post could not be updated."),
                ));
            }
        }
        self.attach_uploads(ctx, actual.id, &post_content)?;
        do_action(
            ctx,
            "xmlrpc_call_success_blogger_editPost",
            &[json!(post_id), php::wp_slash_value(&args)],
        );
        Ok(json!(true))
    }

    /// `wp_xmlrpc_server::blogger_deletePost( $args )`.
    pub fn blogger_delete_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 1));
        login_or_return!(self, ctx, arg(&args, 2), arg(&args, 3));
        self.xmlrpc_call(ctx, "blogger.deletePost", &args);
        if get_post(ctx, post_id)?.is_none_or(|p| p.post_type != "post") {
            return Ok(ixr_error(404, &t(ctx, "Sorry, no such post.")));
        }
        if !can_id(ctx, "delete_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to delete this post."),
            ));
        }
        if rf_models::posts::delete::wp_delete_post(ctx, post_id as u64, false)?.is_none() {
            return Ok(ixr_error(
                500,
                &t(ctx, "Sorry, the post could not be deleted."),
            ));
        }
        do_action(
            ctx,
            "xmlrpc_call_success_blogger_deletePost",
            &[json!(post_id), php::wp_slash_value(&args)],
        );
        Ok(json!(true))
    }

    // ---------------------------------------------------------------------------------------
    // MetaWeblog API
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::mw_newPost( $args )`.
    pub fn mw_new_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let mut cs = arg(&args, 3);
        let publish = php::truthy(&arg(&args, 4));
        let user = login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "metaWeblog.newPost", &args);
        crate::server::php_isset_offset(ctx, &cs)?;
        let mut page_template = String::new();
        let status_is_publish = |k: &str| php::isset(&cs, k) && s(&php::index(&cs, k)) == "publish";
        let (cap, error_message, post_type) = if !php::empty(&php::index(&cs, "post_type")) {
            match s(&php::index(&cs, "post_type")).as_str() {
                "page" => {
                    let cap = if publish || status_is_publish("page_status") {
                        "publish_pages"
                    } else {
                        "edit_pages"
                    };
                    if !php::empty(&php::index(&cs, "wp_page_template")) {
                        page_template = s(&php::index(&cs, "wp_page_template"));
                    }
                    (
                        cap,
                        t(
                            ctx,
                            "Sorry, you are not allowed to publish pages on this site.",
                        ),
                        "page",
                    )
                }
                "post" => {
                    let cap = if publish || status_is_publish("post_status") {
                        "publish_posts"
                    } else {
                        "edit_posts"
                    };
                    (
                        cap,
                        t(
                            ctx,
                            "Sorry, you are not allowed to publish posts on this site.",
                        ),
                        "post",
                    )
                }
                _ => return Ok(ixr_error(401, &t(ctx, "Invalid post type."))),
            }
        } else {
            let cap = if publish || status_is_publish("post_status") {
                "publish_posts"
            } else {
                "edit_posts"
            };
            (
                cap,
                t(
                    ctx,
                    "Sorry, you are not allowed to publish posts on this site.",
                ),
                "post",
            )
        };
        let create = rf_models::post_types::get_post_type_object(ctx, post_type)
            .map(|p| p.cap_of("create_posts").to_string())
            .unwrap_or_default();
        if !can(ctx, &create) {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you are not allowed to publish posts on this site.",
                ),
            ));
        }
        if !can(ctx, cap) {
            return Ok(ixr_error(401, &error_message));
        }
        if php::isset(&cs, "wp_post_format") {
            let f =
                rf_formatting::sanitize::sanitize_key(ctx, &s(&php::index(&cs, "wp_post_format")));
            php::set(&mut cs, "wp_post_format", json!(f));
            if !rf_models::posts::formats::get_post_format_strings().contains_key(f.as_str()) {
                return Ok(ixr_error(404, &t(ctx, "Invalid post format.")));
            }
        }
        let opt = |k: &str, d: Value| {
            if php::isset(&cs, k) {
                php::index(&cs, k)
            } else {
                d
            }
        };
        let post_name = opt("wp_slug", Value::Null);
        let post_password = opt("wp_password", json!(""));
        let post_parent = opt("wp_page_parent_id", json!(0));
        let menu_order = opt("wp_page_order", json!(0));
        let mut post_author = json!(user.id);
        if php::isset(&cs, "wp_author_id")
            && user.id as i64 != php::int_cast(&php::index(&cs, "wp_author_id"))
        {
            match post_type {
                "post" => {
                    if !can(ctx, "edit_others_posts") {
                        return Ok(ixr_error(
                            401,
                            &t(
                                ctx,
                                "Sorry, you are not allowed to create posts as this user.",
                            ),
                        ));
                    }
                }
                "page" => {
                    if !can(ctx, "edit_others_pages") {
                        return Ok(ixr_error(
                            401,
                            &t(
                                ctx,
                                "Sorry, you are not allowed to create pages as this user.",
                            ),
                        ));
                    }
                }
                _ => return Ok(ixr_error(401, &t(ctx, "Invalid post type."))),
            }
            let aid = php::int_cast(&php::index(&cs, "wp_author_id"));
            if aid <= 0 || rf_models::users::get_userdata(ctx, aid as u64)?.is_none() {
                return Ok(ixr_error(404, &t(ctx, "Invalid author ID.")));
            }
            post_author = php::index(&cs, "wp_author_id");
        }
        let post_title = opt("title", json!(""));
        let mut post_content = s(&opt("description", json!("")));
        let mut post_status = json!(if publish { "publish" } else { "draft" });
        let sk = format!("{post_type}_status");
        if php::isset(&cs, &sk)
            && matches!(
                s(&php::index(&cs, &sk)).as_str(),
                "draft" | "pending" | "private" | "publish"
            )
        {
            post_status = php::index(&cs, &sk);
        }
        let post_excerpt = opt("mt_excerpt", json!(""));
        let post_more = opt("mt_text_more", json!(""));
        let tags_input = opt("mt_keywords", json!([]));
        let comment_status = if php::isset(&cs, "mt_allow_comments") {
            allow_status(ctx, &php::index(&cs, "mt_allow_comments"), post_type, true)
        } else {
            rf_models::posts::insert::get_default_comment_status(ctx, post_type, "comment")
        };
        let ping_status = if php::isset(&cs, "mt_allow_pings") {
            allow_status(ctx, &php::index(&cs, "mt_allow_pings"), post_type, false)
        } else {
            rf_models::posts::insert::get_default_comment_status(ctx, post_type, "pingback")
        };
        if php::truthy(&post_more) {
            post_content = format!("{post_content}<!--more-->{}", s(&post_more));
        }
        let to_ping = if php::isset(&cs, "mt_tb_ping_urls") {
            to_ping(&cs)
        } else {
            String::new()
        };
        let created = date_created(
            ctx,
            &php::index(&cs, "date_created_gmt"),
            &php::index(&cs, "dateCreated"),
        )?;
        let (mut post_date, mut post_date_gmt) = (String::new(), String::new());
        if let Some(dc) = created.filter(|d| !d.is_empty() && d != "0") {
            post_date = rf_l10n::iso8601_to_datetime(ctx, &dc, "user").unwrap_or_default();
            post_date_gmt = rf_l10n::iso8601_to_datetime(ctx, &dc, "gmt").unwrap_or_default();
        }
        let post_category = category_ids(ctx, &cs)?;
        let post_id = compat::get_default_post_to_edit(ctx, post_type)?;
        let mut postdata = json!({
            "post_author": post_author, "post_date": post_date, "post_date_gmt": post_date_gmt,
            "post_content": post_content, "post_title": post_title, "post_category": post_category,
            "post_status": post_status, "post_excerpt": post_excerpt, "comment_status": comment_status,
            "ping_status": ping_status, "to_ping": to_ping, "post_type": post_type, "post_name": post_name,
            "post_password": post_password, "post_parent": post_parent, "menu_order": menu_order,
            "tags_input": tags_input, "page_template": page_template,
        });
        php::set(&mut postdata, "ID", json!(post_id));
        if post_type == "post" && php::isset(&cs, "sticky") {
            let mut data = postdata.clone();
            php::set(&mut data, "sticky", php::index(&cs, "sticky"));
            if let Some(e) = self.toggle_sticky(ctx, &data, false)? {
                return Ok(e);
            }
        }
        if php::isset(&cs, "custom_fields") {
            self.set_custom_fields(ctx, post_id, &php::index(&cs, "custom_fields"))?;
        }
        if php::isset(&cs, "wp_post_thumbnail") {
            if !rf_models::attachments::set_post_thumbnail(
                ctx,
                post_id,
                php::absint(&php::index(&cs, "wp_post_thumbnail")),
            )? {
                return Ok(ixr_error(404, &t(ctx, "Invalid attachment ID.")));
            }
            php::unset(&mut cs, "wp_post_thumbnail");
        }
        let enclosure = php::index(&cs, "enclosure");
        self.add_enclosure_if_new(ctx, post_id, &enclosure)?;
        self.attach_uploads(ctx, post_id, &post_content)?;
        if php::isset(&cs, "wp_post_format") {
            let _ = rf_models::posts::formats::set_post_format(
                ctx,
                post_id,
                &s(&php::index(&cs, "wp_post_format")),
            )?;
        }
        crate::server::check_post_text_fields(ctx, &postdata)?;
        let post_id = match rf_models::posts::insert::wp_insert_post(ctx, &postdata, true)? {
            Err(e) => return Ok(ixr_error(500, e.get_error_message())),
            Ok(0) => {
                return Ok(ixr_error(
                    500,
                    &t(ctx, "Sorry, the post could not be created."),
                ));
            }
            Ok(id) => id,
        };
        do_action(
            ctx,
            "xmlrpc_call_success_mw_newPost",
            &[json!(post_id), php::wp_slash_value(&args)],
        );
        Ok(json!(post_id.to_string()))
    }

    /// `wp_xmlrpc_server::mw_editPost( $args )`.
    pub fn mw_edit_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 0));
        let mut cs = arg(&args, 3);
        let publish = php::truthy(&arg(&args, 4));
        let user = login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "metaWeblog.editPost", &args);
        let Some(pd) = get_post(ctx, post_id)?.filter(|p| p.id != 0) else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this post."),
            ));
        }
        if pd.post_type != "post" && pd.post_type != "page" {
            return Ok(ixr_error(401, &t(ctx, "Invalid post type.")));
        }
        crate::server::php_isset_offset(ctx, &cs)?;
        if !php::empty(&php::index(&cs, "post_type"))
            && s(&php::index(&cs, "post_type")) != pd.post_type
        {
            return Ok(ixr_error(401, &t(ctx, "The post type may not be changed.")));
        }
        if php::isset(&cs, "wp_post_format") {
            let f =
                rf_formatting::sanitize::sanitize_key(ctx, &s(&php::index(&cs, "wp_post_format")));
            php::set(&mut cs, "wp_post_format", json!(f));
            if !rf_models::posts::formats::get_post_format_strings().contains_key(f.as_str()) {
                return Ok(ixr_error(404, &t(ctx, "Invalid post format.")));
            }
        }
        let post_type = pd.post_type.clone();
        let opt = |k: &str, d: Value| {
            if php::isset(&cs, k) {
                php::index(&cs, k)
            } else {
                d
            }
        };
        let post_name = opt("wp_slug", json!(pd.post_name));
        let post_password = opt("wp_password", json!(pd.post_password));
        let post_parent = opt("wp_page_parent_id", json!(pd.post_parent));
        let menu_order = opt("wp_page_order", json!(pd.menu_order));
        let page_template =
            if !php::empty(&php::index(&cs, "wp_page_template")) && post_type == "page" {
                s(&php::index(&cs, "wp_page_template"))
            } else {
                String::new()
            };
        let mut post_author = json!(pd.post_author.to_string());
        if php::isset(&cs, "wp_author_id") {
            let wa = php::int_cast(&php::index(&cs, "wp_author_id"));
            if user.id as i64 != wa || user.id != pd.post_author {
                match post_type.as_str() {
                    "post" => {
                        if !can(ctx, "edit_others_posts") {
                            return Ok(ixr_error(
                                401,
                                &t(
                                    ctx,
                                    "Sorry, you are not allowed to change the post author as this user.",
                                ),
                            ));
                        }
                    }
                    "page" => {
                        if !can(ctx, "edit_others_pages") {
                            return Ok(ixr_error(
                                401,
                                &t(
                                    ctx,
                                    "Sorry, you are not allowed to change the page author as this user.",
                                ),
                            ));
                        }
                    }
                    _ => return Ok(ixr_error(401, &t(ctx, "Invalid post type."))),
                }
                post_author = php::index(&cs, "wp_author_id");
            }
        }
        let mut comment_status = pd.comment_status.clone();
        if php::isset(&cs, "mt_allow_comments") {
            comment_status =
                allow_status(ctx, &php::index(&cs, "mt_allow_comments"), &post_type, true);
        }
        let mut ping_status = pd.ping_status.clone();
        if php::isset(&cs, "mt_allow_pings") {
            ping_status = allow_status(ctx, &php::index(&cs, "mt_allow_pings"), &post_type, false);
        }
        let post_title = opt("title", json!(pd.post_title));
        let mut post_content = s(&opt("description", json!(pd.post_content)));
        let post_category = category_ids(ctx, &cs)?;
        let post_excerpt = opt("mt_excerpt", json!(pd.post_excerpt));
        let post_more = opt("mt_text_more", json!(""));
        let mut post_status = json!(if publish { "publish" } else { "draft" });
        let sk = format!("{post_type}_status");
        if php::isset(&cs, &sk) {
            let v = php::index(&cs, &sk);
            if matches!(s(&v).as_str(), "draft" | "pending" | "private" | "publish") {
                post_status = v;
            }
        }
        let tags_input = opt("mt_keywords", json!([]));
        let ps = s(&post_status);
        if ps == "publish" || ps == "private" {
            if post_type == "page" && !can(ctx, "publish_pages") {
                return Ok(ixr_error(
                    401,
                    &t(ctx, "Sorry, you are not allowed to publish this page."),
                ));
            } else if !can(ctx, "publish_posts") {
                return Ok(ixr_error(
                    401,
                    &t(ctx, "Sorry, you are not allowed to publish this post."),
                ));
            }
        }
        if php::truthy(&post_more) {
            post_content = format!("{post_content}<!--more-->{}", s(&post_more));
        }
        let to_ping = if php::isset(&cs, "mt_tb_ping_urls") {
            to_ping(&cs)
        } else {
            String::new()
        };
        let created = date_created(
            ctx,
            &php::index(&cs, "date_created_gmt"),
            &php::index(&cs, "dateCreated"),
        )?;
        let (post_date, post_date_gmt, edit_date) =
            match created.filter(|d| !d.is_empty() && d != "0") {
                Some(dc) => (
                    rf_l10n::iso8601_to_datetime(ctx, &dc, "user").unwrap_or_default(),
                    rf_l10n::iso8601_to_datetime(ctx, &dc, "gmt").unwrap_or_default(),
                    true,
                ),
                None => (pd.post_date.clone(), pd.post_date_gmt.clone(), false),
            };
        let newpost = json!({
            "ID": pd.id, "post_content": post_content, "post_title": post_title, "post_category": post_category,
            "post_status": post_status, "post_excerpt": post_excerpt, "comment_status": comment_status,
            "ping_status": ping_status, "edit_date": edit_date, "post_date": post_date, "post_date_gmt": post_date_gmt,
            "to_ping": to_ping, "post_name": post_name, "post_password": post_password, "post_parent": post_parent,
            "menu_order": menu_order, "post_author": post_author, "tags_input": tags_input, "page_template": page_template,
        });
        crate::server::check_post_text_fields(ctx, &newpost)?;
        match rf_models::posts::insert::wp_update_post(ctx, &newpost, true)? {
            Err(e) => return Ok(ixr_error(500, e.get_error_message())),
            Ok(0) => {
                return Ok(ixr_error(
                    500,
                    &t(ctx, "Sorry, the post could not be updated."),
                ));
            }
            Ok(_) => {}
        }
        if post_type == "post" && php::isset(&cs, "sticky") {
            let mut data = newpost.clone();
            php::set(&mut data, "sticky", php::index(&cs, "sticky"));
            php::set(&mut data, "post_type", json!("post"));
            if let Some(e) = self.toggle_sticky(ctx, &data, true)? {
                return Ok(e);
            }
        }
        if php::isset(&cs, "custom_fields") {
            self.set_custom_fields(ctx, pd.id, &php::index(&cs, "custom_fields"))?;
        }
        if php::isset(&cs, "wp_post_thumbnail") {
            let th = php::index(&cs, "wp_post_thumbnail");
            if php::empty(&th) {
                rf_models::attachments::delete_post_thumbnail(ctx, pd.id)?;
            } else if !rf_models::attachments::set_post_thumbnail(ctx, pd.id, php::absint(&th))? {
                return Ok(ixr_error(404, &t(ctx, "Invalid attachment ID.")));
            }
            php::unset(&mut cs, "wp_post_thumbnail");
        }
        let enclosure = php::index(&cs, "enclosure");
        self.add_enclosure_if_new(ctx, pd.id, &enclosure)?;
        self.attach_uploads(ctx, pd.id, &post_content)?;
        if php::isset(&cs, "wp_post_format") {
            let _ = rf_models::posts::formats::set_post_format(
                ctx,
                pd.id,
                &s(&php::index(&cs, "wp_post_format")),
            )?;
        }
        do_action(
            ctx,
            "xmlrpc_call_success_mw_editPost",
            &[json!(post_id), php::wp_slash_value(&args)],
        );
        Ok(json!(true))
    }

    /// The MetaWeblog post struct shared by `mw_getPost()` / `mw_getRecentPosts()`.
    fn mw_struct(&self, ctx: &Ctx, p: &Post, recent: bool) -> RfResult<Value> {
        let (main, extended, more_text) = crate::compat::get_extended(&p.post_content);
        let link = match bridges::get_permalink_id(ctx, p.id) {
            Some(l) => json!(l),
            None => Value::Bool(false),
        };
        let author = rf_models::users::get_userdata(ctx, p.post_author)?;
        let status = if p.post_status == "future" {
            "publish".to_string()
        } else {
            p.post_status.clone()
        };
        let format = rf_models::posts::formats::get_post_format(ctx, p.id)?
            .filter(|f| !f.is_empty() && f != "0")
            .unwrap_or_else(|| "standard".into());
        let mut m = Map::new();
        m.insert("dateCreated".into(), Self::convert_date(ctx, &p.post_date));
        m.insert("userid".into(), json!(p.post_author.to_string()));
        m.insert(
            "postid".into(),
            if recent {
                json!(p.id.to_string())
            } else {
                json!(p.id)
            },
        );
        m.insert("description".into(), json!(main));
        m.insert("title".into(), json!(p.post_title));
        m.insert("link".into(), link.clone());
        m.insert("permaLink".into(), link);
        m.insert(
            "categories".into(),
            Value::Array(Self::category_names(ctx, p.id)?),
        );
        m.insert("mt_excerpt".into(), json!(p.post_excerpt));
        m.insert("mt_text_more".into(), json!(extended));
        m.insert("wp_more_text".into(), json!(more_text));
        m.insert(
            "mt_allow_comments".into(),
            json!(i64::from(p.comment_status == "open")),
        );
        m.insert(
            "mt_allow_pings".into(),
            json!(i64::from(p.ping_status == "open")),
        );
        m.insert("mt_keywords".into(), json!(tag_names(ctx, p.id)?));
        m.insert("wp_slug".into(), json!(p.post_name));
        m.insert("wp_password".into(), json!(p.post_password));
        m.insert(
            "wp_author_id".into(),
            json!(
                author
                    .as_ref()
                    .map(|a| a.id.to_string())
                    .unwrap_or_default()
            ),
        );
        m.insert(
            "wp_author_display_name".into(),
            author
                .as_ref()
                .map(|a| json!(a.display_name))
                .unwrap_or(Value::Null),
        );
        m.insert(
            "date_created_gmt".into(),
            Self::convert_date_gmt(ctx, &p.post_date_gmt, &p.post_date),
        );
        m.insert("post_status".into(), json!(status));
        m.insert("custom_fields".into(), self.get_custom_fields(ctx, p.id)?);
        m.insert("wp_post_format".into(), json!(format));
        if recent {
            m.insert(
                "date_modified".into(),
                Self::convert_date(ctx, &p.post_modified),
            );
            m.insert(
                "date_modified_gmt".into(),
                Self::convert_date_gmt(ctx, &p.post_modified_gmt, &p.post_modified),
            );
            m.insert(
                "sticky".into(),
                json!(p.post_type == "post" && rf_models::posts::is_sticky(ctx, p.id)),
            );
            m.insert(
                "wp_post_thumbnail".into(),
                Self::thumbnail_value(ctx, p.id)?,
            );
        } else {
            m.insert(
                "sticky".into(),
                json!(rf_models::posts::is_sticky(ctx, p.id)),
            );
            m.insert(
                "date_modified".into(),
                Self::convert_date(ctx, &p.post_modified),
            );
            m.insert(
                "date_modified_gmt".into(),
                Self::convert_date_gmt(ctx, &p.post_modified_gmt, &p.post_modified),
            );
            // The first enclosure of the post (`get_post_custom()` order).
            let custom = rf_models::meta::get_post_custom(ctx, p.id)?;
            if let Some(encs) = custom.get("enclosure")
                && let Some(enc) = php::values(encs).first()
            {
                let data: Vec<String> = s(enc).split('\n').map(str::to_string).collect();
                let part = |i: usize| data.get(i).cloned().unwrap_or_default();
                m.insert(
                    "enclosure".into(),
                    json!({
                        "url": php::php_trim(&php::htmlspecialchars(&part(0))),
                        "length": php::int_cast_str(php::php_trim(&part(1))),
                        "type": php::php_trim(&part(2)),
                    }),
                );
            }
            m.insert(
                "wp_post_thumbnail".into(),
                Self::thumbnail_value(ctx, p.id)?,
            );
        }
        Ok(Value::Object(m))
    }

    /// `wp_xmlrpc_server::mw_getPost( $args )`.
    pub fn mw_get_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 0));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        let Some(p) = get_post(ctx, post_id)? else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this post."),
            ));
        }
        self.xmlrpc_call(ctx, "metaWeblog.getPost", &args);
        if p.post_date.is_empty() {
            return Ok(ixr_error(404, &t(ctx, "Sorry, no such post.")));
        }
        self.mw_struct(ctx, &p, false)
    }

    /// `wp_xmlrpc_server::mw_getRecentPosts( $args )`.
    pub fn mw_get_recent_posts(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let query = if php::isset(&args, "3") {
            json!({"numberposts": php::absint(&arg(&args, 3))})
        } else {
            json!({})
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit posts."),
            ));
        }
        self.xmlrpc_call(ctx, "metaWeblog.getRecentPosts", &args);
        let posts = rf_models::posts::query::wp_get_recent_posts(ctx, &query)?;
        let mut out = Vec::new();
        for p in &posts {
            if !can_id(ctx, "edit_post", p.id) {
                continue;
            }
            out.push(self.mw_struct(ctx, p, true)?);
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::mw_getCategories( $args )`.
    pub fn mw_get_categories(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you must be able to edit posts on this site in order to view categories.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "metaWeblog.getCategories", &args);
        let mut out = Vec::new();
        for cat in rf_models::terms::get_categories(ctx, &json!({"get": "all"}))? {
            out.push(json!({
                "categoryId": cat.term_id,
                "parentId": cat.parent,
                "description": cat.name,
                "categoryDescription": cat.description,
                "categoryName": cat.name,
                "htmlUrl": rf_formatting::escape::esc_html(ctx, &bridges::get_term_link(ctx, &cat)),
                "rssUrl": rf_formatting::escape::esc_html(ctx, &bridges::get_term_feed_link(ctx, &cat, "rss2")),
            }));
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::mw_newMediaObject( $args )` (`wp_upload_bits()` and
    /// `wp_generate_attachment_metadata()` go through [`crate::bridges`]).
    pub fn mw_new_media_object(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let data = arg(&args, 3);
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "metaWeblog.newMediaObject", &args);
        if !can(ctx, "upload_files") {
            self.error = ixr_error(401, &t(ctx, "Sorry, you are not allowed to upload files."));
            return Ok(self.error.clone());
        }
        let str_or = |k: &str, null_ok: bool| -> bool {
            let v = php::index(&data, k);
            if v.is_null() {
                null_ok
            } else {
                php::is_string(&v)
            }
        };
        if !php::is_array(&data)
            || !str_or("name", false)
            || !str_or("type", true)
            || !str_or("bits", true)
        {
            return Ok(ixr_error(400, &t(ctx, "Invalid attachment data.")));
        }
        let name = rf_formatting::sanitize::sanitize_file_name(ctx, &s(&php::index(&data, "name")));
        if name.is_empty() {
            return Ok(ixr_error(400, &t(ctx, "Invalid attachment data.")));
        }
        let mime = s(&php::index(&data, "type"));
        let bits = php::php_bytes(&php::index(&data, "bits")).unwrap_or_default();
        let upload_err = apply_filters(ctx, "pre_upload_error", Value::Bool(false), &[]);
        if php::truthy(&upload_err) {
            return Ok(ixr_error(500, &s(&upload_err)));
        }
        let upload = bridges::wp_upload_bits(ctx, &name, &bits);
        if let Some(err) = upload.error.as_ref().filter(|e| !e.is_empty()) {
            return Ok(ixr_error(
                500,
                &sprintf(&t(ctx, "Could not write file %1$s (%2$s)."), &[&name, err]),
            ));
        }
        let mut post_id = 0u64;
        if !php::empty(&php::index(&data, "post_id")) {
            let pid = php::int_cast(&php::index(&data, "post_id"));
            if !can_id(ctx, "edit_post", pid) {
                return Ok(ixr_error(
                    401,
                    &t(ctx, "Sorry, you are not allowed to edit this post."),
                ));
            }
            post_id = pid.max(0) as u64;
        }
        let attachment = json!({
            "post_title": name, "post_content": "", "post_type": "attachment", "post_parent": post_id,
            "post_mime_type": mime, "guid": upload.url,
        });
        let attachment_id = rf_models::attachments::wp_insert_attachment(
            ctx,
            &attachment,
            Some(&upload.file),
            post_id,
            true,
        )?
        .unwrap_or(0);
        let meta = bridges::wp_generate_attachment_metadata(ctx, attachment_id, &upload.file);
        rf_models::attachments::wp_update_attachment_metadata(ctx, attachment_id, meta)?;
        do_action(
            ctx,
            "xmlrpc_call_success_mw_newMediaObject",
            &[json!(attachment_id), php::wp_slash_value(&args)],
        );
        let att = rf_models::posts::get_post(ctx, attachment_id)?.unwrap_or_default();
        let mut st = self.prepare_media_item(ctx, &att, "thumbnail")?;
        let id = php::index(&st, "attachment_id");
        let file = php::index(&st, "title");
        let url = php::index(&st, "link");
        php::set(&mut st, "id", id);
        php::set(&mut st, "file", file);
        php::set(&mut st, "url", url);
        Ok(st)
    }

    // ---------------------------------------------------------------------------------------
    // MovableType API
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::mt_getRecentPostTitles( $args )`.
    pub fn mt_get_recent_post_titles(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let query = if php::isset(&args, "3") {
            json!({"numberposts": php::absint(&arg(&args, 3))})
        } else {
            json!({})
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "mt.getRecentPostTitles", &args);
        let posts = rf_models::posts::query::wp_get_recent_posts(ctx, &query)?;
        if posts.is_empty() {
            self.error = ixr_error(
                500,
                &t(
                    ctx,
                    "No posts found or an error occurred while retrieving posts.",
                ),
            );
            return Ok(self.error.clone());
        }
        let mut out = Vec::new();
        for p in &posts {
            if !can_id(ctx, "edit_post", p.id) {
                continue;
            }
            out.push(json!({
                "dateCreated": Self::convert_date(ctx, &p.post_date),
                "userid": p.post_author.to_string(),
                "postid": p.id.to_string(),
                "title": p.post_title,
                "post_status": p.post_status,
                "date_created_gmt": Self::convert_date_gmt(ctx, &p.post_date_gmt, &p.post_date),
            }));
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::mt_getCategoryList( $args )`.
    pub fn mt_get_category_list(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you must be able to edit posts on this site in order to view categories.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "mt.getCategoryList", &args);
        let mut out = Vec::new();
        for cat in
            rf_models::terms::get_categories(ctx, &json!({"hide_empty": 0, "hierarchical": 0}))?
        {
            out.push(json!({"categoryId": cat.term_id, "categoryName": cat.name}));
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::mt_getPostCategories( $args )`.
    pub fn mt_get_post_categories(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 0));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if get_post(ctx, post_id)?.is_none() {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        }
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this post."),
            ));
        }
        self.xmlrpc_call(ctx, "mt.getPostCategories", &args);
        let mut out = Vec::new();
        let mut primary = true;
        for id in post_category_ids(ctx, post_id as u64)? {
            out.push(json!({
                "categoryName": rf_models::terms::get_cat_name(ctx, id)?,
                "categoryId": id.to_string(),
                "isPrimary": primary,
            }));
            primary = false;
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::mt_setPostCategories( $args )`.
    pub fn mt_set_post_categories(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 0));
        let categories = arg(&args, 3);
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "mt.setPostCategories", &args);
        if get_post(ctx, post_id)?.is_none() {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        }
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this post."),
            ));
        }
        let mut ids = Vec::new();
        // `foreach ( $categories as $cat )` (a scalar iterates nothing; an IXR_Date its
        // properties) then `$cat['categoryId']`.
        let cats = if php::is_array(&categories) || php::class_of(&categories) == Some("IXR_Date") {
            crate::server::php_array_cast(ctx, &categories)?
        } else {
            Vec::new()
        };
        for c in cats {
            crate::server::php_read_offset(ctx, &c)?;
            ids.push(php::index(&c, "categoryId"));
        }
        rf_models::posts::insert::wp_set_post_categories(
            ctx,
            post_id as u64,
            &Value::Array(ids),
            false,
        )?;
        Ok(json!(true))
    }

    /// `wp_xmlrpc_server::mt_supportedMethods()`.
    pub fn mt_supported_methods(&self, ctx: &Ctx) -> Value {
        do_action(
            ctx,
            "xmlrpc_call",
            &[
                json!("mt.supportedMethods"),
                json!([]),
                Self::server_value(),
            ],
        );
        Value::Array(self.methods.keys().map(|k| json!(k)).collect())
    }

    /// `wp_xmlrpc_server::mt_supportedTextFilters()`.
    pub fn mt_supported_text_filters(&self, ctx: &Ctx) -> Value {
        do_action(
            ctx,
            "xmlrpc_call",
            &[
                json!("mt.supportedTextFilters"),
                json!([]),
                Self::server_value(),
            ],
        );
        apply_filters(ctx, "xmlrpc_text_filters", json!([]), &[])
    }

    /// `wp_xmlrpc_server::mt_getTrackbackPings( $post_id )`.
    pub fn mt_get_trackback_pings(&mut self, ctx: &Ctx, post_id: Value) -> MethodResult {
        do_action(
            ctx,
            "xmlrpc_call",
            &[
                json!("mt.getTrackbackPings"),
                post_id.clone(),
                Self::server_value(),
            ],
        );
        if php::is_marker(&post_id) && !php::is_string(&post_id) {
            // `get_post( $object )` wraps the object in a WP_Post; `$wpdb->prepare()` then
            // refuses the non-scalar argument and the query returns nothing.
            return Ok(json!([]));
        }
        // `get_post( $post_id )` → `WP_Post::get_instance()`: only numeric, integral ids.
        let numeric = match &post_id {
            Value::Number(_) => true,
            Value::String(v) => php::php_is_numeric(v),
            _ => false,
        };
        let f = php::float_cast(&post_id);
        let id = if numeric && f == f.floor() && f >= 1.0 {
            f as i64
        } else {
            0
        };
        if id == 0 || get_post(ctx, id)?.is_none() {
            return Ok(ixr_error(404, &t(ctx, "Sorry, no such post.")));
        }
        let sql = format!(
            "SELECT comment_author_url, comment_content, comment_author_IP, comment_type FROM {} WHERE comment_post_ID = ?",
            ctx.db().comments()
        );
        let mut out = Vec::new();
        for r in ctx.db().get_results(&sql, (id,))? {
            if r.s("comment_type") == "trackback" {
                let content = r.s("comment_content");
                let title = match content.find("</strong>") {
                    Some(p) => php_substr(content, 8, p as i64 - 8),
                    None => php_substr(content, 8, -8),
                };
                out.push(json!({"pingTitle": title, "pingURL": r.s("comment_author_url"), "pingIP": r.s("comment_author_IP")}));
            }
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::mt_publishPost( $args )`.
    pub fn mt_publish_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 0));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "mt.publishPost", &args);
        let Some(p) = get_post(ctx, post_id)? else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if !can(ctx, "publish_posts") || !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to publish this post."),
            ));
        }
        let mut pd = compat::post_array(ctx, &p);
        php::set(&mut pd, "post_status", json!("publish"));
        php::set(
            &mut pd,
            "post_category",
            json!(post_category_ids(ctx, p.id)?),
        );
        Ok(
            match rf_models::posts::insert::wp_update_post(ctx, &pd, true)? {
                Ok(id) => json!(id),
                Err(_) => json!(0),
            },
        )
    }
}

/// PHP `substr( $s, $start, $length )` on bytes (lossy back to UTF-8).
fn php_substr(s: &str, start: i64, len: i64) -> String {
    let b = s.as_bytes();
    let n = b.len() as i64;
    let mut st = if start < 0 { (n + start).max(0) } else { start };
    if st > n {
        st = n;
    }
    let end = if len < 0 { n + len } else { (st + len).min(n) };
    if end <= st {
        return String::new();
    }
    String::from_utf8_lossy(&b[st as usize..end as usize]).into_owned()
}
