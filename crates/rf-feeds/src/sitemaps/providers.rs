//! `WP_Sitemaps_Provider` (sitemaps/class-wp-sitemaps-provider.php) and the core providers
//! `WP_Sitemaps_Posts`, `WP_Sitemaps_Taxonomies`, `WP_Sitemaps_Users`
//! (sitemaps/providers/*).

use indexmap::IndexMap;
use rf_core::hooks::apply_filters;
use rf_core::php::value_intval;
use rf_core::{Ctx, Map, Value, json};

/// A sitemap provider (`WP_Sitemaps_Provider`). `get_url_list` and `get_max_num_pages` are
/// abstract; the rest have WordPress' default implementations.
pub trait SitemapProvider: Send + Sync {
    /// `$this->name` (`posts`, `taxonomies`, `users` ...).
    fn name(&self) -> &str;
    /// `$this->object_type` (`post`, `term`, `user` ...).
    fn object_type(&self) -> &str;
    /// `get_url_list( $page_num, $object_subtype )`: the entries (`loc`, `lastmod` ...).
    fn get_url_list(&self, ctx: &Ctx, page_num: i64, object_subtype: &str) -> Vec<Value>;
    /// `get_max_num_pages( $object_subtype )`.
    fn get_max_num_pages(&self, ctx: &Ctx, object_subtype: &str) -> i64;
    /// `get_object_subtypes()`: subtype name → object (empty = no subtypes).
    fn get_object_subtypes(&self, _ctx: &Ctx) -> IndexMap<String, Value> {
        IndexMap::new()
    }
    /// `get_sitemap_type_data()`: `(name, pages)` per sitemap.
    fn get_sitemap_type_data(&self, ctx: &Ctx) -> Vec<(String, i64)> {
        let subtypes = self.get_object_subtypes(ctx);
        // No subtypes: one sitemap for the whole object type.
        if subtypes.is_empty() {
            return vec![(String::new(), self.get_max_num_pages(ctx, ""))];
        }
        subtypes
            .keys()
            .map(|name| (name.clone(), self.get_max_num_pages(ctx, name)))
            .collect()
    }
    /// `get_sitemap_entries()`: the index entries (`wp_sitemaps_index_entry` filter).
    fn get_sitemap_entries(&self, ctx: &Ctx) -> Vec<Value> {
        let mut sitemaps = Vec::new();
        for (name, pages) in self.get_sitemap_type_data(ctx) {
            for page in 1..=pages {
                let entry = json!({ "loc": self.get_sitemap_url(ctx, &name, page) });
                let entry = apply_filters(
                    ctx,
                    "wp_sitemaps_index_entry",
                    entry,
                    &[json!(self.object_type()), json!(name), json!(page)],
                );
                sitemaps.push(entry);
            }
        }
        sitemaps
    }
    /// `get_sitemap_url( $name, $page )`.
    fn get_sitemap_url(&self, ctx: &Ctx, name: &str, page: i64) -> String {
        sitemap_url(ctx, self.name(), name, page)
    }
}

/// `WP_Sitemaps_Provider::get_sitemap_url()` for provider `provider`.
pub fn sitemap_url(ctx: &Ctx, provider: &str, name: &str, page: i64) -> String {
    // array_filter(): empty parts are dropped.
    let mut params: Vec<(&str, String)> = Vec::new();
    for (k, v) in [
        ("sitemap", provider.to_string()),
        ("sitemap-subtype", name.to_string()),
        ("paged", page.to_string()),
    ] {
        if !v.is_empty() && v != "0" {
            params.push((k, v));
        }
    }
    let basename = if super::using_permalinks(ctx) {
        format!(
            "/wp-sitemap-{}.xml",
            params
                .iter()
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>()
                .join("-")
        )
    } else {
        let q: Vec<String> = params
            .iter()
            .map(|(k, v)| {
                format!(
                    "{}={}",
                    rf_core::util::urlencode(k),
                    rf_core::util::urlencode(v)
                )
            })
            .collect();
        format!("/?{}", q.join("&"))
    };
    rf_core::links::home_url(ctx, &basename)
}

