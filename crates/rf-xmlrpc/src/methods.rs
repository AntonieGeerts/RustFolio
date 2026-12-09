//! The `wp.*` XML-RPC methods of `wp_xmlrpc_server`.
//!
//! Data handed to rf-models is *unslashed* (RustFolio's convention for the post, comment,
//! meta and user APIs) — except for the term API, which unslashes its input like PHP's
//! and therefore receives `wp_slash()`ed names and descriptions, as `escape()` produced
//! them in PHP.

use crate::bridges;
use crate::compat::{self, t};
use crate::ixr::IxrDate;
use crate::php;
use crate::prepare::{post_category_ids, thumbnail_id_value};
use crate::server::{
    MethodResult, WpXmlrpcServer, arg, is_ixr_error, ixr_error, login_or_return,
    min_args_or_return, s,
};
use rf_core::hooks::{apply_filters, apply_filters_bool, do_action};
use rf_core::{Ctx, RfResult, Value};
use rf_models::capabilities::current_user_can;
use rf_models::terms::query::TermsResult;
use rf_models::{Post, User};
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

/// `$args[$i] ?? $default` / `isset( $args[$i] )` for fields arguments.
fn opt_arg(args: &Value, i: usize) -> Option<Value> {
    let v = arg(args, i);
    if v.is_null() { None } else { Some(v) }
}

/// The ISO date of an `IXR_Date` (or of a scalar parsed like `new IXR_Date( $v )`).
/// `$value->getIso()` on what should be an `IXR_Date` (PHP fatal error otherwise).
fn date_iso(ctx: &Ctx, v: &Value) -> RfResult<String> {
    match IxrDate::from_value(v) {
        Some(d) => Ok(d.get_iso()),
        None => Err(crate::server::php_fatal_error(
            ctx,
            &format!(
                "Uncaught Error: Call to a member function getIso() on {}",
                php::type_name(v)
            ),
        )),
    }
}

/// `mysql2date()` (via `_convert_date()`) on a non-empty array: `date_create()` throws.
fn mysql2date_arg(ctx: &Ctx, v: &Value) -> RfResult<()> {
    if php::is_array(v) && !php::empty(v) {
        return Err(crate::server::php_fatal_error(
            ctx,
            "Uncaught TypeError: date_create(): Argument #1 ($datetime) must be of type string, array given",
        ));
    }
    Ok(())
}

/// The `date_created` of `_insert_post()` / `mw_newPost()`: `rtrim( gmt->getIso(), 'Z' ) . 'Z'`
/// or the local `getIso()`.
pub(crate) fn date_created(ctx: &Ctx, gmt: &Value, local: &Value) -> RfResult<Option<String>> {
    Ok(if !php::empty(gmt) {
        Some(format!("{}Z", date_iso(ctx, gmt)?.trim_end_matches('Z')))
    } else if !php::empty(local) {
        Some(date_iso(ctx, local)?)
    } else {
        None
    })
}

