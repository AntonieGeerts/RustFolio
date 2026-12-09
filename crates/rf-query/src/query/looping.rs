//! The Loop (`the_post`, `have_posts` ...), the comment loop, the queried object and
//! `setup_postdata()` / `generate_postdata()` of `WP_Query`.

use super::{QueriedObject, WpQuery};
use crate::state::with_globals_mut;
use crate::util::{arr, vs};
use rf_core::hooks::{apply_filters, do_action, do_action_ref, has_filter};
use rf_core::options::get_option;
use rf_core::php::{absint, truthy, value_intval};
use rf_core::{Ctx, Value, json};
use rf_models::{Comment, Post, User};
use std::rc::Rc;

/// The values `WP_Query::generate_postdata()` computes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PostData {
    pub id: u64,
    pub authordata: Option<User>,
    pub currentday: Option<String>,
    pub currentmonth: Option<String>,
    pub page: i64,
    pub pages: Vec<String>,
    pub multipage: bool,
    pub more: bool,
    pub numpages: i64,
}

impl WpQuery {
    /// `WP_Query::next_post()`.
    pub fn next_post(&self) -> Option<Post> {
        let mut d = self.data_mut();
        d.current_post += 1;
        let p = d.posts.get(d.current_post as usize).cloned();
        d.post = p.clone();
        p
    }

    /// `WP_Query::the_post()`.
    pub fn the_post(self: &Rc<Self>, ctx: &Ctx) {
        let (in_loop, fields) = {
            let d = self.data();
            (
                d.in_the_loop,
                d.query_vars.get("fields").map(vs).unwrap_or_default(),
            )
        };
        if !in_loop {
            let objects: Vec<Post> = if fields == "all" {
                self.posts()
            } else {
                let ids: Vec<u64> = self.posts().iter().map(|p| p.id).collect();
                let (t, m) = {
                    let d = self.data();
                    (
                        d.query_vars
                            .get("update_post_term_cache")
                            .is_some_and(truthy),
                        d.query_vars
                            .get("update_post_meta_cache")
                            .is_some_and(truthy),
                    )
                };
                if let Err(e) = super::posts::prime_post_caches(ctx, &ids, t, m) {
                    tracing::warn!("prime_post_caches: {e}");
                }
                ids.iter()
                    .filter_map(|id| rf_models::posts::get_post(ctx, *id).ok().flatten())
                    .collect()
            };
            super::posts::update_post_author_caches(ctx, &objects);
        }
        let started = {
            let mut d = self.data_mut();
            d.in_the_loop = true;
            d.before_loop = false;
            d.current_post == -1
        };
        if started {
            self.action_this(ctx, "loop_start");
        }
        let mut post = self.next_post();
        if fields != "all"
            && let Some(p) = &post
        {
            post = rf_models::posts::get_post(ctx, p.id).ok().flatten();
        }
        crate::state::set_global_post(ctx, post.clone());
        if let Some(p) = post {
            self.setup_postdata(ctx, &p);
        }
    }

    /// `WP_Query::have_posts()`.
    pub fn have_posts(self: &Rc<Self>, ctx: &Ctx) -> bool {
        let (cur, count) = {
            let d = self.data();
            (d.current_post, d.post_count)
        };
        if cur + 1 < count {
            return true;
        } else if cur + 1 == count && count > 0 {
            self.action_this(ctx, "loop_end");
            self.rewind_posts();
        } else if count == 0 {
            self.data_mut().before_loop = false;
            if has_filter(ctx, "loop_no_results") {
                let snap = self.to_value();
                self.with_hook(ctx, || do_action(ctx, "loop_no_results", &[snap]));
            }
        }
        self.data_mut().in_the_loop = false;
        false
    }

    /// `WP_Query::rewind_posts()`.
    pub fn rewind_posts(&self) {
        let mut d = self.data_mut();
        d.current_post = -1;
        if d.post_count > 0 {
            d.post = d.posts.first().cloned();
        }
    }

    /// `WP_Query::next_comment()`.
    pub fn next_comment(&self) -> Option<Comment> {
        let mut d = self.data_mut();
        d.current_comment += 1;
        let c = d.comments.get(d.current_comment as usize).cloned();
        d.comment = c.clone();
        c
    }

    /// `WP_Query::the_comment()` (sets the global `$comment`, see [`crate::global_comment`]).
    pub fn the_comment(&self, ctx: &Ctx) {
        let c = self.next_comment();
        with_globals_mut(ctx, |g| g.comment = c);
        if self.data().current_comment == 0 {
            do_action(ctx, "comment_loop_start", &[]);
        }
    }