/// The value of a `*_pre_*` short-circuit filter, `None` for `null`.
fn pre_filter(ctx: &Ctx, tag: &str, args: &[Value]) -> Option<Value> {
    let v = apply_filters(ctx, tag, Value::Null, args);
    (!v.is_null()).then_some(v)
}

/// A list value (`array`) as entries.
fn as_list(v: Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a,
        Value::Object(m) => m.into_values().collect(),
        _ => Vec::new(),
    }
}

fn filtered_map(ctx: &Ctx, tag: &str, map: Map<String, Value>) -> IndexMap<String, Value> {
    match apply_filters(ctx, tag, Value::Object(map), &[]) {
        Value::Object(m) => m.into_iter().collect(),
        Value::Array(a) => a
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => IndexMap::new(),
    }
}

/// `strtotime( $mysql_gmt )` (WordPress runs with the UTC default time zone).
fn strtotime_utc(s: &str) -> Option<i64> {
    rf_l10n::date::date_create_from_mysql(s, &rf_l10n::datetime::TimeZone::utc()).map(|d| d.ts)
}

/// `DATE_W3C`.
const DATE_W3C: &str = "Y-m-d\\TH:i:sP";

/// `wp_date( DATE_W3C, strtotime( $gmt ) )` (`false` when the date does not parse).
fn w3c_date(ctx: &Ctx, gmt: &str) -> Value {
    match strtotime_utc(gmt) {
        Some(ts) => json!(rf_l10n::date::wp_date(ctx, DATE_W3C, Some(ts), None)),
        None => Value::Bool(false),
    }
}

/// `WP_Sitemaps_Posts`.
pub struct PostsProvider;

impl PostsProvider {
    /// `get_posts_query_args( $post_type )`.
    pub fn get_posts_query_args(&self, ctx: &Ctx, post_type: &str) -> Value {
        let args = json!({
            "orderby": "ID",
            "order": "ASC",
            "post_type": post_type,
            "posts_per_page": super::wp_sitemaps_get_max_urls(ctx, self.object_type()),
            "post_status": ["publish"],
            "no_found_rows": true,
            "update_post_term_cache": false,
            "update_post_meta_cache": false,
            "ignore_sticky_posts": true,
        });
        apply_filters(
            ctx,
            "wp_sitemaps_posts_query_args",
            args,
            &[json!(post_type)],
        )
    }
}

impl SitemapProvider for PostsProvider {
    fn name(&self) -> &str {
        "posts"
    }
    fn object_type(&self) -> &str {
        "post"
    }

    fn get_object_subtypes(&self, ctx: &Ctx) -> IndexMap<String, Value> {
        let mut types = Map::new();
        for pt in
            rf_models::post_types::get_post_types_objects(ctx, &json!({"public": true}), "and")
        {
            if pt.name == "attachment"
                || !rf_models::post_types::is_post_type_viewable(ctx, &pt.name)
            {
                continue;
            }
            types.insert(pt.name.clone(), pt.to_value_ctx(ctx));
        }
        filtered_map(ctx, "wp_sitemaps_post_types", types)
    }

    fn get_url_list(&self, ctx: &Ctx, page_num: i64, object_subtype: &str) -> Vec<Value> {
        let post_type = object_subtype;
        if !self.get_object_subtypes(ctx).contains_key(post_type) {
            return Vec::new();
        }
        if let Some(v) = pre_filter(
            ctx,
            "wp_sitemaps_posts_pre_url_list",
            &[json!(post_type), json!(page_num)],
        ) {
            return as_list(v);
        }
        let mut args = self.get_posts_query_args(ctx, post_type);
        if let Value::Object(m) = &mut args {
            m.insert("paged".into(), json!(page_num));
        }
        let query = rf_query::WpQuery::new(ctx, &args);
        let mut url_list = Vec::new();
        // The home page is part of the pages sitemap when it shows the latest posts.
        if post_type == "page"
            && page_num == 1
            && rf_core::options::get_option_str(ctx, "show_on_front") == "posts"
        {
            let mut entry = Map::new();
            entry.insert("loc".into(), json!(rf_core::links::home_url(ctx, "/")));
            let latest = rf_query::WpQuery::new(
                ctx,
                &json!({
                    "post_type": "post",
                    "post_status": "publish",
                    "orderby": "date",
                    "order": "DESC",
                    "no_found_rows": true,
                    "update_post_meta_cache": false,
                    "update_post_term_cache": false,
                }),
            );
            let mut posts = latest.posts();
            if !posts.is_empty() {
                // wp_list_sort( $posts, 'post_modified_gmt', 'DESC' ) (stable).
                posts.sort_by(|a, b| b.post_modified_gmt.cmp(&a.post_modified_gmt));
                entry.insert("lastmod".into(), w3c_date(ctx, &posts[0].post_modified_gmt));
            }
            url_list.push(apply_filters(
                ctx,
                "wp_sitemaps_posts_show_on_front_entry",
                Value::Object(entry),
                &[],
            ));
        }
        for post in query.posts() {
            let entry = json!({
                "loc": rf_query::links::get_permalink(ctx, &post),
                "lastmod": w3c_date(ctx, &post.post_modified_gmt),
            });
            url_list.push(apply_filters(
                ctx,
                "wp_sitemaps_posts_entry",
                entry,
                &[post.to_value(), json!(post_type)],
            ));
        }
        url_list
    }

