//! The `wp_xmlrpc_server::_prepare_*()` helpers and the `xmlrpc_prepare_*` filters.

use crate::bridges;
use crate::compat;
use crate::php;
use crate::server::{WpXmlrpcServer, has_field, s};
use rf_core::hooks::apply_filters;
use rf_core::{Ctx, RfResult, Value};
use rf_models::terms::query::TermsResult;
use rf_models::{Comment, Post, PostType, Taxonomy, Term, User};
use serde_json::{Map, json};

/// `get_post_thumbnail_id()` as the PHP value (`false` for a missing post).
pub(crate) fn thumbnail_id_value(ctx: &Ctx, post_id: u64) -> RfResult<Value> {
    Ok(
        match rf_models::attachments::get_post_thumbnail_id(ctx, post_id)? {
            Some(id) => json!(id),
            None => Value::Bool(false),
        },
    )
}

/// `wp_get_post_categories( $post_id )` → term IDs.
pub(crate) fn post_category_ids(ctx: &Ctx, post_id: u64) -> RfResult<Vec<u64>> {
    Ok(
        match rf_models::terms::wp_get_post_categories(ctx, post_id, &json!({}))? {
            Ok(TermsResult::Ids(ids)) => ids,
            Ok(TermsResult::Terms(t)) => t.into_iter().map(|t| t.term_id).collect(),
            _ => Vec::new(),
        },
    )
}

/// `wp_get_post_tags( $post_id )` → term objects.
pub(crate) fn post_tags(ctx: &Ctx, post_id: u64) -> RfResult<Vec<Term>> {
    Ok(
        match rf_models::terms::wp_get_post_tags(ctx, post_id, &json!({}))? {
            Ok(TermsResult::Terms(t)) => t,
            _ => Vec::new(),
        },
    )
}

impl WpXmlrpcServer {
    /// `wp_xmlrpc_server::_prepare_taxonomy( $taxonomy, $fields )`.
    pub fn prepare_taxonomy(
        &self,
        ctx: &Ctx,
        taxonomy: &Taxonomy,
        fields: &Value,
    ) -> RfResult<Value> {
        crate::server::check_fields(ctx, fields)?;
        let tv = rf_models::taxonomies::taxonomy_to_value(taxonomy);
        let mut m = Map::new();
        m.insert("name".into(), json!(taxonomy.name));
        m.insert("label".into(), php::index(&tv, "label"));
        m.insert("hierarchical".into(), json!(taxonomy.hierarchical));
        m.insert("public".into(), json!(taxonomy.public));
        m.insert("show_ui".into(), json!(taxonomy.show_ui));
        m.insert("_builtin".into(), json!(taxonomy.builtin));
        if has_field(fields, "labels") {
            m.insert("labels".into(), object_to_array(php::index(&tv, "labels")));
        }
        if has_field(fields, "cap") {
            m.insert("cap".into(), object_to_array(php::index(&tv, "cap")));
        }
        if has_field(fields, "menu") {
            m.insert("show_in_menu".into(), json!(taxonomy.show_in_menu));
        }
        if has_field(fields, "object_type") {
            let mut seen: Vec<String> = Vec::new();
            let mut out = Map::new();
            for (k, v) in php::to_array(&php::index(&tv, "object_type")) {
                let sv = s(&v);
                if !seen.contains(&sv) {
                    seen.push(sv);
                    out.insert(k, v);
                }
            }
            m.insert("object_type".into(), Value::Object(out));
        }
        Ok(apply_filters(
            ctx,
            "xmlrpc_prepare_taxonomy",
            Value::Object(m),
            &[tv, fields.clone()],
        ))
    }