impl WpXmlrpcServer {
    /// `wp_xmlrpc_server::wp_getUsersBlogs( $args )` (single site: `blogger_getUsersBlogs()`).
    pub fn wp_get_users_blogs(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 2);
        let shifted = match &args {
            Value::Array(a) => {
                let mut v = vec![json!(1)];
                v.extend(a.iter().cloned());
                Value::Array(v)
            }
            _ => {
                let mut m = Map::new();
                m.insert("0".into(), json!(1));
                let mut n = 1;
                for (k, v) in php::entries(&args) {
                    if k.parse::<i64>().is_ok() {
                        m.insert(n.to_string(), v);
                        n += 1;
                    } else {
                        m.insert(k, v);
                    }
                }
                Value::Object(m)
            }
        };
        self.blogger_get_users_blogs(ctx, shifted)
    }

    /// `wp_xmlrpc_server::wp_newPost( $args )`.
    pub fn wp_new_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let mut content_struct = arg(&args, 3);
        let user = login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        crate::server::php_isset_offset(ctx, &content_struct)?;
        let pd = php::index(&content_struct, "post_date");
        if !pd.is_null() && !crate::ixr::is_ixr_date(&pd) {
            mysql2date_arg(ctx, &pd)?;
            php::set(
                &mut content_struct,
                "post_date",
                Self::convert_date(ctx, &s(&pd)),
            );
        }
        let pdg = php::index(&content_struct, "post_date_gmt");
        if !pdg.is_null() && !crate::ixr::is_ixr_date(&pdg) {
            if s(&pdg) == "0000-00-00 00:00:00" || php::isset(&content_struct, "post_date") {
                php::unset(&mut content_struct, "post_date_gmt");
            } else {
                mysql2date_arg(ctx, &pdg)?;
                php::set(
                    &mut content_struct,
                    "post_date_gmt",
                    Self::convert_date(ctx, &s(&pdg)),
                );
            }
        }
        self.xmlrpc_call(ctx, "wp.newPost", &args);
        crate::server::php_write_offset(ctx, &content_struct, true)?;
        php::unset(&mut content_struct, "ID");
        self.insert_post(ctx, &user, content_struct)
    }

    /// `wp_xmlrpc_server::_toggle_sticky( $post_data, $update )` → an error, if any.
    pub(crate) fn toggle_sticky(
        &self,
        ctx: &Ctx,
        post_data: &Value,
        update: bool,
    ) -> RfResult<Option<Value>> {
        let pt = rf_models::post_types::get_post_type_object(
            ctx,
            &s(&php::index(post_data, "post_type")),
        );
        let id = php::absint(&php::index(post_data, "ID"));
        if s(&php::index(post_data, "post_status")) == "private"
            || !php::empty(&php::index(post_data, "post_password"))
        {
            if !php::empty(&php::index(post_data, "sticky")) {
                return Ok(Some(ixr_error(
                    401,
                    &t(ctx, "Sorry, you cannot stick a private post."),
                )));
            }
            if update {
                rf_models::posts::unstick_post(ctx, id)?;
            }
        } else if php::isset(post_data, "sticky") {
            let cap = pt
                .map(|p| p.cap_of("edit_others_posts").to_string())
                .unwrap_or_default();
            if !can(ctx, &cap) {
                return Ok(Some(ixr_error(
                    401,
                    &t(ctx, "Sorry, you are not allowed to make posts sticky."),
                )));
            }
            if php::wp_validate_boolean(&php::index(post_data, "sticky")) {
                rf_models::posts::stick_post(ctx, id)?;
            } else {
                rf_models::posts::unstick_post(ctx, id)?;
            }
        }
        Ok(None)
    }

    /// `wp_xmlrpc_server::_insert_post( $user, $content_struct )`.
    pub(crate) fn insert_post(
        &mut self,
        ctx: &Ctx,
        user: &User,
        mut content_struct: Value,
    ) -> MethodResult {
        let defaults: [(&str, Value); 21] = [
            ("post_status", json!("draft")),
            ("post_type", json!("post")),
            ("post_author", json!(0)),
            ("post_password", json!("")),
            ("post_excerpt", json!("")),
            ("post_content", json!("")),
            ("post_title", json!("")),
            ("post_date", json!("")),
            ("post_date_gmt", json!("")),
            ("post_format", Value::Null),
            ("post_name", Value::Null),
            ("post_thumbnail", Value::Null),
            ("post_parent", json!(0)),
            ("ping_status", json!("")),
            ("comment_status", json!("")),
            ("custom_fields", Value::Null),
            ("terms_names", Value::Null),
            ("terms", Value::Null),
            ("sticky", Value::Null),
            ("enclosure", Value::Null),
            ("ID", Value::Null),
        ];
        let mut pd = Map::new();
        for (k, d) in defaults {
            let v = if php::key_exists(&content_struct, k) {
                php::index(&content_struct, k)
            } else {
                d
            };
            pd.insert(k.to_string(), v);
        }
        let pt_name = s(&pd["post_type"]);
        let Some(post_type) = rf_models::post_types::get_post_type_object(ctx, &pt_name) else {
            return Ok(ixr_error(403, &t(ctx, "Invalid post type.")));
        };
        let is_internal_only = !post_type.public && !post_type.show_in_rest && post_type.builtin;
        let allowed = apply_filters_bool(
            ctx,
            "xmlrpc_allow_post_type_writes",
            !is_internal_only,
            &[post_type.to_value()],
        );
        if !allowed {
            return Ok(ixr_error(
                403,
                &t(ctx, "Sorry, this post type is not supported over XML-RPC."),
            ));
        }
        let cap = |k: &str| post_type.cap_of(k).to_string();
        let update = !php::empty(&pd["ID"]);
        if update {
            let id = php::int_cast(&pd["ID"]);
            if get_post(ctx, id)?.is_none() {
                return Ok(ixr_error(401, &t(ctx, "Invalid post ID.")));
            }
            if !can_id(ctx, "edit_post", id) {
                return Ok(ixr_error(
                    401,
                    &t(ctx, "Sorry, you are not allowed to edit this post."),
                ));
            }
            if rf_models::posts::get_post_type(ctx, id as u64)?.unwrap_or_default() != pt_name {
                return Ok(ixr_error(401, &t(ctx, "The post type may not be changed.")));
            }
        } else if !can(ctx, &cap("create_posts")) || !can(ctx, &cap("edit_posts")) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to post on this site."),
            ));
        }
        match s(&pd["post_status"]).as_str() {
            "draft" | "pending" => {}
            "private" => {
                if !can(ctx, &cap("publish_posts")) {
                    return Ok(ixr_error(
                        401,
                        &t(
                            ctx,
                            "Sorry, you are not allowed to create private posts in this post type.",
                        ),
                    ));
                }
            }
            "publish" | "future" => {
                if !can(ctx, &cap("publish_posts")) {
                    return Ok(ixr_error(
                        401,
                        &t(
                            ctx,
                            "Sorry, you are not allowed to publish posts in this post type.",
                        ),
                    ));
                }
            }
            other => {
                if rf_models::post_types::get_post_status_object(ctx, other).is_none() {
                    pd.insert("post_status".into(), json!("draft"));
                }
            }
        }
        if !php::empty(&pd["post_password"]) && !can(ctx, &cap("publish_posts")) {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you are not allowed to create password protected posts in this post type.",
                ),
            ));
        }
        let author = php::absint(&pd["post_author"]);
        pd.insert("post_author".into(), json!(author));
        if author != 0 && author != user.id {
            if !can(ctx, &cap("edit_others_posts")) {
                return Ok(ixr_error(
                    401,
                    &t(
                        ctx,
                        "Sorry, you are not allowed to create posts as this user.",
                    ),
                ));
            }
            if rf_models::users::get_userdata(ctx, author)?.is_none() {
                return Ok(ixr_error(404, &t(ctx, "Invalid author ID.")));
            }
        } else {
            pd.insert("post_author".into(), json!(user.id));
        }
        let cs = s(&pd["comment_status"]);
        if cs != "open" && cs != "closed" {
            pd.shift_remove("comment_status");
        }
        let ps = s(&pd["ping_status"]);
        if ps != "open" && ps != "closed" {
            pd.shift_remove("ping_status");
        }
        let created = date_created(ctx, &pd["post_date_gmt"], &pd["post_date"])?;
        pd.insert("edit_date".into(), json!(false));
        if let Some(dc) = created.filter(|d| !d.is_empty() && d != "0") {
            pd.insert(
                "post_date".into(),
                json!(rf_l10n::iso8601_to_datetime(ctx, &dc, "user").unwrap_or_default()),
            );
            pd.insert(
                "post_date_gmt".into(),
                json!(rf_l10n::iso8601_to_datetime(ctx, &dc, "gmt").unwrap_or_default()),
            );
            pd.insert("edit_date".into(), json!(true));
        }
        if pd["ID"].is_null() {
            let id = compat::get_default_post_to_edit(ctx, &pt_name)?;
            pd.insert("ID".into(), json!(id));
        }
        let post_id = php::absint(&pd["ID"]);
        if pt_name == "post"
            && let Some(e) = self.toggle_sticky(ctx, &Value::Object(pd.clone()), update)?
        {
            return Ok(e);
        }
        if !pd["post_thumbnail"].is_null() {
            let th = pd["post_thumbnail"].clone();
            if !php::truthy(&th) {
                rf_models::attachments::delete_post_thumbnail(ctx, post_id)?;
            } else if rf_models::posts::get_post(ctx, php::absint(&th))?.is_none() {
                return Ok(ixr_error(404, &t(ctx, "Invalid attachment ID.")));
            }
            rf_models::attachments::set_post_thumbnail(ctx, post_id, php::absint(&th))?;
            php::unset(&mut content_struct, "post_thumbnail");
        }
        if !pd["custom_fields"].is_null() {
            self.set_custom_fields(ctx, post_id, &pd["custom_fields"])?;
        }
        if !pd["terms"].is_null() || !pd["terms_names"].is_null() {
            let taxes =
                rf_models::taxonomies::get_object_taxonomies_objects(ctx, &[pt_name.as_str()]);
            let find = |name: &str| taxes.iter().find(|t| t.name == name).cloned();
            let mut terms: Map<String, Value> = Map::new();
            if php::is_array(&pd["terms"]) {
                for (taxonomy, term_ids) in php::entries(&pd["terms"]) {
                    let Some(tax) = find(&taxonomy) else {
                        return Ok(ixr_error(
                            401,
                            &t(
                                ctx,
                                "Sorry, one of the given taxonomies is not supported by the post type.",
                            ),
                        ));
                    };
                    if !can(
                        ctx,
                        tax.cap
                            .get("assign_terms")
                            .map(String::as_str)
                            .unwrap_or(""),
                    ) {
                        return Ok(ixr_error(
                            401,
                            &t(
                                ctx,
                                "Sorry, you are not allowed to assign a term to one of the given taxonomies.",
                            ),
                        ));
                    }
                    let mut list = Vec::new();
                    for term_id in php::values(&term_ids) {
                        if rf_models::terms::get_term_by(ctx, "id", &term_id, &taxonomy)?.is_none()
                        {
                            return Ok(ixr_error(403, &t(ctx, "Invalid term ID.")));
                        }
                        list.push(json!(php::int_cast(&term_id)));
                    }
                    terms.insert(taxonomy, Value::Array(list));
                }
            }
            if php::is_array(&pd["terms_names"]) {
                for (taxonomy, term_names) in php::entries(&pd["terms_names"]) {
                    let Some(tax) = find(&taxonomy) else {
                        return Ok(ixr_error(
                            401,
                            &t(
                                ctx,
                                "Sorry, one of the given taxonomies is not supported by the post type.",
                            ),
                        ));
                    };
                    if !can(
                        ctx,
                        tax.cap
                            .get("assign_terms")
                            .map(String::as_str)
                            .unwrap_or(""),
                    ) {
                        return Ok(ixr_error(
                            401,
                            &t(
                                ctx,
                                "Sorry, you are not allowed to assign a term to one of the given taxonomies.",
                            ),
                        ));
                    }
                    let mut ambiguous: Vec<String> = Vec::new();
                    if rf_models::taxonomies::is_taxonomy_hierarchical(ctx, &taxonomy)
                        && let Ok(TermsResult::Strings(names)) = rf_models::terms::query::get_terms(
                            ctx,
                            &json!({"taxonomy": taxonomy, "fields": "names", "hide_empty": false}),
                        )?
                    {
                        let mut counts: indexmap::IndexMap<String, usize> =
                            indexmap::IndexMap::new();
                        for n in names {
                            *counts.entry(n).or_insert(0) += 1;
                        }
                        ambiguous = counts
                            .into_iter()
                            .filter(|(_, c)| *c > 1)
                            .map(|(n, _)| n)
                            .collect();
                    }
                    let entry = terms.entry(taxonomy.clone()).or_insert_with(|| json!([]));
                    for term_name in php::values(&term_names) {
                        let name = s(&term_name);
                        if ambiguous.contains(&name) {
                            return Ok(ixr_error(
                                401,
                                &t(
                                    ctx,
                                    "Ambiguous term name used in a hierarchical taxonomy. Please use term ID instead.",
                                ),
                            ));
                        }
                        match rf_models::terms::get_term_by(ctx, "name", &json!(name), &taxonomy)? {
                            None => {
                                if !can(
                                    ctx,
                                    tax.cap.get("edit_terms").map(String::as_str).unwrap_or(""),
                                ) {
                                    return Ok(ixr_error(
                                        401,
                                        &t(
                                            ctx,
                                            "Sorry, you are not allowed to add a term to one of the given taxonomies.",
                                        ),
                                    ));
                                }
                                match rf_models::terms::wp_insert_term(
                                    ctx,
                                    &php::wp_slash(&name),
                                    &taxonomy,
                                    &json!({}),
                                )? {
                                    Err(e) => return Ok(ixr_error(500, e.get_error_message())),
                                    Ok((tid, _)) => {
                                        if let Value::Array(a) = entry {
                                            a.push(json!(tid));
                                        }
                                    }
                                }
                            }
                            Some(term) => {
                                if let Value::Array(a) = entry {
                                    a.push(json!(term.term_id));
                                }
                            }
                        }
                    }
                }
            }
            pd.insert("tax_input".into(), Value::Object(terms));
            pd.shift_remove("terms");
            pd.shift_remove("terms_names");
        }
        if pd.get("post_format").is_some_and(|v| !v.is_null()) {
            let format = s(&pd["post_format"]);
            if let Err(e) = rf_models::posts::formats::set_post_format(ctx, post_id, &format)? {
                return Ok(ixr_error(500, e.get_error_message()));
            }
            pd.shift_remove("post_format");
        }
        let enclosure = pd.get("enclosure").cloned().unwrap_or(Value::Null);
        self.add_enclosure_if_new(ctx, post_id, &enclosure)?;
        self.attach_uploads(
            ctx,
            post_id,
            &s(pd.get("post_content").unwrap_or(&Value::Null)),
        )?;
        let filtered = apply_filters(
            ctx,
            "xmlrpc_wp_insert_post_data",
            Value::Object(pd),
            &[content_struct],
        );
        let mut pd: Map<String, Value> = php::entries(&filtered)
            .into_iter()
            .filter(|(_, v)| !v.is_null())
            .collect();
        // `IXR_Date`s left in the data are stringified by wpdb in PHP; mirror `getIso()`-less
        // conversion by dropping the markers (they only survive when the dates were empty).
        for k in ["post_date", "post_date_gmt"] {
            if pd.get(k).is_some_and(crate::ixr::is_ixr_date) {
                pd.insert(k.into(), json!(""));
            }
        }
        crate::server::check_post_text_fields(ctx, &Value::Object(pd.clone()))?;
        let res = if update {
            rf_models::posts::insert::wp_update_post(ctx, &Value::Object(pd), true)?
        } else {
            rf_models::posts::insert::wp_insert_post(ctx, &Value::Object(pd), true)?
        };
        match res {
            Err(e) => Ok(ixr_error(500, e.get_error_message())),
            Ok(0) => Ok(ixr_error(
                401,
                &t(
                    ctx,
                    if update {
                        "Sorry, the post could not be updated."
                    } else {
                        "Sorry, the post could not be created."
                    },
                ),
            )),
            Ok(id) => Ok(json!(id.to_string())),
        }
    }

    /// `wp_xmlrpc_server::wp_editPost( $args )`.
    pub fn wp_edit_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 5);
        let post_id = php::int_cast(&arg(&args, 3));
        let content_struct = arg(&args, 4);
        let user = login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.editPost", &args);
        let Some(post) = get_post(ctx, post_id)? else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if post.id == 0 {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        }
        let mut pa = compat::post_array(ctx, &post);
        crate::server::php_isset_offset(ctx, &content_struct)?;
        if php::isset(&content_struct, "if_not_modified_since") {
            let modified = rf_l10n::mysql2date(ctx, "U", &post.post_modified_gmt, true)
                .map(|s| php::int_cast_str(&s))
                .unwrap_or(0);
            let since = IxrDate::from_value(&php::index(&content_struct, "if_not_modified_since"))
                .map(|d| d.get_timestamp())
                .unwrap_or(0);
            if modified > since {
                return Ok(ixr_error(
                    409,
                    &t(ctx, "There is a revision of this post that is more recent."),
                ));
            }
        }
        php::set(
            &mut pa,
            "post_date",
            Self::convert_date(ctx, &post.post_date),
        );
        if post.post_date_gmt == "0000-00-00 00:00:00" || php::isset(&content_struct, "post_date") {
            php::unset(&mut pa, "post_date_gmt");
        } else {
            php::set(
                &mut pa,
                "post_date_gmt",
                Self::convert_date(ctx, &post.post_date_gmt),
            );
        }
        if !php::isset(&content_struct, "post_date") {
            php::unset(&mut pa, "post_date");
        }
        if !php::is_array(&content_struct) {
            return Err(crate::server::php_fatal_error(
                ctx,
                &format!(
                    "Uncaught TypeError: array_merge(): Argument #2 must be of type array, {} given",
                    php::type_name(&content_struct)
                ),
            ));
        }
        let mut merged = match pa {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        for (k, v) in php::entries(&content_struct) {
            merged.insert(k, v);
        }
        let r = self.insert_post(ctx, &user, Value::Object(merged))?;
        if is_ixr_error(&r) {
            return Ok(r);
        }
        Ok(json!(true))
    }

    /// `wp_xmlrpc_server::wp_deletePost( $args )`.
    pub fn wp_delete_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let post_id = php::int_cast(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.deletePost", &args);
        if get_post(ctx, post_id)?.is_none_or(|p| p.id == 0) {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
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
        Ok(json!(true))
    }

    /// `wp_xmlrpc_server::wp_getPost( $args )`.
    pub fn wp_get_post(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let post_id = php::int_cast(&arg(&args, 3));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_post_fields",
                json!(["post", "terms", "custom_fields"]),
                &[json!("wp.getPost")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getPost", &args);
        let Some(post) = get_post(ctx, post_id)?.filter(|p| p.id != 0) else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this post."),
            ));
        }
        let pa = compat::post_array(ctx, &post);
        self.prepare_post(ctx, &post, &pa, &fields)
    }

    /// `wp_xmlrpc_server::wp_getPosts( $args )`.
    pub fn wp_get_posts(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 3);
        let filter = opt_arg(&args, 3).unwrap_or(json!([]));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_post_fields",
                json!(["post", "terms", "custom_fields"]),
                &[json!("wp.getPosts")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getPosts", &args);
        let mut query = Map::new();
        let pt = if php::isset(&filter, "post_type") {
            match rf_models::post_types::get_post_type_object(
                ctx,
                &s(&php::index(&filter, "post_type")),
            ) {
                Some(p) => p,
                None => return Ok(ixr_error(403, &t(ctx, "Invalid post type."))),
            }
        } else {
            match rf_models::post_types::get_post_type_object(ctx, "post") {
                Some(p) => p,
                None => return Ok(ixr_error(403, &t(ctx, "Invalid post type."))),
            }
        };
        if !can(ctx, pt.cap_of("edit_posts")) {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you are not allowed to edit posts in this post type.",
                ),
            ));
        }
        query.insert("post_type".into(), json!(pt.name));
        if php::isset(&filter, "post_status") {
            query.insert("post_status".into(), php::index(&filter, "post_status"));
        }
        if php::isset(&filter, "number") {
            query.insert(
                "numberposts".into(),
                json!(php::absint(&php::index(&filter, "number"))),
            );
        }
        if php::isset(&filter, "offset") {
            query.insert(
                "offset".into(),
                json!(php::absint(&php::index(&filter, "offset"))),
            );
        }
        if php::isset(&filter, "orderby") {
            query.insert("orderby".into(), php::index(&filter, "orderby"));
            if php::isset(&filter, "order") {
                query.insert("order".into(), php::index(&filter, "order"));
            }
        }
        let search = if php::isset(&filter, "s") {
            php::to_str(&php::index(&filter, "s"))
        } else {
            String::new()
        };
        // rf-models' `get_posts()` has no `s` support: query without limits and apply the
        // `WP_Query::parse_search()` condition locally.
        let posts = if !search.is_empty() && search != "0" && search.len() <= 1600 {
            let number = match query.get("numberposts") {
                Some(n) if php::int_cast(n) != 0 => php::int_cast(n),
                Some(_) => php::int_cast(&rf_core::options::get_option(ctx, "posts_per_page")),
                None => 10,
            };
            let offset = query.get("offset").map(php::int_cast).unwrap_or(0).max(0) as usize;
            query.insert("numberposts".into(), json!(-1));
            query.insert("offset".into(), json!(0));
            let all = rf_models::posts::query::wp_get_recent_posts(ctx, &Value::Object(query))?;
            crate::compat::filter_posts_by_search(ctx, all, &search, offset, number)?
        } else {
            rf_models::posts::query::wp_get_recent_posts(ctx, &Value::Object(query))?
        };
        let mut out = Vec::new();
        for post in posts {
            if !can_id(ctx, "edit_post", post.id) {
                continue;
            }
            let pa = post.to_value();
            out.push(self.prepare_post(ctx, &post, &pa, &fields)?);
        }
        Ok(Value::Array(out))
    }

    // ---------------------------------------------------------------------------------------
    // Terms & taxonomies
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::wp_newTerm( $args )`.
    pub fn wp_new_term(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let cs = arg(&args, 3);
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.newTerm", &args);
        crate::server::php_read_offset(ctx, &cs)?;
        let tax_name = s(&php::index(&cs, "taxonomy"));
        let Some(taxonomy) = rf_models::taxonomies::get_taxonomy(ctx, &tax_name) else {
            return Ok(ixr_error(403, &t(ctx, "Invalid taxonomy.")));
        };
        if !can(
            ctx,
            taxonomy
                .cap
                .get("edit_terms")
                .map(String::as_str)
                .unwrap_or(""),
        ) {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you are not allowed to create terms in this taxonomy.",
                ),
            ));
        }
        crate::server::php_string_arg(ctx, "trim", &php::index(&cs, "name"))?;
        let name = php::php_trim(&s(&php::index(&cs, "name"))).to_string();
        if php::empty(&json!(name)) {
            return Ok(ixr_error(403, &t(ctx, "The term name cannot be empty.")));
        }
        let mut data = Map::new();
        data.insert("name".into(), json!(php::wp_slash(&name)));
        if php::isset(&cs, "parent") {
            if !taxonomy.hierarchical {
                return Ok(ixr_error(
                    403,
                    &t(ctx, "This taxonomy is not hierarchical."),
                ));
            }
            let parent_id = php::int_cast(&php::index(&cs, "parent"));
            match rf_models::terms::get_term_full(
                ctx,
                parent_id.max(0) as u64,
                &taxonomy.name,
                "raw",
            )? {
                Err(e) => return Ok(ixr_error(500, e.get_error_message())),
                Ok(None) => return Ok(ixr_error(403, &t(ctx, "Parent term does not exist."))),
                Ok(Some(_)) => {}
            }
            data.insert("parent".into(), php::index(&cs, "parent"));
        }
        if php::isset(&cs, "description") {
            data.insert(
                "description".into(),
                json!(php::wp_slash(&s(&php::index(&cs, "description")))),
            );
        }
        if php::isset(&cs, "slug") {
            data.insert(
                "slug".into(),
                json!(php::wp_slash(&s(&php::index(&cs, "slug")))),
            );
        }
        let term = match rf_models::terms::wp_insert_term(
            ctx,
            &php::wp_slash(&name),
            &taxonomy.name,
            &Value::Object(data),
        )? {
            Err(e) => return Ok(ixr_error(500, e.get_error_message())),
            Ok(t) => t,
        };
        if php::isset(&cs, "custom_fields") {
            self.set_term_custom_fields(ctx, term.0, &php::index(&cs, "custom_fields"))?;
        }
        Ok(json!(term.0.to_string()))
    }

    /// `wp_xmlrpc_server::wp_editTerm( $args )`.
    pub fn wp_edit_term(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 5);
        let term_id = php::int_cast(&arg(&args, 3));
        let cs = arg(&args, 4);
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.editTerm", &args);
        crate::server::php_isset_offset(ctx, &cs)?;
        let tax_name = s(&php::index(&cs, "taxonomy"));
        let taxonomy = match php::isset(&cs, "taxonomy")
            .then(|| rf_models::taxonomies::get_taxonomy(ctx, &tax_name))
            .flatten()
        {
            Some(t) => t,
            None => return Ok(ixr_error(403, &t(ctx, "Invalid taxonomy."))),
        };
        match rf_models::terms::get_term_full(ctx, term_id.max(0) as u64, &tax_name, "raw")? {
            Err(e) => return Ok(ixr_error(500, e.get_error_message())),
            Ok(None) => return Ok(ixr_error(404, &t(ctx, "Invalid term ID."))),
            Ok(Some(_)) => {}
        }
        if !can_id(ctx, "edit_term", term_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this term."),
            ));
        }
        let mut data = Map::new();
        if php::isset(&cs, "name") {
            let name = php::php_trim(&s(&php::index(&cs, "name"))).to_string();
            if php::empty(&json!(name)) {
                return Ok(ixr_error(403, &t(ctx, "The term name cannot be empty.")));
            }
            data.insert("name".into(), json!(php::wp_slash(&name)));
        }
        if !php::empty(&php::index(&cs, "parent")) {
            if !taxonomy.hierarchical {
                return Ok(ixr_error(
                    403,
                    &t(ctx, "Cannot set parent term, taxonomy is not hierarchical."),
                ));
            }
            let parent_id = php::int_cast(&php::index(&cs, "parent"));
            match rf_models::terms::get_term_full(
                ctx,
                parent_id.max(0) as u64,
                &taxonomy.name,
                "raw",
            )? {
                Err(e) => return Ok(ixr_error(500, e.get_error_message())),
                Ok(None) => return Ok(ixr_error(403, &t(ctx, "Parent term does not exist."))),
                Ok(Some(_)) => {}
            }
            data.insert("parent".into(), php::index(&cs, "parent"));
        }
        if php::isset(&cs, "description") {
            data.insert(
                "description".into(),
                json!(php::wp_slash(&s(&php::index(&cs, "description")))),
            );
        }
        if php::isset(&cs, "slug") {
            data.insert(
                "slug".into(),
                json!(php::wp_slash(&s(&php::index(&cs, "slug")))),
            );
        }
        if let Err(e) = rf_models::terms::wp_update_term(
            ctx,
            term_id.max(0) as u64,
            &taxonomy.name,
            &Value::Object(data),
        )? {
            return Ok(ixr_error(500, e.get_error_message()));
        }
        if php::isset(&cs, "custom_fields") {
            self.set_term_custom_fields(
                ctx,
                term_id.max(0) as u64,
                &php::index(&cs, "custom_fields"),
            )?;
        }
        Ok(json!(true))
    }

    /// `wp_xmlrpc_server::wp_deleteTerm( $args )`.
    pub fn wp_delete_term(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 5);
        let tax_name = s(&arg(&args, 3));
        let term_id = php::int_cast(&arg(&args, 4));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.deleteTerm", &args);
        let Some(taxonomy) = rf_models::taxonomies::get_taxonomy(ctx, &tax_name) else {
            return Ok(ixr_error(403, &t(ctx, "Invalid taxonomy.")));
        };
        match rf_models::terms::get_term_full(ctx, term_id.max(0) as u64, &taxonomy.name, "raw")? {
            Err(e) => return Ok(ixr_error(500, e.get_error_message())),
            Ok(None) => return Ok(ixr_error(404, &t(ctx, "Invalid term ID."))),
            Ok(Some(_)) => {}
        }
        if !can_id(ctx, "delete_term", term_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to delete this term."),
            ));
        }
        match rf_models::terms::wp_delete_term(
            ctx,
            term_id.max(0) as u64,
            &taxonomy.name,
            &json!({}),
        )? {
            Err(e) => Ok(ixr_error(500, e.get_error_message())),
            Ok(false) => Ok(ixr_error(500, &t(ctx, "Sorry, deleting the term failed."))),
            Ok(true) => Ok(json!(true)),
        }
    }

    /// `wp_xmlrpc_server::wp_getTerm( $args )`.
    pub fn wp_get_term(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 5);
        let tax_name = s(&arg(&args, 3));
        let term_id = php::int_cast(&arg(&args, 4));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getTerm", &args);
        let Some(taxonomy) = rf_models::taxonomies::get_taxonomy(ctx, &tax_name) else {
            return Ok(ixr_error(403, &t(ctx, "Invalid taxonomy.")));
        };
        let term = match rf_models::terms::get_term_full(
            ctx,
            term_id.max(0) as u64,
            &taxonomy.name,
            "raw",
        )? {
            Err(e) => return Ok(ixr_error(500, e.get_error_message())),
            Ok(None) => return Ok(ixr_error(404, &t(ctx, "Invalid term ID."))),
            Ok(Some(t)) => t,
        };
        if !can_id(ctx, "assign_term", term_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to assign this term."),
            ));
        }
        self.prepare_wp_term(ctx, &term)
    }

    /// `wp_xmlrpc_server::wp_getTerms( $args )`.
    pub fn wp_get_terms(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let tax_name = s(&arg(&args, 3));
        let filter = opt_arg(&args, 4).unwrap_or(json!([]));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getTerms", &args);
        let Some(taxonomy) = rf_models::taxonomies::get_taxonomy(ctx, &tax_name) else {
            return Ok(ixr_error(403, &t(ctx, "Invalid taxonomy.")));
        };
        if !can(
            ctx,
            taxonomy
                .cap
                .get("assign_terms")
                .map(String::as_str)
                .unwrap_or(""),
        ) {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you are not allowed to assign terms in this taxonomy.",
                ),
            ));
        }
        let mut q = Map::new();
        q.insert("taxonomy".into(), json!(taxonomy.name));
        if php::isset(&filter, "number") {
            q.insert(
                "number".into(),
                json!(php::absint(&php::index(&filter, "number"))),
            );
        }
        if php::isset(&filter, "offset") {
            q.insert(
                "offset".into(),
                json!(php::absint(&php::index(&filter, "offset"))),
            );
        }
        if php::isset(&filter, "orderby") {
            q.insert("orderby".into(), php::index(&filter, "orderby"));
            if php::isset(&filter, "order") {
                q.insert("order".into(), php::index(&filter, "order"));
            }
        }
        if php::isset(&filter, "hide_empty") {
            q.insert("hide_empty".into(), php::index(&filter, "hide_empty"));
        } else {
            q.insert("get".into(), json!("all"));
        }
        if php::isset(&filter, "search") {
            q.insert("search".into(), php::index(&filter, "search"));
        }
        let terms = match rf_models::terms::query::get_terms(ctx, &Value::Object(q))? {
            Err(e) => return Ok(ixr_error(500, e.get_error_message())),
            Ok(TermsResult::Terms(t)) => t,
            Ok(_) => Vec::new(),
        };
        let mut out = Vec::new();
        for term in &terms {
            out.push(self.prepare_wp_term(ctx, term)?);
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_getTaxonomy( $args )`.
    pub fn wp_get_taxonomy(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let tax_name = s(&arg(&args, 3));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_taxonomy_fields",
                json!(["labels", "cap", "object_type"]),
                &[json!("wp.getTaxonomy")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getTaxonomy", &args);
        let Some(taxonomy) = rf_models::taxonomies::get_taxonomy(ctx, &tax_name) else {
            return Ok(ixr_error(403, &t(ctx, "Invalid taxonomy.")));
        };
        if !can(
            ctx,
            taxonomy
                .cap
                .get("assign_terms")
                .map(String::as_str)
                .unwrap_or(""),
        ) {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you are not allowed to assign terms in this taxonomy.",
                ),
            ));
        }
        self.prepare_taxonomy(ctx, &taxonomy, &fields)
    }

    /// `wp_xmlrpc_server::wp_getTaxonomies( $args )`.
    pub fn wp_get_taxonomies(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 3);
        let filter = opt_arg(&args, 3).unwrap_or(json!({"public": true}));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_taxonomy_fields",
                json!(["labels", "cap", "object_type"]),
                &[json!("wp.getTaxonomies")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getTaxonomies", &args);
        let filter = object_list_filter(ctx, &filter)?;
        let mut out = Vec::new();
        for tax in rf_models::taxonomies::get_taxonomies_objects(ctx, &filter, "and") {
            if !can(
                ctx,
                tax.cap
                    .get("assign_terms")
                    .map(String::as_str)
                    .unwrap_or(""),
            ) {
                continue;
            }
            out.push(self.prepare_taxonomy(ctx, &tax, &fields)?);
        }
        Ok(Value::Array(out))
    }

    // ---------------------------------------------------------------------------------------
    // Users
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::wp_getUser( $args )`.
    pub fn wp_get_user(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let user_id = php::int_cast(&arg(&args, 3));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_user_fields",
                json!(["all"]),
                &[json!("wp.getUser")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getUser", &args);
        if !can_id(ctx, "edit_user", user_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this user."),
            ));
        }
        let Some(u) = (if user_id > 0 {
            rf_models::users::get_userdata(ctx, user_id as u64)?
        } else {
            None
        }) else {
            return Ok(ixr_error(404, &t(ctx, "Invalid user ID.")));
        };
        self.prepare_user(ctx, &u, &fields)
    }

    /// `wp_xmlrpc_server::wp_getUsers( $args )`.
    pub fn wp_get_users(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 3);
        let filter = opt_arg(&args, 3).unwrap_or(json!([]));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_user_fields",
                json!(["all"]),
                &[json!("wp.getUsers")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getUsers", &args);
        if !can(ctx, "list_users") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to list users."),
            ));
        }
        let mut q = Map::new();
        q.insert("fields".into(), json!("all_with_meta"));
        q.insert(
            "number".into(),
            json!(if php::isset(&filter, "number") {
                php::absint(&php::index(&filter, "number"))
            } else {
                50
            }),
        );
        q.insert(
            "offset".into(),
            json!(if php::isset(&filter, "offset") {
                php::absint(&php::index(&filter, "offset"))
            } else {
                0
            }),
        );
        if php::isset(&filter, "orderby") {
            q.insert("orderby".into(), php::index(&filter, "orderby"));
            if php::isset(&filter, "order") {
                q.insert("order".into(), php::index(&filter, "order"));
            }
        }
        if php::isset(&filter, "role") {
            let role = s(&php::index(&filter, "role"));
            if rf_models::roles::get_role(ctx, &role).is_none() {
                return Ok(ixr_error(403, &t(ctx, "Invalid role.")));
            }
            q.insert("role".into(), json!(role));
        }
        if php::isset(&filter, "who") {
            q.insert("who".into(), php::index(&filter, "who"));
        }
        let users: Vec<User> = match rf_models::users::query::get_users(ctx, &Value::Object(q))? {
            rf_models::users::query::UserQueryResult::Users(u) => u,
            rf_models::users::query::UserQueryResult::UsersById(m) => m.into_values().collect(),
            _ => Vec::new(),
        };
        let mut out = Vec::new();
        for u in &users {
            if can_id(ctx, "edit_user", u.id) {
                out.push(self.prepare_user(ctx, u, &fields)?);
            }
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_getProfile( $args )`.
    pub fn wp_get_profile(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 3);
        let fields = match opt_arg(&args, 3) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_user_fields",
                json!(["all"]),
                &[json!("wp.getProfile")],
            ),
        };
        let user = login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getProfile", &args);
        if !can_id(ctx, "edit_user", user.id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit your profile."),
            ));
        }
        let u = rf_models::users::get_userdata(ctx, user.id)?.unwrap_or(user);
        self.prepare_user(ctx, &u, &fields)
    }

    /// `wp_xmlrpc_server::wp_editProfile( $args )`.
    pub fn wp_edit_profile(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let cs = arg(&args, 3);
        let user = login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.editProfile", &args);
        if !can_id(ctx, "edit_user", user.id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit your profile."),
            ));
        }
        let mut ud = Map::new();
        ud.insert("ID".into(), json!(user.id));
        crate::server::php_isset_offset(ctx, &cs)?;
        for (from, to) in [
            ("first_name", "first_name"),
            ("last_name", "last_name"),
            ("url", "user_url"),
            ("display_name", "display_name"),
            ("nickname", "nickname"),
            ("nicename", "user_nicename"),
            ("bio", "description"),
        ] {
            if php::isset(&cs, from) {
                ud.insert(to.into(), php::index(&cs, from));
            }
        }
        match rf_models::users::wp_update_user(ctx, &Value::Object(ud))? {
            Err(e) => Ok(ixr_error(500, e.get_error_message())),
            Ok(0) => Ok(ixr_error(
                500,
                &t(ctx, "Sorry, the user could not be updated."),
            )),
            Ok(_) => Ok(json!(true)),
        }
    }

    // ---------------------------------------------------------------------------------------
    // Pages
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::wp_getPage( $args )`.
    pub fn wp_get_page(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let page_id = php::int_cast(&arg(&args, 1));
        login_or_return!(self, ctx, arg(&args, 2), arg(&args, 3));
        let Some(page) = get_post(ctx, page_id)? else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if !can_id(ctx, "edit_page", page_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this page."),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getPage", &args);
        if page.id != 0 && page.post_type == "page" {
            self.prepare_page(ctx, &page)
        } else {
            Ok(ixr_error(404, &t(ctx, "Sorry, no such page.")))
        }
    }

    /// `wp_xmlrpc_server::wp_getPages( $args )`.
    pub fn wp_get_pages(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let num = if php::isset(&args, "3") {
            php::int_cast(&arg(&args, 3))
        } else {
            10
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_pages") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit pages."),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getPages", &args);
        let pages = rf_models::posts::query::get_posts(
            ctx,
            &json!({"post_type": "page", "post_status": "any", "numberposts": num}),
        )?;
        let mut out = Vec::new();
        for page in &pages {
            if can_id(ctx, "edit_page", page.id) {
                out.push(self.prepare_page(ctx, page)?);
            }
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_newPage( $args )`.
    pub fn wp_new_page(&mut self, ctx: &Ctx, mut args: Value) -> MethodResult {
        if !php::is_array(&args) {
            // `$this->escape( $args[1] )` takes `$args[1]` by reference.
            return Err(crate::server::php_fatal_error(
                ctx,
                if php::is_string(&args) {
                    "Uncaught Error: Cannot create references to/from string offsets"
                } else {
                    "Uncaught Error: Cannot use a scalar value as an array"
                },
            ));
        }
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.newPage", &args);
        let mut cs = arg(&args, 3);
        crate::server::php_write_offset(ctx, &cs, false)?;
        if !php::is_array(&cs) {
            cs = json!({});
        }
        php::set(&mut cs, "post_type", json!("page"));
        php::set(&mut args, "3", cs);
        self.mw_new_post(ctx, args)
    }

    /// `wp_xmlrpc_server::wp_deletePage( $args )`.
    pub fn wp_delete_page(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let page_id = php::int_cast(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.deletePage", &args);
        let page = get_post(ctx, page_id)?;
        if page.as_ref().is_none_or(|p| p.post_type != "page") {
            return Ok(ixr_error(404, &t(ctx, "Sorry, no such page.")));
        }
        if !can_id(ctx, "delete_page", page_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to delete this page."),
            ));
        }
        if rf_models::posts::delete::wp_delete_post(ctx, page_id as u64, false)?.is_none() {
            return Ok(ixr_error(500, &t(ctx, "Failed to delete the page.")));
        }
        do_action(
            ctx,
            "xmlrpc_call_success_wp_deletePage",
            &[json!(page_id), php::wp_slash_value(&args)],
        );
        Ok(json!(true))
    }

    /// `wp_xmlrpc_server::wp_editPage( $args )`.
    pub fn wp_edit_page(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let page_id = php::int_cast(&arg(&args, 1));
        let username = arg(&args, 2);
        let password = arg(&args, 3);
        let mut content = arg(&args, 4);
        let publish = arg(&args, 5);
        login_or_return!(self, ctx, username, password);
        self.xmlrpc_call(ctx, "wp.editPage", &args);
        let page = get_post(ctx, page_id)?;
        if page.as_ref().is_none_or(|p| p.post_type != "page") {
            return Ok(ixr_error(404, &t(ctx, "Sorry, no such page.")));
        }
        if !can_id(ctx, "edit_page", page_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this page."),
            ));
        }
        crate::server::php_write_offset(ctx, &content, false)?;
        if !php::is_array(&content) {
            content = json!({});
        }
        php::set(&mut content, "post_type", json!("page"));
        self.mw_edit_post(ctx, json!([page_id, username, password, content, publish]))
    }

    /// `wp_xmlrpc_server::wp_getPageList( $args )`.
    pub fn wp_get_page_list(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_pages") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit pages."),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getPageList", &args);
        let sql = format!(
            "SELECT ID page_id, post_title page_title, post_parent page_parent_id, post_date_gmt, post_date, post_status FROM {} WHERE post_type = 'page' ORDER BY ID",
            ctx.db().posts()
        );
        let rows = ctx.db().get_results(&sql, ())?;
        let mut out = Vec::new();
        for r in rows {
            let mut m = Map::new();
            m.insert("page_id".into(), json!(r.s("page_id")));
            m.insert("page_title".into(), json!(r.s("page_title")));
            m.insert("page_parent_id".into(), json!(r.s("page_parent_id")));
            m.insert(
                "dateCreated".into(),
                Self::convert_date(ctx, r.s("post_date")),
            );
            m.insert(
                "date_created_gmt".into(),
                Self::convert_date_gmt(ctx, r.s("post_date_gmt"), r.s("post_date")),
            );
            out.push(Value::Object(m));
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_getAuthors( $args )`.
    pub fn wp_get_authors(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit posts."),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getAuthors", &args);
        let mut out = Vec::new();
        if let rf_models::users::query::UserQueryResult::Rows(rows) =
            rf_models::users::query::get_users(
                ctx,
                &json!({"fields": ["ID", "user_login", "display_name"]}),
            )?
        {
            for r in rows {
                out.push(json!({
                    "user_id": s(&php::index(&r, "ID")),
                    "user_login": php::index(&r, "user_login"),
                    "display_name": php::index(&r, "display_name"),
                }));
            }
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_getTags( $args )`.
    pub fn wp_get_tags(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you must be able to edit posts on this site in order to view tags.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getKeywords", &args);
        let mut out = Vec::new();
        for tag in rf_models::terms::get_tags(ctx, &json!({}))? {
            let html = rf_formatting::escape::esc_html(ctx, &bridges::get_term_link(ctx, &tag));
            let rss =
                rf_formatting::escape::esc_html(ctx, &bridges::get_term_feed_link(ctx, &tag, ""));
            out.push(json!({
                "tag_id": tag.term_id, "name": tag.name, "count": tag.count, "slug": tag.slug,
                "html_url": html, "rss_url": rss,
            }));
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_newCategory( $args )`.
    pub fn wp_new_category(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let category = arg(&args, 3);
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.newCategory", &args);
        if !can(ctx, "manage_categories") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to add a category."),
            ));
        }
        crate::server::php_isset_offset(ctx, &category)?;
        let slug = if php::empty(&php::index(&category, "slug")) {
            crate::server::php_write_offset(ctx, &category, false)?;
            json!("")
        } else {
            php::index(&category, "slug")
        };
        let parent = if php::isset(&category, "parent_id") {
            php::index(&category, "parent_id")
        } else {
            json!("")
        };
        let desc = if php::empty(&php::index(&category, "description")) {
            json!("")
        } else {
            php::index(&category, "description")
        };
        let new_cat = json!({
            "cat_name": php::index(&category, "name"),
            "category_nicename": slug,
            "category_parent": parent,
            "category_description": desc,
        });
        match compat::wp_insert_category(ctx, &new_cat, true)? {
            Err(e) => {
                if e.get_error_code() == "term_exists" {
                    Ok(json!(php::int_cast(
                        &e.get_error_data(None).cloned().unwrap_or(Value::Null)
                    )))
                } else {
                    Ok(ixr_error(
                        500,
                        &t(ctx, "Sorry, the category could not be created."),
                    ))
                }
            }
            Ok(0) => Ok(ixr_error(
                500,
                &t(ctx, "Sorry, the category could not be created."),
            )),
            Ok(id) => {
                do_action(
                    ctx,
                    "xmlrpc_call_success_wp_newCategory",
                    &[json!(id), php::wp_slash_value(&args)],
                );
                Ok(json!(id))
            }
        }
    }

    /// `wp_xmlrpc_server::wp_deleteCategory( $args )`.
    pub fn wp_delete_category(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let category_id = php::int_cast(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.deleteCategory", &args);
        if !can_id(ctx, "delete_term", category_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to delete this category."),
            ));
        }
        let status = rf_models::terms::wp_delete_term(
            ctx,
            category_id.max(0) as u64,
            "category",
            &json!({}),
        )?;
        match status {
            Ok(true) => {
                do_action(
                    ctx,
                    "xmlrpc_call_success_wp_deleteCategory",
                    &[json!(category_id), php::wp_slash_value(&args)],
                );
                Ok(json!(true))
            }
            Ok(false) => Ok(json!(false)),
            Err(e) => Ok(php::wp_error_object(&e)),
        }
    }

    /// `wp_xmlrpc_server::wp_suggestCategories( $args )`.
    pub fn wp_suggest_categories(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let category = arg(&args, 3);
        let max = php::int_cast(&arg(&args, 4));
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
        self.xmlrpc_call(ctx, "wp.suggestCategories", &args);
        if php::is_array(&category) || php::is_marker(&category) && !php::is_string(&category) {
            // `$wpdb->esc_like( $args['name__like'] )` in WP_Term_Query.
            return Err(crate::server::php_fatal_error(
                ctx,
                &format!(
                    "Uncaught TypeError: addcslashes(): Argument #1 ($string) must be of type string, {} given",
                    php::type_name(&category)
                ),
            ));
        }
        let mut out = Vec::new();
        for cat in rf_models::terms::get_categories(
            ctx,
            &json!({"get": "all", "number": max, "name__like": category}),
        )? {
            out.push(json!({"category_id": cat.term_id, "category_name": cat.name}));
        }
        Ok(Value::Array(out))
    }

    // ---------------------------------------------------------------------------------------
    // Comments
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::wp_getComment( $args )`.
    pub fn wp_get_comment(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let comment_id = php::int_cast(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getComment", &args);
        let Some(c) = (if comment_id > 0 {
            rf_models::comments::get_comment(ctx, comment_id as u64)?
        } else {
            None
        }) else {
            return Ok(ixr_error(404, &t(ctx, "Invalid comment ID.")));
        };
        if !can_id(ctx, "edit_comment", comment_id) {
            return Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "Sorry, you are not allowed to moderate or edit this comment.",
                ),
            ));
        }
        self.prepare_comment(ctx, &c)
    }

    /// `wp_xmlrpc_server::wp_getComments( $args )`.
    pub fn wp_get_comments(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let st = opt_arg(&args, 3).unwrap_or(json!([]));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getComments", &args);
        let status = if php::isset(&st, "status") {
            php::index(&st, "status")
        } else {
            json!("")
        };
        let can_moderate = can(ctx, "moderate_comments");
        if !can_moderate && status != json!("approve") {
            return Ok(ixr_error(401, &t(ctx, "Invalid comment status.")));
        }
        let post_id: Value = if php::isset(&st, "post_id") {
            json!(php::absint(&php::index(&st, "post_id")))
        } else {
            json!("")
        };
        let has_public_status = |ctx: &Ctx, id: u64| -> RfResult<bool> {
            let status = rf_models::posts::get_post_status(ctx, id)?;
            Ok(status
                .filter(|s| !s.is_empty())
                .and_then(|s| {
                    rf_models::post_types::get_post_status_object(ctx, &s).map(|o| o.public)
                })
                .unwrap_or(false))
        };
        let pid = php::absint(&post_id);
        if pid != 0
            && !can_moderate
            && !has_public_status(ctx, pid)?
            && !can_id(ctx, "read_post", pid)
        {
            return Ok(ixr_error(401, &t(ctx, "Invalid post ID.")));
        }
        let mut post_type = json!("");
        if php::isset(&st, "post_type") {
            let ptn = s(&php::index(&st, "post_type"));
            let ok = rf_models::post_types::get_post_type_object(ctx, &ptn).is_some_and(|p| {
                rf_models::post_types::post_type_supports(ctx, &p.name, "comments")
            });
            if !ok {
                return Ok(ixr_error(404, &t(ctx, "Invalid post type.")));
            }
            post_type = php::index(&st, "post_type");
        }
        let offset = if php::isset(&st, "offset") {
            php::absint(&php::index(&st, "offset"))
        } else {
            0
        };
        let number = if php::isset(&st, "number") {
            php::absint(&php::index(&st, "number"))
        } else {
            10
        };
        let q = json!({
            "status": status, "post_id": post_id, "offset": offset, "number": number,
            "post_type": post_type, "update_comment_post_cache": true,
        });
        let mut out = Vec::new();
        if let rf_models::comments::query::CommentsResult::Comments(list) =
            rf_models::comments::query::get_comments(ctx, &q)?
        {
            for c in &list {
                if !can_moderate && !can_id(ctx, "edit_comment", c.comment_id) {
                    let post = rf_models::posts::get_post(ctx, c.comment_post_id)?;
                    let Some(post) = post else { continue };
                    if !rf_models::post_types::is_post_type_viewable(ctx, &post.post_type)
                        || rf_models::posts::password::post_password_required(ctx, post.id)?
                        || (!has_public_status(ctx, post.id)? && !can_id(ctx, "read_post", post.id))
                    {
                        continue;
                    }
                }
                out.push(self.prepare_comment(ctx, c)?);
            }
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_deleteComment( $args )`.
    pub fn wp_delete_comment(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let comment_id = php::int_cast(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if comment_id <= 0 || rf_models::comments::get_comment(ctx, comment_id as u64)?.is_none() {
            return Ok(ixr_error(404, &t(ctx, "Invalid comment ID.")));
        }
        if !can_id(ctx, "edit_comment", comment_id) {
            return Ok(ixr_error(
                403,
                &t(ctx, "Sorry, you are not allowed to delete this comment."),
            ));
        }
        self.xmlrpc_call(ctx, "wp.deleteComment", &args);
        let status = rf_models::comments::wp_delete_comment(ctx, comment_id as u64, false)?;
        if status {
            do_action(
                ctx,
                "xmlrpc_call_success_wp_deleteComment",
                &[json!(comment_id), php::wp_slash_value(&args)],
            );
        }
        Ok(json!(status))
    }

    /// `wp_xmlrpc_server::wp_editComment( $args )`.
    pub fn wp_edit_comment(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let comment_id = php::int_cast(&arg(&args, 3));
        let cs = arg(&args, 4);
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if comment_id <= 0 || rf_models::comments::get_comment(ctx, comment_id as u64)?.is_none() {
            return Ok(ixr_error(404, &t(ctx, "Invalid comment ID.")));
        }
        if !can_id(ctx, "edit_comment", comment_id) {
            return Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "Sorry, you are not allowed to moderate or edit this comment.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "wp.editComment", &args);
        let mut c = Map::new();
        c.insert("comment_ID".into(), json!(comment_id));
        crate::server::php_isset_offset(ctx, &cs)?;
        if php::isset(&cs, "status") {
            let st = php::index(&cs, "status");
            let ok = matches!(&st, Value::String(x) if rf_models::comments::get_comment_statuses().contains_key(x.as_str()));
            if !ok {
                return Ok(ixr_error(401, &t(ctx, "Invalid comment status.")));
            }
            c.insert("comment_approved".into(), st);
        }
        if !php::empty(&php::index(&cs, "date_created_gmt")) {
            let dc = format!(
                "{}Z",
                date_iso(ctx, &php::index(&cs, "date_created_gmt"))?.trim_end_matches('Z')
            );
            c.insert(
                "comment_date".into(),
                json!(rf_l10n::get_date_from_gmt(ctx, &dc, "Y-m-d H:i:s")),
            );
            c.insert(
                "comment_date_gmt".into(),
                json!(rf_l10n::iso8601_to_datetime(ctx, &dc, "gmt").unwrap_or_default()),
            );
        }
        for (from, to) in [
            ("content", "comment_content"),
            ("author", "comment_author"),
            ("author_url", "comment_author_url"),
            ("author_email", "comment_author_email"),
        ] {
            if php::isset(&cs, from) {
                c.insert(to.into(), php::index(&cs, from));
            }
        }
        let updated = wp_update_comment_kses_first(ctx, comment_id as u64, &Value::Object(c))?;
        match updated {
            Err(e) => Ok(ixr_error(500, e.get_error_message())),
            Ok(0) => Ok(ixr_error(
                500,
                &t(ctx, "Sorry, the comment could not be updated."),
            )),
            Ok(_) => {
                do_action(
                    ctx,
                    "xmlrpc_call_success_wp_editComment",
                    &[json!(comment_id), php::wp_slash_value(&args)],
                );
                Ok(json!(true))
            }
        }
    }

    /// `wp_xmlrpc_server::wp_newComment( $args )`.
    pub fn wp_new_comment(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post = arg(&args, 3);
        let cs = arg(&args, 4);
        let allow_anon = apply_filters_bool(ctx, "xmlrpc_allow_anonymous_comments", false, &[]);
        let user = self.login(ctx, &arg(&args, 1), &arg(&args, 2))?;
        if user.is_none() {
            if allow_anon && rf_core::options::get_option_bool(ctx, "comment_registration") {
                return Ok(ixr_error(
                    403,
                    &t(ctx, "Sorry, you must be logged in to comment."),
                ));
            } else if !allow_anon {
                return Ok(self.error.clone());
            }
        }
        let post_id = if php::is_numeric_value(&post) {
            php::absint(&post)
        } else {
            bridges::url_to_postid(ctx, &s(&post))
        };
        if post_id == 0 || rf_models::posts::get_post(ctx, post_id)?.is_none() {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        }
        if !rf_models::comments::comments_open(ctx, post_id)? {
            return Ok(ixr_error(
                403,
                &t(ctx, "Sorry, comments are closed for this item."),
            ));
        }
        let status = rf_models::posts::get_post_status(ctx, post_id)?.unwrap_or_default();
        if status == "publish"
            && !can_id(ctx, "edit_post", post_id)
            && rf_models::posts::password::post_password_required(ctx, post_id)?
        {
            return Ok(ixr_error(
                403,
                &t(ctx, "Sorry, you are not allowed to comment on this post."),
            ));
        }
        if status == "private" && !can_id(ctx, "read_post", post_id) {
            return Ok(ixr_error(
                403,
                &t(ctx, "Sorry, you are not allowed to comment on this post."),
            ));
        }
        let mut c = Map::new();
        c.insert("comment_post_ID".into(), json!(post_id));
        crate::server::php_read_offset(ctx, &cs)?;
        crate::server::php_string_arg(ctx, "trim", &php::index(&cs, "content"))?;
        c.insert(
            "comment_content".into(),
            json!(php::php_trim(&s(&php::index(&cs, "content")))),
        );
        if let Some(u) = &user {
            c.insert("comment_author".into(), json!(u.display_name));
            c.insert("comment_author_email".into(), json!(u.user_email));
            c.insert("comment_author_url".into(), json!(u.user_url));
            c.insert("user_id".into(), json!(u.id));
        } else {
            let get = |k: &str| {
                if php::isset(&cs, k) {
                    php::index(&cs, k)
                } else {
                    json!("")
                }
            };
            c.insert("comment_author".into(), get("author"));
            c.insert("comment_author_email".into(), get("author_email"));
            c.insert("comment_author_url".into(), get("author_url"));
            c.insert("user_id".into(), json!(0));
            if rf_core::options::get_option_bool(ctx, "require_name_email") {
                let email = s(&c["comment_author_email"]);
                if email.len() < 6 || c["comment_author"] == json!("") {
                    return Ok(ixr_error(
                        403,
                        &t(ctx, "Comment author name and email are required."),
                    ));
                } else if rf_formatting::sanitize::is_email(ctx, &email).is_none() {
                    return Ok(ixr_error(
                        403,
                        &t(ctx, "A valid email address is required."),
                    ));
                }
            }
        }
        let parent = if php::isset(&cs, "comment_parent") {
            php::absint(&php::index(&cs, "comment_parent"))
        } else {
            0
        };
        c.insert("comment_parent".into(), json!(parent));
        let allow_empty = apply_filters_bool(
            ctx,
            "allow_empty_comment",
            false,
            &[Value::Object(c.clone())],
        );
        if !allow_empty && c["comment_content"] == json!("") {
            return Ok(ixr_error(403, &t(ctx, "Comment is required.")));
        }
        self.xmlrpc_call(ctx, "wp.newComment", &args);
        match rf_models::comments::wp_new_comment(ctx, &Value::Object(c), true)? {
            Err(e) => Ok(ixr_error(403, e.get_error_message())),
            Ok(0) => Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "An error occurred while processing your comment. Please ensure all fields are filled correctly and try again.",
                ),
            )),
            Ok(id) => {
                do_action(
                    ctx,
                    "xmlrpc_call_success_wp_newComment",
                    &[json!(id), php::wp_slash_value(&args)],
                );
                Ok(json!(id))
            }
        }
    }

    /// `wp_xmlrpc_server::wp_getCommentStatusList( $args )`.
    pub fn wp_get_comment_status_list(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "publish_posts") {
            return Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "Sorry, you are not allowed to access details about this site.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getCommentStatusList", &args);
        let mut m = Map::new();
        for (k, v) in rf_models::comments::get_comment_statuses() {
            m.insert(k.to_string(), json!(rf_l10n::__(ctx, v, "default")));
        }
        Ok(Value::Object(m))
    }

    /// `wp_xmlrpc_server::wp_getCommentCount( $args )`.
    pub fn wp_get_comment_count(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let post_id = php::int_cast(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if get_post(ctx, post_id)?.is_none_or(|p| p.id == 0) {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        }
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "Sorry, you are not allowed to access details of this post.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getCommentCount", &args);
        let count = rf_models::comments::wp_count_comments(ctx, post_id as u64)?;
        Ok(json!({
            "approved": php::index(&count, "approved"),
            "awaiting_moderation": php::index(&count, "moderated"),
            "spam": php::index(&count, "spam"),
            "total_comments": php::index(&count, "total_comments"),
        }))
    }

    /// `wp_xmlrpc_server::wp_getPostStatusList( $args )`.
    pub fn wp_get_post_status_list(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "Sorry, you are not allowed to access details about this site.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getPostStatusList", &args);
        let mut m = Map::new();
        for (k, v) in rf_models::post_types::get_post_statuses() {
            m.insert(k.to_string(), json!(rf_l10n::__(ctx, v, "default")));
        }
        Ok(Value::Object(m))
    }

    /// `wp_xmlrpc_server::wp_getPageStatusList( $args )`.
    pub fn wp_get_page_status_list(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_pages") {
            return Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "Sorry, you are not allowed to access details about this site.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getPageStatusList", &args);
        let mut m = Map::new();
        for (k, v) in rf_models::post_types::get_page_statuses() {
            m.insert(k.to_string(), json!(rf_l10n::__(ctx, v, "default")));
        }
        Ok(Value::Object(m))
    }

    /// `wp_xmlrpc_server::wp_getPageTemplates( $args )`.
    pub fn wp_get_page_templates(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_pages") {
            return Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "Sorry, you are not allowed to access details about this site.",
                ),
            ));
        }
        let mut m = Map::new();
        for (k, v) in bridges::get_page_templates(ctx) {
            m.insert(k, json!(v));
        }
        m.insert("Default".into(), json!("default"));
        Ok(Value::Object(m))
    }

    // ---------------------------------------------------------------------------------------
    // Options
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::wp_getOptions( $args )`.
    pub fn wp_get_options(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let options = if php::isset(&args, "3") {
            Value::Array(
                php::to_array(&arg(&args, 3))
                    .into_iter()
                    .map(|(_, v)| v)
                    .collect(),
            )
        } else {
            json!([])
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        let options = if php::count(&options) == 0 {
            Value::Array(
                php::entries(&self.blog_options)
                    .into_iter()
                    .map(|(k, _)| json!(k))
                    .collect(),
            )
        } else {
            options
        };
        self.get_options(ctx, &options)
    }

    /// `wp_xmlrpc_server::_getOptions( $options )`.
    pub fn get_options(&mut self, ctx: &Ctx, options: &Value) -> MethodResult {
        let mut data = Map::new();
        let can_manage = can(ctx, "manage_options");
        for option in php::values(options) {
            if php::is_array(&option) || php::is_marker(&option) && !php::is_string(&option) {
                return Err(crate::server::php_fatal_error(
                    ctx,
                    "Uncaught TypeError: array_key_exists(): Argument #1 ($key) must be a valid array offset type",
                ));
            }
            let name = s(&option);
            if !php::key_exists(&self.blog_options, &name) {
                continue;
            }
            let mut entry = php::index(&self.blog_options, &name);
            if php::isset(&entry, "option") {
                let opt = s(&php::index(&entry, "option"));
                php::set(&mut entry, "value", rf_core::options::get_option(ctx, &opt));
                php::unset(&mut entry, "option");
            }
            if !can_manage {
                php::set(&mut entry, "readonly", json!(true));
            }
            data.insert(name, entry);
        }
        Ok(Value::Object(data))
    }

    /// `wp_xmlrpc_server::wp_setOptions( $args )`.
    pub fn wp_set_options(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let options = php::to_array(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "manage_options") {
            return Ok(ixr_error(
                403,
                &t(ctx, "Sorry, you are not allowed to update options."),
            ));
        }
        let mut names = Vec::new();
        for (name, value) in options {
            names.push(json!(name));
            if !php::key_exists(&self.blog_options, &name) {
                continue;
            }
            let entry = php::index(&self.blog_options, &name);
            if php::truthy(&php::index(&entry, "readonly")) {
                continue;
            }
            let opt = s(&php::index(&entry, "option"));
            rf_core::options::update_option(ctx, &opt, value, None)?;
        }
        self.get_options(ctx, &Value::Array(names))
    }

    // ---------------------------------------------------------------------------------------
    // Media, formats, post types, revisions
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::wp_getMediaItem( $args )`.
    pub fn wp_get_media_item(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let id = php::int_cast(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "upload_files") {
            return Ok(ixr_error(
                403,
                &t(ctx, "Sorry, you are not allowed to upload files."),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getMediaItem", &args);
        let Some(att) = get_post(ctx, id)?.filter(|p| p.post_type == "attachment") else {
            return Ok(ixr_error(404, &t(ctx, "Invalid attachment ID.")));
        };
        self.prepare_media_item(ctx, &att, "thumbnail")
    }

    /// `wp_xmlrpc_server::wp_getMediaLibrary( $args )`.
    pub fn wp_get_media_library(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        let st = opt_arg(&args, 3).unwrap_or(json!([]));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "upload_files") {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to upload files."),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getMediaLibrary", &args);
        let parent: Value = if php::isset(&st, "parent_id") {
            json!(php::absint(&php::index(&st, "parent_id")))
        } else {
            json!("")
        };
        let mime = if php::isset(&st, "mime_type") {
            php::index(&st, "mime_type")
        } else {
            json!("")
        };
        let offset = if php::isset(&st, "offset") {
            php::absint(&php::index(&st, "offset")) as i64
        } else {
            0
        };
        let number = if php::isset(&st, "number") {
            php::absint(&php::index(&st, "number")) as i64
        } else {
            -1
        };
        let atts = rf_models::posts::query::get_posts(
            ctx,
            &json!({"post_type": "attachment", "post_parent": parent, "offset": offset, "numberposts": number, "post_mime_type": mime}),
        )?;
        let mut out = Vec::new();
        for a in &atts {
            out.push(self.prepare_media_item(ctx, a, "thumbnail")?);
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_getPostFormats( $args )`.
    pub fn wp_get_post_formats(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        if !can(ctx, "edit_posts") {
            return Ok(ixr_error(
                403,
                &t(
                    ctx,
                    "Sorry, you are not allowed to access details about this site.",
                ),
            ));
        }
        self.xmlrpc_call(ctx, "wp.getPostFormats", &args);
        let mut formats = Map::new();
        for (k, v) in rf_models::posts::formats::get_post_format_strings() {
            formats.insert(
                k.to_string(),
                json!(rf_l10n::_x(ctx, v, "Post format", "default")),
            );
        }
        let mut formats = Value::Object(formats);
        let a3 = arg(&args, 3);
        if php::is_array(&a3)
            && php::truthy(&php::index(&a3, "show-supported"))
            && bridges::current_theme_supports(ctx, "post-formats")
        {
            let supported = bridges::get_theme_support(ctx, "post-formats");
            formats = json!({"all": formats, "supported": php::at(&supported, 0)});
        }
        Ok(formats)
    }

    /// `wp_xmlrpc_server::wp_getPostType( $args )`.
    pub fn wp_get_post_type(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let name = s(&arg(&args, 3));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_posttype_fields",
                json!(["labels", "cap", "taxonomies"]),
                &[json!("wp.getPostType")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getPostType", &args);
        let Some(pt) = rf_models::post_types::get_post_type_object(ctx, &name) else {
            return Ok(ixr_error(403, &t(ctx, "Invalid post type.")));
        };
        if !can(ctx, pt.cap_of("edit_posts")) {
            return Ok(ixr_error(
                401,
                &t(
                    ctx,
                    "Sorry, you are not allowed to edit posts in this post type.",
                ),
            ));
        }
        self.prepare_post_type(ctx, pt, &fields)
    }

    /// `wp_xmlrpc_server::wp_getPostTypes( $args )`.
    pub fn wp_get_post_types(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 3);
        let filter = opt_arg(&args, 3).unwrap_or(json!({"public": true}));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_posttype_fields",
                json!(["labels", "cap", "taxonomies"]),
                &[json!("wp.getPostTypes")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getPostTypes", &args);
        let filter = object_list_filter(ctx, &filter)?;
        let mut out = Map::new();
        for pt in rf_models::post_types::get_post_types_objects(ctx, &filter, "and") {
            if !can(ctx, pt.cap_of("edit_posts")) {
                continue;
            }
            out.insert(pt.name.clone(), self.prepare_post_type(ctx, pt, &fields)?);
        }
        Ok(Value::Object(out))
    }

    /// `wp_xmlrpc_server::wp_getRevisions( $args )`.
    pub fn wp_get_revisions(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 4);
        let post_id = php::int_cast(&arg(&args, 3));
        let fields = match opt_arg(&args, 4) {
            Some(f) => f,
            None => apply_filters(
                ctx,
                "xmlrpc_default_revision_fields",
                json!(["post_date", "post_date_gmt"]),
                &[json!("wp.getRevisions")],
            ),
        };
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.getRevisions", &args);
        let Some(post) = get_post(ctx, post_id)? else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if !can_id(ctx, "edit_post", post_id) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit posts."),
            ));
        }
        if !rf_models::revisions::wp_revisions_enabled(ctx, &post) {
            return Ok(ixr_error(401, &t(ctx, "Sorry, revisions are disabled.")));
        }
        let revisions = rf_models::revisions::wp_get_post_revisions(ctx, post.id, &json!({}))?;
        let mut out = Vec::new();
        for rev in revisions.values() {
            if !can_id(ctx, "read_post", rev.id) {
                continue;
            }
            if rf_models::revisions::wp_is_post_autosave(ctx, rev.id)?.is_some() {
                continue;
            }
            let rv = rev.to_value();
            out.push(self.prepare_post(ctx, rev, &rv, &fields)?);
        }
        Ok(Value::Array(out))
    }

    /// `wp_xmlrpc_server::wp_restoreRevision( $args )`.
    pub fn wp_restore_revision(&mut self, ctx: &Ctx, args: Value) -> MethodResult {
        min_args_or_return!(self, ctx, args, 3);
        let revision_id = php::int_cast(&arg(&args, 3));
        login_or_return!(self, ctx, arg(&args, 1), arg(&args, 2));
        self.xmlrpc_call(ctx, "wp.restoreRevision", &args);
        let rev = if revision_id > 0 {
            rf_models::revisions::wp_get_post_revision(ctx, revision_id as u64)?
        } else {
            None
        };
        let Some(rev) = rev else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if rf_models::revisions::wp_is_post_autosave(ctx, rev.id)?.is_some() {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        }
        let Some(post) = rf_models::posts::get_post(ctx, rev.post_parent)? else {
            return Ok(ixr_error(404, &t(ctx, "Invalid post ID.")));
        };
        if !can_id(ctx, "edit_post", rev.post_parent) {
            return Ok(ixr_error(
                401,
                &t(ctx, "Sorry, you are not allowed to edit this post."),
            ));
        }
        if !rf_models::revisions::wp_revisions_enabled(ctx, &post) {
            return Ok(ixr_error(401, &t(ctx, "Sorry, revisions are disabled.")));
        }
        let r = rf_models::revisions::wp_restore_post_revision(ctx, revision_id as u64, None)?;
        Ok(json!(matches!(r, Some(Ok(id)) if id != 0)))
    }

    // ---------------------------------------------------------------------------------------
    // Shared helpers
    // ---------------------------------------------------------------------------------------

    /// `wp_xmlrpc_server::add_enclosure_if_new( $post_id, $enclosure )`.
    pub fn add_enclosure_if_new(&self, ctx: &Ctx, post_id: u64, enclosure: &Value) -> RfResult<()> {
        if php::is_array(enclosure)
            && php::isset(enclosure, "url")
            && php::isset(enclosure, "length")
            && php::isset(enclosure, "type")
        {
            let enc = format!(
                "{}\n{}\n{}\n",
                s(&php::index(enclosure, "url")),
                s(&php::index(enclosure, "length")),
                s(&php::index(enclosure, "type"))
            );
            let existing = rf_models::meta::get_post_meta(ctx, post_id, "enclosure", false)?;
            let found = php::values(&existing)
                .iter()
                .any(|e| s(e).trim_end_matches('\n') == enc.trim_end_matches('\n'));
            if !found {
                rf_models::meta::add_post_meta(ctx, post_id, "enclosure", json!(enc), false)?;
            }
        }
        Ok(())
    }

    /// `wp_xmlrpc_server::attach_uploads( $post_id, $post_content )`.
    pub fn attach_uploads(&self, ctx: &Ctx, post_id: u64, post_content: &str) -> RfResult<()> {
        let sql = format!(
            "SELECT ID, guid FROM {} WHERE post_parent = '0' AND post_type = 'attachment'",
            ctx.db().posts()
        );
        for r in ctx.db().get_results(&sql, ())? {
            let guid = r.s("guid");
            if !guid.is_empty() && guid != "0" && post_content.contains(guid) {
                ctx.db().update(
                    &ctx.db().posts(),
                    &[("post_parent", rf_core::db::DbValue::from(post_id))],
                    &[("ID", rf_core::db::DbValue::from(r.u64("ID")))],
                )?;
            }
        }
        Ok(())
    }

    /// The `post_thumbnail_id` value used by the MetaWeblog structs.
    pub(crate) fn thumbnail_value(ctx: &Ctx, post_id: u64) -> RfResult<Value> {
        thumbnail_id_value(ctx, post_id)
    }

    /// Category names of a post (`get_cat_name()` of `wp_get_post_categories()`).
    pub(crate) fn category_names(ctx: &Ctx, post_id: u64) -> RfResult<Vec<Value>> {
        let mut out = Vec::new();
        for id in post_category_ids(ctx, post_id)? {
            out.push(json!(rf_models::terms::get_cat_name(ctx, id)?));
        }
        Ok(out)
    }
}