    fn get_max_num_pages(&self, ctx: &Ctx, object_subtype: &str) -> i64 {
        if object_subtype.is_empty() || object_subtype == "0" {
            return 0;
        }
        let post_type = object_subtype;
        if let Some(v) = pre_filter(
            ctx,
            "wp_sitemaps_posts_pre_max_num_pages",
            &[json!(post_type)],
        ) {
            return value_intval(&v);
        }
        let mut args = self.get_posts_query_args(ctx, post_type);
        if let Value::Object(m) = &mut args {
            m.insert("fields".into(), json!("ids"));
            m.insert("no_found_rows".into(), json!(false));
        }
        let query = rf_query::WpQuery::new(ctx, &args);
        let min = if post_type == "page"
            && rf_core::options::get_option_str(ctx, "show_on_front") == "posts"
        {
            1
        } else {
            0
        };
        query.max_num_pages().max(min)
    }
}

/// `WP_Sitemaps_Taxonomies`.
pub struct TaxonomiesProvider;

impl TaxonomiesProvider {
    /// `get_taxonomies_query_args( $taxonomy )`.
    pub fn get_taxonomies_query_args(&self, ctx: &Ctx, taxonomy: &str) -> Value {
        let args = json!({
            "taxonomy": taxonomy,
            "orderby": "term_order",
            "number": super::wp_sitemaps_get_max_urls(ctx, self.object_type()),
            "hide_empty": true,
            "hierarchical": false,
            "update_term_meta_cache": false,
        });
        apply_filters(
            ctx,
            "wp_sitemaps_taxonomies_query_args",
            args,
            &[json!(taxonomy)],
        )
    }
}

impl SitemapProvider for TaxonomiesProvider {
    fn name(&self) -> &str {
        "taxonomies"
    }
    fn object_type(&self) -> &str {
        "term"
    }