    /// `WP_Query::have_comments()`.
    pub fn have_comments(&self) -> bool {
        let (cur, count) = {
            let d = self.data();
            (d.current_comment, d.comment_count)
        };
        if cur + 1 < count {
            return true;
        } else if cur + 1 == count {
            self.rewind_comments();
        }
        false
    }

    /// `WP_Query::rewind_comments()`.
    pub fn rewind_comments(&self) {
        let mut d = self.data_mut();
        d.current_comment = -1;
        if d.comment_count > 0 {
            d.comment = d.comments.first().cloned();
        }
    }

    /// `WP_Query::get_queried_object()`.
    pub fn get_queried_object(&self, ctx: &Ctx) -> Option<QueriedObject> {
        if let Some(qo) = &self.data().queried_object {
            return qo.clone();
        }
        {
            let mut d = self.data_mut();
            d.queried_object = Some(None);
            d.queried_object_id = None;
        }
        let f = self.flags();
        let mut obj: Option<QueriedObject> = None;
        let mut obj_id: Option<i64> = None;
        if f.is_category || f.is_tag || f.is_tax {
            let mut term: Option<rf_models::Term> = None;
            if f.is_category {
                let cat = self.get("cat", json!(""));
                let name = self.get("category_name", json!(""));
                if truthy(&cat) {
                    term = rf_models::terms::get_term(ctx, absint(&cat), "category")
                        .ok()
                        .flatten();
                } else if truthy(&name) {
                    term = rf_models::terms::get_term_by(ctx, "slug", &name, "category")
                        .ok()
                        .flatten();
                }
            } else if f.is_tag {
                let tag_id = self.get("tag_id", json!(""));
                let tag = self.get("tag", json!(""));
                if truthy(&tag_id) {
                    term = rf_models::terms::get_term(ctx, absint(&tag_id), "post_tag")
                        .ok()
                        .flatten();
                } else if truthy(&tag) {
                    term = rf_models::terms::get_term_by(ctx, "slug", &tag, "post_tag")
                        .ok()
                        .flatten();
                }
            } else {
                let first = self.data().tax_query.as_ref().and_then(|t| {
                    t.queried_terms
                        .iter()
                        .next()
                        .map(|(k, v)| (k.clone(), v.clone()))
                });
                if let Some((tax, qt)) = first
                    && let Some(terms) = qt.terms.filter(|t| !t.is_empty())
                {
                    let t0 = terms[0].clone();
                    let field = qt.field.unwrap_or_default();
                    term = if field == "term_id" {
                        rf_models::terms::get_term(ctx, absint(&t0), &tax)
                            .ok()
                            .flatten()
                    } else {
                        rf_models::terms::get_term_by(ctx, &field, &t0, &tax)
                            .ok()
                            .flatten()
                    };
                }
            }
            if let Some(t) = term {
                obj_id = Some(t.term_id as i64);
                obj = Some(QueriedObject::Term(t));
            }
        } else if f.is_post_type_archive {
            let pt = self.get("post_type", json!(""));
            let pt = if crate::util::is_array(&pt) {
                arr(&pt).into_iter().next().unwrap_or(Value::Null)
            } else {
                pt
            };
            if let Some(o) = rf_models::post_types::get_post_type_object(ctx, &vs(&pt)) {
                obj = Some(QueriedObject::PostType(o.name.clone()));
            }
        } else if f.is_posts_page {
            let pfp = absint(&get_option(ctx, "page_for_posts"));
            if let Some(p) = rf_models::posts::get_post(ctx, pfp).ok().flatten() {
                obj_id = Some(p.id as i64);
                obj = Some(QueriedObject::Post(p));
            }
        } else if f.is_singular && self.data().post.is_some() {
            let p = self.data().post.clone().expect("checked");
            obj_id = Some(p.id as i64);
            obj = Some(QueriedObject::Post(p));
        } else if f.is_author {
            let author = value_intval(&self.get("author", json!("")));
            let author_name = self.get_str("author_name");
            if author != 0 {
                obj_id = Some(author);
            } else if !author_name.is_empty()
                && author_name != "0"
                && let Some(u) = rf_models::users::get_user_by(ctx, "slug", &author_name)
                    .ok()
                    .flatten()
            {
                obj_id = Some(u.id as i64);
            }
            if let Some(id) = obj_id.filter(|i| *i > 0).map(|i| i as u64)
                && let Some(u) = rf_models::users::get_userdata(ctx, id).ok().flatten()
            {
                obj = Some(QueriedObject::User(u));
            }
        }
        let mut d = self.data_mut();
        d.queried_object = Some(obj.clone());
        d.queried_object_id = obj_id;
        obj
    }

