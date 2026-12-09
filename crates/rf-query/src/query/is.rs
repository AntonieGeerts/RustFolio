//! The `WP_Query::is_*()` methods. Arguments are PHP values: `Value::Null` / `""` /
//! empty arrays mean "no argument"; otherwise a scalar or a list (`(array) $arg`).

use super::{QueriedObject, WpQuery};
use crate::util::{arr, empty, is_array, vs};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{truthy, value_intval};
use rf_core::{Ctx, Value};

fn strs(v: &Value) -> Vec<String> {
    arr(v).iter().map(vs).collect()
}

/// `get_default_feed()`.
pub fn get_default_feed(ctx: &Ctx) -> String {
    let f = rf_core::hooks::apply_filters_str(ctx, "default_feed", "rss2", &[]);
    if f == "rss" { "rss2".into() } else { f }
}

impl WpQuery {
    pub fn is_archive(&self) -> bool {
        self.flags().is_archive
    }

    /// `is_post_type_archive( $post_types )`.
    pub fn is_post_type_archive(&self, ctx: &Ctx, post_types: &Value) -> bool {
        let f = self.flags();
        if empty(post_types) || !f.is_post_type_archive {
            return f.is_post_type_archive;
        }
        let pt = self.get("post_type", Value::String(String::new()));
        let pt = if is_array(&pt) {
            arr(&pt).into_iter().next().unwrap_or(Value::Null)
        } else {
            pt
        };
        match rf_models::post_types::get_post_type_object(ctx, &vs(&pt)) {
            Some(o) => strs(post_types).contains(&o.name),
            None => false,
        }
    }

    fn post_matches(&self, ctx: &Ctx, list: &[String], with_paths: bool) -> bool {
        let Some(QueriedObject::Post(p)) = self.get_queried_object(ctx) else {
            return false;
        };
        if list.contains(&p.id.to_string())
            || list.contains(&p.post_title)
            || list.contains(&p.post_name)
        {
            return true;
        }
        if with_paths {
            for path in list {
                if path.find('/').is_none_or(|i| i == 0) {
                    continue;
                }
                if let Ok(Some(o)) =
                    rf_models::posts::query::get_page_by_path(ctx, path, &[p.post_type.as_str()])
                    && o.id == p.id
                {
                    return true;
                }
            }
        }
        false
    }

    /// `is_attachment( $attachment )`.
    pub fn is_attachment(&self, ctx: &Ctx, attachment: &Value) -> bool {
        if !self.flags().is_attachment {
            return false;
        }
        if empty(attachment) {
            return true;
        }
        self.post_matches(ctx, &strs(attachment), false)
    }

    /// `is_author( $author )`.
    pub fn is_author(&self, ctx: &Ctx, author: &Value) -> bool {
        if !self.flags().is_author {
            return false;
        }
        if empty(author) {
            return true;
        }
        let Some(QueriedObject::User(u)) = self.get_queried_object(ctx) else {
            return false;
        };
        let list = strs(author);
        if list.contains(&u.id.to_string()) {
            return true;
        }
        let nickname = vs(&rf_models::users::get_user_meta(
            ctx, u.id, "nickname", true,
        ));
        list.contains(&nickname) || list.contains(&u.user_nicename)
    }

    fn term_matches(&self, ctx: &Ctx, v: &Value) -> bool {
        let Some(QueriedObject::Term(t)) = self.get_queried_object(ctx) else {
            return false;
        };
        let list = strs(v);
        list.contains(&t.term_id.to_string()) || list.contains(&t.name) || list.contains(&t.slug)
    }

    /// `is_category( $category )`.
    pub fn is_category(&self, ctx: &Ctx, category: &Value) -> bool {
        if !self.flags().is_category {
            return false;
        }
        empty(category) || self.term_matches(ctx, category)
    }

    /// `is_tag( $tag )`.
    pub fn is_tag(&self, ctx: &Ctx, tag: &Value) -> bool {
        if !self.flags().is_tag {
            return false;
        }
        empty(tag) || self.term_matches(ctx, tag)
    }

    /// `is_tax( $taxonomy, $term )`.
    pub fn is_tax(&self, ctx: &Ctx, taxonomy: &Value, term: &Value) -> bool {
        if !self.flags().is_tax {
            return false;
        }
        if empty(taxonomy) {
            return true;
        }
        let qo = self.get_queried_object(ctx);
        let registered = rf_models::taxonomies::wp_taxonomies(ctx);
        let tax_array: Vec<String> = strs(taxonomy)
            .into_iter()
            .filter(|t| registered.contains_key(t))
            .collect();
        let Some(QueriedObject::Term(t)) = qo else {
            return false;
        };
        if tax_array.is_empty() || !tax_array.contains(&t.taxonomy) {
            return false;
        }
        if empty(term) {
            return true;
        }
        let terms = strs(term);
        [t.term_id.to_string(), t.name.clone(), t.slug.clone()]
            .iter()
            .any(|x| terms.contains(x))
    }