    fn get_object_subtypes(&self, ctx: &Ctx) -> IndexMap<String, Value> {
        let mut taxes = Map::new();
        for t in rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({"public": true}), "and")
        {
            if !rf_models::taxonomies::is_taxonomy_viewable(ctx, &t.name) {
                continue;
            }
            taxes.insert(t.name.clone(), rf_models::taxonomies::taxonomy_to_value(&t));
        }
        filtered_map(ctx, "wp_sitemaps_taxonomies", taxes)
    }

    fn get_url_list(&self, ctx: &Ctx, page_num: i64, object_subtype: &str) -> Vec<Value> {
        let taxonomy = object_subtype;
        if !self.get_object_subtypes(ctx).contains_key(taxonomy) {
            return Vec::new();
        }
        if let Some(v) = pre_filter(
            ctx,
            "wp_sitemaps_taxonomies_pre_url_list",
            &[json!(taxonomy), json!(page_num)],
        ) {
            return as_list(v);
        }
        let offset = (page_num - 1) * super::wp_sitemaps_get_max_urls(ctx, self.object_type());
        let mut args = self.get_taxonomies_query_args(ctx, taxonomy);
        if let Value::Object(m) = &mut args {
            m.insert("fields".into(), json!("all"));
            m.insert("offset".into(), json!(offset));
        }
        let mut q = rf_models::terms::query::TermQuery::new();
        let terms = match q.query(ctx, &args) {
            Ok(rf_models::terms::query::TermsResult::Terms(t)) => t,
            _ => Vec::new(),
        };
        let mut url_list = Vec::new();
        for term in terms {
            // get_term_link() of a queried term of a registered taxonomy is never a WP_Error.
            let entry = json!({ "loc": rf_query::links::get_term_link(ctx, &term) });
            let tv = rf_models::terms::term_to_value(&term);
            url_list.push(apply_filters(
                ctx,
                "wp_sitemaps_taxonomies_entry",
                entry,
                &[json!(term.term_id), json!(taxonomy), tv],
            ));
        }
        url_list
    }

    fn get_max_num_pages(&self, ctx: &Ctx, object_subtype: &str) -> i64 {
        if object_subtype.is_empty() || object_subtype == "0" {
            return 0;
        }
        let taxonomy = object_subtype;
        if let Some(v) = pre_filter(
            ctx,
            "wp_sitemaps_taxonomies_pre_max_num_pages",
            &[json!(taxonomy)],
        ) {
            return value_intval(&v);
        }
        let count = match rf_models::terms::wp_count_terms(
            ctx,
            &self.get_taxonomies_query_args(ctx, taxonomy),
        ) {
            Ok(Ok(n)) => n as i64,
            _ => 0,
        };
        let max = super::wp_sitemaps_get_max_urls(ctx, self.object_type());
        if max == 0 {
            return 0;
        }
        (count as f64 / max as f64).ceil() as i64
    }
}

/// `WP_Sitemaps_Users`.
pub struct UsersProvider;

impl UsersProvider {
    /// `get_users_query_args()`.
    pub fn get_users_query_args(&self, ctx: &Ctx) -> Value {
        let types: Vec<String> =
            rf_models::post_types::get_post_types(ctx, &json!({"public": true}), "and")
                .into_iter()
                .filter(|t| t != "attachment" && t != "page")
                .collect();
        let args = json!({
            "has_published_posts": types,
            "number": super::wp_sitemaps_get_max_urls(ctx, self.object_type()),
        });
        apply_filters(ctx, "wp_sitemaps_users_query_args", args, &[])
    }
}

impl SitemapProvider for UsersProvider {
    fn name(&self) -> &str {
        "users"
    }
    fn object_type(&self) -> &str {
        "user"
    }

    fn get_url_list(&self, ctx: &Ctx, page_num: i64, _object_subtype: &str) -> Vec<Value> {
        if let Some(v) = pre_filter(ctx, "wp_sitemaps_users_pre_url_list", &[json!(page_num)]) {
            return as_list(v);
        }
        let mut args = self.get_users_query_args(ctx);
        if let Value::Object(m) = &mut args {
            m.insert("paged".into(), json!(page_num));
        }
        let users = match rf_models::users::query::UserQuery::new(ctx, &args) {
            Ok(q) => q.get_results().users(),
            Err(e) => {
                tracing::warn!("WP_User_Query failed: {e}");
                Vec::new()
            }
        };
        let mut url_list = Vec::new();
        for user in users {
            let entry = json!({ "loc": rf_query::links::get_author_posts_url(ctx, user.id, "") });
            url_list.push(apply_filters(
                ctx,
                "wp_sitemaps_users_entry",
                entry,
                &[user.to_value_ctx(ctx)],
            ));
        }
        url_list
    }

    fn get_max_num_pages(&self, ctx: &Ctx, _object_subtype: &str) -> i64 {
        if let Some(v) = pre_filter(ctx, "wp_sitemaps_users_pre_max_num_pages", &[]) {
            return value_intval(&v);
        }
        let args = self.get_users_query_args(ctx);
        let total = rf_models::users::query::UserQuery::new(ctx, &args)
            .map(|q| q.get_total())
            .unwrap_or(0);
        let max = super::wp_sitemaps_get_max_urls(ctx, self.object_type());
        if max == 0 {
            return 0;
        }
        (total as f64 / max as f64).ceil() as i64
    }
}