    /// `WP_Query::get_queried_object_id()`.
    pub fn get_queried_object_id(&self, ctx: &Ctx) -> i64 {
        self.get_queried_object(ctx);
        self.data().queried_object_id.unwrap_or(0)
    }

    /// Set `$query->queried_object` / `queried_object_id` explicitly.
    pub fn set_queried_object(&self, obj: Option<QueriedObject>, id: Option<i64>) {
        let mut d = self.data_mut();
        d.queried_object = Some(obj);
        d.queried_object_id = id;
    }

    /// `WP_Query::generate_postdata()`.
    pub fn generate_postdata(&self, ctx: &Ctx, post: &Post) -> PostData {
        let authordata = rf_models::users::get_userdata(ctx, post.post_author)
            .ok()
            .flatten();
        let (mut currentday, mut currentmonth) = (None, None);
        let pd = &post.post_date;
        if !pd.is_empty() && pd != "0000-00-00 00:00:00" {
            let m = crate::util::substr(pd, 5, Some(2));
            let day = crate::util::substr(pd, 8, Some(2));
            let year = crate::util::substr(pd, 2, Some(2));
            currentday = Some(format!("{day}.{m}.{year}"));
            currentmonth = Some(m);
        }
        let mut page = value_intval(&self.get("page", json!("")));
        if page == 0 {
            page = 1;
        }
        let main_qoid = crate::state::main_query(ctx).get_queried_object_id(ctx);
        let mut more = (main_qoid == post.id as i64
            && (self.is_page(ctx, &Value::Null) || self.is_single(ctx, &Value::Null)))
            || self.is_feed(ctx, &Value::Null);
        let mut content = post.post_content.clone();
        let pages: Vec<String> = if content.contains("<!--nextpage-->") {
            content = content.replace("\n<!--nextpage-->\n", "<!--nextpage-->");
            content = content.replace("\n<!--nextpage-->", "<!--nextpage-->");
            content = content.replace("<!--nextpage-->\n", "<!--nextpage-->");
            content = content.replace("<!-- wp:nextpage -->", "");
            content = content.replace("<!-- /wp:nextpage -->", "");
            if let Some(rest) = content.strip_prefix("<!--nextpage-->") {
                content = rest.to_string();
            }
            content
                .split("<!--nextpage-->")
                .map(str::to_string)
                .collect()
        } else {
            vec![post.post_content.clone()]
        };
        let pages: Vec<String> = if has_filter(ctx, "content_pagination") {
            arr(&apply_filters(
                ctx,
                "content_pagination",
                json!(pages),
                &[post.to_value()],
            ))
            .iter()
            .map(vs)
            .collect()
        } else {
            pages
        };
        let numpages = pages.len() as i64;
        let multipage = if numpages > 1 {
            if page > 1 {
                more = true;
            }
            true
        } else {
            false
        };
        PostData {
            id: post.id,
            authordata,
            currentday,
            currentmonth,
            page,
            pages,
            multipage,
            more,
            numpages,
        }
    }

    /// `WP_Query::setup_postdata( $post )`.
    pub fn setup_postdata(self: &Rc<Self>, ctx: &Ctx, post: &Post) -> bool {
        let e = self.generate_postdata(ctx, post);
        with_globals_mut(ctx, |g| {
            g.id = Some(e.id);
            g.authordata = e.authordata;
            g.currentday = e.currentday;
            g.currentmonth = e.currentmonth;
            g.page = Some(e.page);
            g.pages = e.pages;
            g.multipage = e.multipage;
            g.more = e.more;
            g.numpages = e.numpages;
        });
        if has_filter(ctx, "the_post") {
            let snap = self.to_value();
            let pv = post.to_value();
            let r = self.with_hook(ctx, || do_action_ref(ctx, "the_post", pv.clone(), &[snap]));
            if r != pv
                && let Some(p) = rf_models::posts::post_from_value(&r)
            {
                crate::state::set_global_post(ctx, Some(p));
            }
        } else {
            self.with_hook(ctx, || do_action(ctx, "the_post", &[]));
        }
        true
    }

    /// `WP_Query::reset_postdata()`.
    pub fn reset_postdata(self: &Rc<Self>, ctx: &Ctx) {
        if let Some(p) = self.post() {
            crate::state::set_global_post(ctx, Some(p.clone()));
            self.setup_postdata(ctx, &p);
        }
    }
}