/// The `$args` of `wp_filter_object_list()` (via `get_post_types()` / `get_taxonomies()`)
/// as PHP sees it: an empty value matches everything, a list filters on the numeric
/// properties (so nothing matches), any other scalar or object is a fatal `count()` error.
fn object_list_filter(ctx: &Ctx, filter: &Value) -> RfResult<Value> {
    match filter {
        Value::Array(a) => Ok(Value::Object(
            a.iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect(),
        )),
        Value::Object(_) if php::is_array(filter) => Ok(filter.clone()),
        v if php::empty(v) => Ok(json!({})),
        v => Err(crate::server::php_fatal_error(
            ctx,
            &format!(
                "Uncaught TypeError: count(): Argument #1 ($value) must be of type Countable|array, {} given",
                php::type_name(v)
            ),
        )),
    }
}

/// `wp_update_comment( $commentarr, true )` with WordPress' filter order: for a comment
/// whose author lacks `unfiltered_html`, PHP adds `wp_filter_kses` to `pre_comment_content`
/// (priority 10, before `wp_rel_ugc` at 15) for the duration of the update. rf-models
/// applies kses *after* `wp_filter_comment()` (stripping the `rel="nofollow ugc"` just
/// added); installing the filter here like PHP makes rf-models skip its own pass.
fn wp_update_comment_kses_first(
    ctx: &Ctx,
    comment_id: u64,
    commentarr: &Value,
) -> RfResult<Result<u64, rf_core::WpError>> {
    let already = ctx
        .hooks
        .borrow()
        .has_filter("pre_comment_content", Some("wp_filter_kses"))
        .is_some();
    let mut added = false;
    if !already
        && let Some(old) = rf_models::comments::get_comment(ctx, comment_id)?
        && !rf_models::capabilities::user_can(ctx, old.user_id, "unfiltered_html", &[])
    {
        rf_core::hooks::add_filter(ctx, "pre_comment_content", "wp_filter_kses", 10, |ctx, v, _| {
            Value::from(rf_formatting::kses::wp_filter_kses(ctx, &php::to_str(&v)))
        });
        added = true;
    }
    let r = rf_models::comments::wp_update_comment(ctx, commentarr, true);
    if added {
        rf_core::hooks::remove_filter(ctx, "pre_comment_content", "wp_filter_kses", Some(10));
    }
    r
}