    pub fn is_comments_popup(&self) -> bool {
        false
    }
    pub fn is_date(&self) -> bool {
        self.flags().is_date
    }
    pub fn is_day(&self) -> bool {
        self.flags().is_day
    }

    /// `is_feed( $feeds )`.
    pub fn is_feed(&self, ctx: &Ctx, feeds: &Value) -> bool {
        let f = self.flags();
        if empty(feeds) || !f.is_feed {
            return f.is_feed;
        }
        let mut qv = self.get_str("feed");
        if qv == "feed" {
            qv = get_default_feed(ctx);
        }
        strs(feeds).contains(&qv)
    }

    pub fn is_comment_feed(&self) -> bool {
        self.flags().is_comment_feed
    }

    /// `is_front_page()`.
    pub fn is_front_page(&self, ctx: &Ctx) -> bool {
        let sof = get_option_str(ctx, "show_on_front");
        if sof == "posts" && self.is_home() {
            return true;
        }
        let pof = get_option(ctx, "page_on_front");
        sof == "page" && truthy(&pof) && self.is_page(ctx, &pof)
    }

    pub fn is_home(&self) -> bool {
        self.flags().is_home
    }

    /// `is_privacy_policy()`.
    pub fn is_privacy_policy(&self, ctx: &Ctx) -> bool {
        let p = get_option(ctx, "wp_page_for_privacy_policy");
        truthy(&p) && self.is_page(ctx, &p)
    }

    pub fn is_month(&self) -> bool {
        self.flags().is_month
    }

    /// `is_page( $page )`.
    pub fn is_page(&self, ctx: &Ctx, page: &Value) -> bool {
        if !self.flags().is_page {
            return false;
        }
        if empty(page) {
            return true;
        }
        let Some(QueriedObject::Post(p)) = self.get_queried_object(ctx) else {
            return false;
        };
        let list = strs(page);
        if list.contains(&p.id.to_string())
            || list.contains(&p.post_title)
            || list.contains(&p.post_name)
        {
            return true;
        }
        for path in &list {
            if path.find('/').is_none_or(|i| i == 0) {
                continue;
            }
            if let Ok(Some(o)) = rf_models::posts::query::get_page_by_path(ctx, path, &["page"])
                && o.id == p.id
            {
                return true;
            }
        }
        false
    }

    pub fn is_paged(&self) -> bool {
        self.flags().is_paged
    }
    pub fn is_preview(&self) -> bool {
        self.flags().is_preview
    }
    pub fn is_robots(&self) -> bool {
        self.flags().is_robots
    }
    pub fn is_favicon(&self) -> bool {
        self.flags().is_favicon
    }
    pub fn is_sitemap(&self) -> bool {
        self.flags().is_sitemap
    }
    pub fn is_search(&self) -> bool {
        self.flags().is_search
    }

    /// `is_single( $post )`.
    pub fn is_single(&self, ctx: &Ctx, post: &Value) -> bool {
        if !self.flags().is_single {
            return false;
        }
        if empty(post) {
            return true;
        }
        self.post_matches(ctx, &strs(post), true)
    }

    /// `is_singular( $post_types )`.
    pub fn is_singular(&self, ctx: &Ctx, post_types: &Value) -> bool {
        let f = self.flags();
        if empty(post_types) || !f.is_singular {
            return f.is_singular;
        }
        let Some(QueriedObject::Post(p)) = self.get_queried_object(ctx) else {
            return false;
        };
        strs(post_types).contains(&p.post_type)
    }

    pub fn is_time(&self) -> bool {
        self.flags().is_time
    }
    pub fn is_trackback(&self) -> bool {
        self.flags().is_trackback
    }
    pub fn is_year(&self) -> bool {
        self.flags().is_year
    }
    pub fn is_404(&self) -> bool {
        self.flags().is_404
    }
    pub fn is_embed(&self) -> bool {
        self.data().is_embed
    }
    pub fn is_posts_page(&self) -> bool {
        self.flags().is_posts_page
    }
    /// Numeric helper: `is_page( (int) $id )`.
    pub fn is_page_id(&self, ctx: &Ctx, id: i64) -> bool {
        self.is_page(ctx, &Value::from(value_intval(&Value::from(id))))
    }
}