    /// `wp_xmlrpc_server::_prepare_term( $term )` for a term object/array value.
    pub fn prepare_term(&self, ctx: &Ctx, term: &Value) -> RfResult<Value> {
        let mut t = match term {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        for k in ["term_id", "term_group", "term_taxonomy_id", "parent"] {
            let v = s(t.get(k).unwrap_or(&Value::Null));
            t.insert(k.into(), json!(v));
        }
        let count = php::int_cast(t.get("count").unwrap_or(&Value::Null));
        t.insert("count".into(), json!(count));
        let term_id = php::int_cast(&t["term_id"]).max(0) as u64;
        t.insert(
            "custom_fields".into(),
            self.get_term_custom_fields(ctx, term_id)?,
        );
        Ok(apply_filters(
            ctx,
            "xmlrpc_prepare_term",
            Value::Object(t),
            std::slice::from_ref(term),
        ))
    }

    /// [`Self::prepare_term`] for a `WP_Term`.
    pub fn prepare_wp_term(&self, ctx: &Ctx, term: &Term) -> RfResult<Value> {
        self.prepare_term(ctx, &bridges::term_value(term))
    }

    /// `wp_xmlrpc_server::_prepare_post( $post, $fields )`. `post_arr` is the PHP array
    /// handed to the filter (`get_post( ARRAY_A )` / `get_object_vars()`).
    pub fn prepare_post(
        &self,
        ctx: &Ctx,
        post: &Post,
        post_arr: &Value,
        fields: &Value,
    ) -> RfResult<Value> {
        crate::server::check_fields(ctx, fields)?;
        let mut out = Map::new();
        out.insert("post_id".into(), json!(post.id.to_string()));
        let mut pf = Map::new();
        pf.insert("post_title".into(), json!(post.post_title));
        pf.insert("post_date".into(), Self::convert_date(ctx, &post.post_date));
        pf.insert(
            "post_date_gmt".into(),
            Self::convert_date_gmt(ctx, &post.post_date_gmt, &post.post_date),
        );
        pf.insert(
            "post_modified".into(),
            Self::convert_date(ctx, &post.post_modified),
        );
        pf.insert(
            "post_modified_gmt".into(),
            Self::convert_date_gmt(ctx, &post.post_modified_gmt, &post.post_modified),
        );
        pf.insert("post_status".into(), json!(post.post_status));
        pf.insert("post_type".into(), json!(post.post_type));
        pf.insert("post_name".into(), json!(post.post_name));
        pf.insert("post_author".into(), json!(post.post_author.to_string()));
        pf.insert("post_password".into(), json!(post.post_password));
        pf.insert("post_excerpt".into(), json!(post.post_excerpt));
        pf.insert("post_content".into(), json!(post.post_content));
        pf.insert("post_parent".into(), json!(post.post_parent.to_string()));
        pf.insert("post_mime_type".into(), json!(post.post_mime_type));
        pf.insert(
            "link".into(),
            match bridges::get_permalink_id(ctx, post.id) {
                Some(l) => json!(l),
                None => Value::Bool(false),
            },
        );
        pf.insert("guid".into(), json!(post.guid));
        pf.insert("menu_order".into(), json!(post.menu_order));
        pf.insert("comment_status".into(), json!(post.comment_status));
        pf.insert("ping_status".into(), json!(post.ping_status));
        pf.insert(
            "sticky".into(),
            json!(post.post_type == "post" && rf_models::posts::is_sticky(ctx, post.id)),
        );
        let mut thumb = json!([]);
        if let Some(tid) = rf_models::attachments::get_post_thumbnail_id(ctx, post.id)?
            && tid != 0
        {
            let size = if bridges::current_theme_supports(ctx, "post-thumbnail") {
                "post-thumbnail"
            } else {
                "thumbnail"
            };
            match rf_models::posts::get_post(ctx, tid.max(0) as u64)? {
                Some(att) => thumb = self.prepare_media_item(ctx, &att, size)?,
                None => thumb = self.prepare_media_item(ctx, &Post::default(), size)?,
            }
        }
        pf.insert("post_thumbnail".into(), thumb);
        if post.post_status == "future" {
            pf.insert("post_status".into(), json!("publish"));
        }
        let format = rf_models::posts::formats::get_post_format(ctx, post.id)?;
        pf.insert(
            "post_format".into(),
            json!(
                format
                    .filter(|f| !f.is_empty() && f != "0")
                    .unwrap_or_else(|| "standard".into())
            ),
        );
        if has_field(fields, "post") {
            for (k, v) in pf {
                out.insert(k, v);
            }
        } else {
            for (k, v) in pf {
                if has_field_key(fields, &k) {
                    out.insert(k, v);
                }
            }
        }
        if has_field(fields, "taxonomies") || has_field(fields, "terms") {
            let taxes =
                rf_models::taxonomies::get_object_taxonomies(ctx, &[post.post_type.as_str()]);
            let tax_refs: Vec<&str> = taxes.iter().map(String::as_str).collect();
            let mut terms = Vec::new();
            if let Ok(TermsResult::Terms(list)) =
                rf_models::terms::wp_get_object_terms(ctx, &[post.id], &tax_refs, &json!({}))?
            {
                for t in &list {
                    terms.push(self.prepare_wp_term(ctx, t)?);
                }
            }
            out.insert("terms".into(), Value::Array(terms));
        }
        if has_field(fields, "custom_fields") {
            out.insert(
                "custom_fields".into(),
                self.get_custom_fields(ctx, post.id)?,
            );
        }
        if has_field(fields, "enclosure") {
            let mut enc = Map::new();
            let encs = rf_models::meta::get_post_meta(ctx, post.id, "enclosure", false)?;
            let list = php::values(&encs);
            if let Some(first) = list.first() {
                let data: Vec<String> = s(first).split('\n').map(str::to_string).collect();
                let part = |i: usize| data.get(i).cloned().unwrap_or_default();
                enc.insert(
                    "url".into(),
                    json!(php::php_trim(&php::htmlspecialchars(&part(0)))),
                );
                enc.insert(
                    "length".into(),
                    json!(php::int_cast_str(php::php_trim(&part(1)))),
                );
                enc.insert("type".into(), json!(php::php_trim(&part(2))));
            }
            out.insert(
                "enclosure".into(),
                if enc.is_empty() {
                    json!([])
                } else {
                    Value::Object(enc)
                },
            );
        }
        Ok(apply_filters(
            ctx,
            "xmlrpc_prepare_post",
            Value::Object(out),
            &[post_arr.clone(), fields.clone()],
        ))
    }

    /// `wp_xmlrpc_server::_prepare_post_type( $post_type, $fields )`.
    pub fn prepare_post_type(
        &self,
        ctx: &Ctx,
        pt: &PostType,
        fields: &Value,
    ) -> RfResult<Value> {
        crate::server::check_fields(ctx, fields)?;
        let pv = pt.to_value();
        let mut m = Map::new();
        m.insert("name".into(), json!(pt.name));
        m.insert("label".into(), php::index(&pv, "label"));
        m.insert("hierarchical".into(), json!(pt.hierarchical));
        m.insert("public".into(), json!(pt.public));
        m.insert("show_ui".into(), json!(pt.show_ui));
        m.insert("_builtin".into(), json!(pt.builtin));
        m.insert("has_archive".into(), json!(php::truthy(&pt.has_archive)));
        let supports: Map<String, Value> =
            rf_models::post_types::get_all_post_type_supports(ctx, &pt.name)
                .into_iter()
                .collect();
        m.insert("supports".into(), Value::Object(supports));
        if has_field(fields, "labels") {
            m.insert("labels".into(), object_to_array(php::index(&pv, "labels")));
        }
        if has_field(fields, "cap") {
            m.insert("cap".into(), object_to_array(php::index(&pv, "cap")));
            m.insert("map_meta_cap".into(), json!(pt.map_meta_cap));
        }
        if has_field(fields, "menu") {
            m.insert(
                "menu_position".into(),
                json!(php::int_cast(&php::index(&pv, "menu_position"))),
            );
            m.insert("menu_icon".into(), php::index(&pv, "menu_icon"));
            m.insert("show_in_menu".into(), json!(php::truthy(&pt.show_in_menu)));
        }
        if has_field(fields, "taxonomies") {
            m.insert(
                "taxonomies".into(),
                json!(rf_models::taxonomies::get_object_taxonomies(
                    ctx,
                    &[pt.name.as_str()]
                )),
            );
        }
        Ok(apply_filters(
            ctx,
            "xmlrpc_prepare_post_type",
            Value::Object(m),
            &[pv],
        ))
    }

    /// `wp_xmlrpc_server::_prepare_media_item( $media_item, $thumbnail_size )`.
    pub fn prepare_media_item(
        &self,
        ctx: &Ctx,
        item: &Post,
        thumbnail_size: &str,
    ) -> RfResult<Value> {
        let link = match rf_models::attachments::wp_get_attachment_url(ctx, item.id)? {
            Some(u) => json!(u),
            None => Value::Bool(false),
        };
        let metadata =
            match rf_models::attachments::wp_get_attachment_metadata(ctx, item.id, false)? {
                Some(m) => Value::Object(m),
                None => Value::Bool(false),
            };
        let mut m = Map::new();
        m.insert("attachment_id".into(), json!(item.id.to_string()));
        m.insert(
            "date_created_gmt".into(),
            Self::convert_date_gmt(ctx, &item.post_date_gmt, &item.post_date),
        );
        m.insert("parent".into(), json!(item.post_parent));
        m.insert("link".into(), link.clone());
        m.insert("title".into(), json!(item.post_title));
        m.insert("caption".into(), json!(item.post_excerpt));
        m.insert("description".into(), json!(item.post_content));
        m.insert("metadata".into(), metadata);
        m.insert("type".into(), json!(item.post_mime_type));
        m.insert(
            "alt".into(),
            rf_models::meta::get_post_meta(ctx, item.id, "_wp_attachment_image_alt", true)?,
        );
        let size = rf_models::attachments::ImageSize::Named(thumbnail_size.to_string());
        let thumb = match rf_models::attachments::image_downsize(ctx, item.id, &size)? {
            Some(src) => json!(src.0),
            None => link,
        };
        m.insert("thumbnail".into(), thumb);
        Ok(apply_filters(
            ctx,
            "xmlrpc_prepare_media_item",
            Value::Object(m),
            &[item.to_value(), json!(thumbnail_size)],
        ))
    }

    /// `wp_xmlrpc_server::_prepare_page( $page )`.
    pub fn prepare_page(&self, ctx: &Ctx, page: &Post) -> RfResult<Value> {
        let (main, extended, _) = crate::compat::get_extended(&page.post_content);
        let link = match bridges::get_permalink_id(ctx, page.id) {
            Some(l) => json!(l),
            None => Value::Bool(false),
        };
        let mut parent_title = String::new();
        if page.post_parent != 0 {
            parent_title = rf_models::posts::get_post(ctx, page.post_parent)?
                .map(|p| p.post_title)
                .unwrap_or_default();
        }
        let allow_comments = i64::from(rf_models::comments::comments_open(ctx, page.id)?);
        let allow_pings = i64::from(rf_models::comments::pings_open(ctx, page.id)?);
        let page_date = Self::convert_date(ctx, &page.post_date);
        let page_date_gmt = Self::convert_date_gmt(ctx, &page.post_date_gmt, &page.post_date);
        let mut categories = Vec::new();
        if rf_models::taxonomies::is_object_in_taxonomy(ctx, "page", "category") {
            for id in post_category_ids(ctx, page.id)? {
                categories.push(json!(rf_models::terms::get_cat_name(ctx, id)?));
            }
        }
        let author = rf_models::users::get_userdata(ctx, page.post_author)?;
        let template = compat::get_page_template_slug(ctx, page.id)
            .filter(|t| !t.is_empty() && t != "0")
            .unwrap_or_else(|| "default".into());
        let display = author
            .as_ref()
            .map(|a| json!(a.display_name))
            .unwrap_or(Value::Null);
        let mut m = Map::new();
        m.insert("dateCreated".into(), page_date);
        m.insert("userid".into(), json!(page.post_author.to_string()));
        m.insert("page_id".into(), json!(page.id));
        m.insert("page_status".into(), json!(page.post_status));
        m.insert("description".into(), json!(main));
        m.insert("title".into(), json!(page.post_title));
        m.insert("link".into(), link.clone());
        m.insert("permaLink".into(), link);
        m.insert("categories".into(), Value::Array(categories));
        m.insert("excerpt".into(), json!(page.post_excerpt));
        m.insert("text_more".into(), json!(extended));
        m.insert("mt_allow_comments".into(), json!(allow_comments));
        m.insert("mt_allow_pings".into(), json!(allow_pings));
        m.insert("wp_slug".into(), json!(page.post_name));
        m.insert("wp_password".into(), json!(page.post_password));
        m.insert("wp_author".into(), display.clone());
        m.insert("wp_page_parent_id".into(), json!(page.post_parent));
        m.insert("wp_page_parent_title".into(), json!(parent_title));
        m.insert("wp_page_order".into(), json!(page.menu_order));
        m.insert(
            "wp_author_id".into(),
            json!(
                author
                    .as_ref()
                    .map(|a| a.id.to_string())
                    .unwrap_or_default()
            ),
        );
        m.insert("wp_author_display_name".into(), display);
        m.insert("date_created_gmt".into(), page_date_gmt);
        m.insert(
            "custom_fields".into(),
            self.get_custom_fields(ctx, page.id)?,
        );
        m.insert("wp_page_template".into(), json!(template));
        Ok(apply_filters(
            ctx,
            "xmlrpc_prepare_page",
            Value::Object(m),
            &[page.to_value()],
        ))
    }

    /// `wp_xmlrpc_server::_prepare_comment( $comment )`.
    pub fn prepare_comment(&self, ctx: &Ctx, c: &Comment) -> RfResult<Value> {
        use rf_models::capabilities::current_user_can;
        let date_gmt = Self::convert_date_gmt(ctx, &c.comment_date_gmt, &c.comment_date);
        let status = match c.comment_approved.as_str() {
            "0" => "hold".to_string(),
            "spam" => "spam".to_string(),
            "1" => "approve".to_string(),
            other => other.to_string(),
        };
        let can = current_user_can(ctx, "moderate_comments", &[])
            || current_user_can(ctx, "edit_comment", &[json!(c.comment_id)]);
        let mut m = Map::new();
        m.insert("date_created_gmt".into(), date_gmt);
        m.insert("user_id".into(), json!(c.user_id.to_string()));
        m.insert("comment_id".into(), json!(c.comment_id.to_string()));
        m.insert("parent".into(), json!(c.comment_parent.to_string()));
        m.insert("status".into(), json!(status));
        m.insert("content".into(), json!(c.comment_content));
        m.insert("link".into(), json!(bridges::get_comment_link(ctx, c)));
        m.insert("post_id".into(), json!(c.comment_post_id.to_string()));
        m.insert(
            "post_title".into(),
            json!(bridges::get_the_title(ctx, c.comment_post_id)),
        );
        m.insert("author".into(), json!(c.comment_author));
        m.insert("author_url".into(), json!(c.comment_author_url));
        m.insert(
            "author_email".into(),
            json!(if can {
                c.comment_author_email.as_str()
            } else {
                ""
            }),
        );
        m.insert(
            "author_ip".into(),
            json!(if can {
                c.comment_author_ip.as_str()
            } else {
                ""
            }),
        );
        m.insert("type".into(), json!(c.comment_type));
        let cv = rf_models::comments::comment_to_value(c);
        Ok(apply_filters(
            ctx,
            "xmlrpc_prepare_comment",
            Value::Object(m),
            &[cv],
        ))
    }

    /// `wp_xmlrpc_server::_prepare_user( $user, $fields )`.
    pub fn prepare_user(&self, ctx: &Ctx, user: &User, fields: &Value) -> RfResult<Value> {
        crate::server::check_fields(ctx, fields)?;
        let meta = |k: &str| compat::user_meta(ctx, user.id, k);
        let mut out = Map::new();
        out.insert("user_id".into(), json!(user.id.to_string()));
        let mut uf = Map::new();
        uf.insert("username".into(), json!(user.user_login));
        uf.insert("first_name".into(), json!(meta("first_name")));
        uf.insert("last_name".into(), json!(meta("last_name")));
        uf.insert(
            "registered".into(),
            Self::convert_date(ctx, &user.user_registered),
        );
        uf.insert("bio".into(), json!(meta("description")));
        uf.insert("email".into(), json!(user.user_email));
        uf.insert("nickname".into(), json!(meta("nickname")));
        uf.insert("nicename".into(), json!(user.user_nicename));
        uf.insert("url".into(), json!(user.user_url));
        uf.insert("display_name".into(), json!(user.display_name));
        uf.insert("roles".into(), json!(user.roles));
        let mut fields_v = fields.clone();
        if has_field(fields, "all") {
            for (k, v) in uf {
                out.insert(k, v);
            }
        } else {
            if has_field(fields, "basic") {
                let mut list = php::values(fields);
                for b in [
                    "username",
                    "email",
                    "registered",
                    "display_name",
                    "nicename",
                ] {
                    list.push(json!(b));
                }
                fields_v = Value::Array(list);
            }
            for (k, v) in uf {
                if has_field_key(&fields_v, &k) {
                    out.insert(k, v);
                }
            }
        }
        let uv = json!({"ID": user.id, "user_login": user.user_login, "user_email": user.user_email, "display_name": user.display_name, "roles": user.roles});
        Ok(apply_filters(
            ctx,
            "xmlrpc_prepare_user",
            Value::Object(out),
            &[uv, fields_v],
        ))
    }
}

/// `array_flip( $fields )` membership (loose string keys).
fn has_field_key(fields: &Value, key: &str) -> bool {
    php::values(fields).iter().any(|f| match f {
        Value::String(x) => x == key,
        Value::Number(_) | Value::Bool(_) => php::to_str(f) == key,
        _ => false,
    })
}

/// PHP `(array) $object`: an object value with its property order.
fn object_to_array(v: Value) -> Value {
    match v {
        Value::Null => json!([]),
        other => other,
    }
}
