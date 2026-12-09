//! `WP_Query::get_posts()` and `set_found_posts()`, plus the `get_posts()` function.

use super::{WpQuery, md5_serialize, not_empty_str};
use crate::util::{
    arr, empty, empty_key, entries, get, get_i, get_s, is_array, isset, php_sort, q, to_map, vs,
    wp_parse_id_list,
};
use indexmap::IndexMap;
use rf_core::db::DbRow;
use rf_core::hooks::{apply_filters, do_action, has_filter};
use rf_core::options::{get_option, get_option_str};
use rf_core::php::{absint, intval, is_numeric, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};
use rf_models::Post;
use rf_models::users::date_query::DateQuery;
use rf_models::users::meta_query::MetaQuery;
use rf_models::users::util::{wp_cache_get_salted, wp_cache_set_salted};
use std::rc::Rc;

/// What `WP_Query::get_posts()` returns, depending on `fields`.
#[derive(Debug, Clone, PartialEq)]
pub enum PostsResult {
    /// `fields` = `all` (or anything else): post objects.
    Posts(Vec<Post>),
    /// `fields` = `ids`.
    Ids(Vec<u64>),
    /// `fields` = `id=>parent`: `ID => post_parent`.
    IdParent(IndexMap<u64, u64>),
}

impl PostsResult {
    /// The post IDs, in order.
    pub fn ids(&self) -> Vec<u64> {
        match self {
            PostsResult::Posts(p) => p.iter().map(|p| p.id).collect(),
            PostsResult::Ids(i) => i.clone(),
            PostsResult::IdParent(m) => m.keys().copied().collect(),
        }
    }
    /// The posts (empty for the id-only variants).
    pub fn into_posts(self) -> Vec<Post> {
        match self {
            PostsResult::Posts(p) => p,
            _ => Vec::new(),
        }
    }
}

fn id_post(id: u64, parent: u64) -> Post {
    Post {
        id,
        post_parent: parent,
        ..Post::default()
    }
}

fn posts_from_value(ctx: &Ctx, v: &Value) -> Vec<Post> {
    arr(v)
        .iter()
        .filter_map(|p| match p {
            Value::Object(_) => rf_models::posts::post_from_value(p),
            other => rf_models::posts::get_post(ctx, absint(other))
                .ok()
                .flatten(),
        })
        .collect()
}

fn posts_to_value(posts: &[Post]) -> Value {
    Value::Array(posts.iter().map(Post::to_value).collect())
}

/// `update_post_caches( $posts, $post_type, $update_term_cache, $update_meta_cache )`.
pub fn update_post_caches(
    ctx: &Ctx,
    posts: &[Post],
    update_term_cache: bool,
    update_meta_cache: bool,
) -> RfResult<()> {
    if posts.is_empty() {
        return Ok(());
    }
    rf_models::posts::update_post_cache(ctx, posts);
    let ids: Vec<u64> = posts.iter().map(|p| p.id).collect();
    if update_term_cache {
        let mut types: Vec<String> = Vec::new();
        for p in posts {
            if !types.contains(&p.post_type) {
                types.push(p.post_type.clone());
            }
        }
        for t in types {
            let tids: Vec<u64> = posts
                .iter()
                .filter(|p| p.post_type == t)
                .map(|p| p.id)
                .collect();
            rf_models::terms::update_object_term_cache(ctx, &tids, &t)?;
        }
    }
    if update_meta_cache {
        rf_models::meta::update_meta_cache(ctx, "post", &ids)?;
    }
    Ok(())
}

/// `_prime_post_caches( $ids, $update_term_cache, $update_meta_cache )`.
pub fn prime_post_caches(
    ctx: &Ctx,
    ids: &[u64],
    update_term_cache: bool,
    update_meta_cache: bool,
) -> RfResult<()> {
    rf_models::posts::_prime_post_caches(ctx, ids, update_meta_cache)?;
    if update_term_cache {
        let mut posts = Vec::new();
        for id in ids {
            if let Some(p) = rf_models::posts::get_post(ctx, *id)? {
                posts.push(p);
            }
        }
        update_post_caches(ctx, &posts, true, false)?;
    }
    Ok(())
}

/// `update_post_author_caches( $posts )`.
pub fn update_post_author_caches(ctx: &Ctx, posts: &[Post]) {
    let mut ids: Vec<u64> = Vec::new();
    for p in posts {
        if p.post_author > 0 && !ids.contains(&p.post_author) {
            ids.push(p.post_author);
        }
    }
    if !ids.is_empty()
        && let Err(e) = rf_models::users::cache_users(ctx, &ids)
    {
        tracing::warn!("cache_users failed: {e}");
    }
}

/// `get_taxonomies_for_attachments()`.
pub fn get_taxonomies_for_attachments(ctx: &Ctx) -> Vec<String> {
    let mut out = Vec::new();
    for t in rf_models::taxonomies::get_taxonomies_objects(ctx, &json!({}), "and") {
        if t.object_type
            .iter()
            .any(|o| o == "attachment" || o.starts_with("attachment:"))
        {
            out.push(t.name.clone());
        }
    }
    out
}

/// `get_posts( $args )` — runs a full [`WpQuery`] (with `suppress_filters` defaulting to
/// true, `ignore_sticky_posts` and `no_found_rows`), like WordPress.
pub fn get_posts(ctx: &Ctx, args: &Value) -> Vec<Post> {
    let parsed = rf_models::posts::query::get_posts_args(args);
    let q = WpQuery::empty();
    match q.query(ctx, &parsed) {
        Ok(PostsResult::Posts(p)) => p,
        Ok(PostsResult::Ids(ids)) => ids.into_iter().map(|id| id_post(id, 0)).collect(),
        Ok(PostsResult::IdParent(m)) => m.into_iter().map(|(id, p)| id_post(id, p)).collect(),
        Err(e) => {
            tracing::error!("get_posts failed: {e}");
            Vec::new()
        }
    }
}

const PIECES: [&str; 7] = [
    "where", "groupby", "join", "orderby", "distinct", "fields", "limits",
];

struct Clauses {
    where_: String,
    groupby: String,
    join: String,
    orderby: String,
    distinct: String,
    fields: String,
    limits: String,
}

impl Clauses {
    fn to_value(&self) -> Value {
        let mut m = Map::new();
        for (k, v) in PIECES.iter().zip([
            &self.where_,
            &self.groupby,
            &self.join,
            &self.orderby,
            &self.distinct,
            &self.fields,
            &self.limits,
        ]) {
            m.insert((*k).into(), json!(v));
        }
        Value::Object(m)
    }
    fn assign_from_value(&mut self, v: &Value) {
        let m = to_map(v);
        let g = |k: &str| m.get(k).map(vs).unwrap_or_default();
        self.where_ = g("where");
        self.groupby = g("groupby");
        self.join = g("join");
        self.orderby = g("orderby");
        self.distinct = g("distinct");
        self.fields = g("fields");
        self.limits = g("limits");
    }
}

fn sql_request(found_rows: &str, distinct: &str, fields: &str, posts: &str, c: &Clauses) -> String {
    format!(
        "SELECT {found_rows} {distinct} {fields}\n\t\t\t\t\t FROM {posts} {}\n\t\t\t\t\t WHERE 1=1 {}\n\t\t\t\t\t {}\n\t\t\t\t\t {}\n\t\t\t\t\t {}",
        c.join, c.where_, c.groupby, c.orderby, c.limits
    )
}

impl WpQuery {
    fn sync_out(&self, qv: &Map<String, Value>) {
        self.data_mut().query_vars = qv.clone();
    }
    fn sync_in(&self, qv: &mut Map<String, Value>) {
        *qv = self.data().query_vars.clone();
    }

    /// A string filter with `&$this`, keeping the local query vars in sync.
    fn qfilter(
        self: &Rc<Self>,
        ctx: &Ctx,
        qv: &mut Map<String, Value>,
        tag: &str,
        v: String,
    ) -> String {
        if !has_filter(ctx, tag) {
            return v;
        }
        self.sync_out(qv);
        let r = self.filter_this_str(ctx, tag, v);
        self.sync_in(qv);
        r
    }

    /// `WP_Query::generate_cache_key()`.
    fn generate_cache_key(&self, ctx: &Ctx, qv: &Map<String, Value>, sql: &str) -> String {
        let mut args = qv.clone();
        for k in [
            "cache_results",
            "fields",
            "lazy_load_term_meta",
            "update_post_meta_cache",
            "update_post_term_cache",
            "update_menu_item_cache",
            "suppress_filters",
        ] {
            args.shift_remove(k);
        }
        let f = self.flags();
        let pt = get(&args, "post_type");
        let mut pts: Vec<Value> = if empty(&pt) {
            vec![json!(if f.is_attachment {
                "attachment"
            } else if f.is_page {
                "page"
            } else {
                "post"
            })]
        } else if vs(&pt) == "any" && !is_array(&pt) {
            rf_models::post_types::get_post_types(
                ctx,
                &json!({"exclude_from_search": false}),
                "and",
            )
            .into_iter()
            .map(Value::String)
            .collect()
        } else {
            arr(&pt)
        };
        php_sort(&mut pts);
        args.insert("post_type".into(), Value::Array(pts));
        if !args.contains_key("orderby") {
            args.insert("orderby".into(), json!("date"));
        }
        args.sort_keys();
        let key = rf_core::util::md5_hex(
            format!("{}{}", rf_core::php::serialize(&Value::Object(args)), sql).as_bytes(),
        );
        let k = format!("wp_query:{key}");
        self.data_mut().query_cache_key = k.clone();
        k
    }

    /// `WP_Query::set_found_posts()`. `found` is the `FOUND_ROWS()` value read on the
    /// connection that ran the main request.
    fn set_found_posts(
        self: &Rc<Self>,
        ctx: &Ctx,
        qv: &mut Map<String, Value>,
        limits: &str,
        found: Option<u64>,
        count: usize,
    ) -> RfResult<()> {
        if truthy(&get(qv, "no_found_rows")) || count == 0 {
            return Ok(());
        }
        let mut found_posts: i64;
        if !limits.is_empty() {
            let fq = self.qfilter(ctx, qv, "found_posts_query", "SELECT FOUND_ROWS()".into());
            if fq == "SELECT FOUND_ROWS()" {
                found_posts = found.map(|f| f as i64).unwrap_or(count as i64);
            } else {
                found_posts = ctx.db().get_var(&fq, ())?.map(|s| intval(&s)).unwrap_or(0);
            }
        } else {
            found_posts = count as i64;
        }
        self.data_mut().found_posts = found_posts;
        if has_filter(ctx, "found_posts") {
            self.sync_out(qv);
            found_posts = value_intval(&self.filter_this(ctx, "found_posts", json!(found_posts)));
            self.sync_in(qv);
        }
        let mut d = self.data_mut();
        d.found_posts = found_posts;
        if !limits.is_empty() {
            let ppp = get_i(qv, "posts_per_page");
            d.max_num_pages = if ppp != 0 {
                (found_posts as f64 / ppp as f64).ceil() as i64
            } else {
                0
            };
        }
        Ok(())
    }

    /// Run a SELECT, reading `FOUND_ROWS()` on the same connection when needed.
    fn select(ctx: &Ctx, sql: &str, want_found: bool) -> RfResult<(Vec<DbRow>, Option<u64>)> {
        if want_found {
            let (rows, f) = ctx.db().get_results_with_found_rows(sql, ())?;
            Ok((rows, Some(f)))
        } else {
            Ok((ctx.db().get_results(sql, ())?, None))
        }
    }

    /// `WP_Query::get_posts()`.
    pub fn get_posts(self: &Rc<Self>, ctx: &Ctx) -> RfResult<PostsResult> {
        let db = ctx.db();
        let posts_t = db.posts();
        self.parse_query(ctx, &Value::Null);
        self.action_this(ctx, "pre_get_posts");
        let mut qv = Self::fill_query_vars(self.query_vars());

        let allow = rf_core::hooks::apply_filters_bool(
            ctx,
            "wp_allow_query_attachment_by_filename",
            false,
            &[],
        );
        rf_core::hooks::remove_all_filters(ctx, "wp_allow_query_attachment_by_filename", None);
        let mut mq = MetaQuery::default();
        mq.parse_query_vars(&Value::Object(qv.clone()));
        {
            let mut d = self.data_mut();
            d.allow_query_attachment_by_filename = allow;
            d.meta_query = Some(mq);
            let hash = md5_serialize(&qv);
            if d.query_vars_hash.as_deref() != Some(hash.as_str()) {
                d.query_vars_changed = true;
                d.query_vars_hash = Some(hash);
            }
        }

        let distinct = String::new();
        let mut whichauthor = String::new();
        let mut whichmimetype = String::new();
        let mut where_ = String::new();
        let mut limits = String::new();
        let mut join = String::new();
        let mut search = String::new();
        let mut groupby = String::new();
        let mut post_status_join = false;
        let mut page: u64 = 1;

        if isset(&qv, "caller_get_posts") && !isset(&qv, "ignore_sticky_posts") {
            let v = get(&qv, "caller_get_posts");
            qv.insert("ignore_sticky_posts".into(), v);
        }
        for (k, d) in [
            ("ignore_sticky_posts", false),
            ("suppress_filters", false),
            ("cache_results", true),
            ("update_post_term_cache", true),
            ("update_menu_item_cache", false),
        ] {
            if !isset(&qv, k) {
                qv.insert(k.into(), json!(d));
            }
        }
        if !isset(&qv, "lazy_load_term_meta") {
            let v = get(&qv, "update_post_term_cache");
            qv.insert("lazy_load_term_meta".into(), v);
        } else if truthy(&get(&qv, "lazy_load_term_meta")) {
            qv.insert("update_post_term_cache".into(), json!(true));
        }
        if !isset(&qv, "update_post_meta_cache") {
            qv.insert("update_post_meta_cache".into(), json!(true));
        }
        if !isset(&qv, "post_type") {
            qv.insert(
                "post_type".into(),
                json!(if self.flags().is_search { "any" } else { "" }),
            );
        }
        let mut post_type = get(&qv, "post_type");
        if empty_key(&qv, "posts_per_page") {
            qv.insert("posts_per_page".into(), get_option(ctx, "posts_per_page"));
        }
        if isset(&qv, "showposts") && truthy(&get(&qv, "showposts")) {
            let n = get_i(&qv, "showposts");
            qv.insert("showposts".into(), json!(n));
            qv.insert("posts_per_page".into(), json!(n));
        }
        let f = self.flags();
        if isset(&qv, "posts_per_archive_page")
            && crate::util::to_f64(&get(&qv, "posts_per_archive_page")) != 0.0
            && (f.is_archive || f.is_search)
        {
            let v = get(&qv, "posts_per_archive_page");
            qv.insert("posts_per_page".into(), v);
        }
        if !isset(&qv, "nopaging") {
            let ppp = get(&qv, "posts_per_page");
            qv.insert("nopaging".into(), json!(crate::util::to_f64(&ppp) == -1.0));
        }
        if f.is_feed {
            if !empty_key(&qv, "posts_per_rss") {
                let v = get(&qv, "posts_per_rss");
                qv.insert("posts_per_page".into(), v);
            } else {
                qv.insert("posts_per_page".into(), get_option(ctx, "posts_per_rss"));
            }
            qv.insert("nopaging".into(), json!(false));
        }
        let mut ppp = get_i(&qv, "posts_per_page");
        if ppp < -1 {
            ppp = ppp.abs();
        } else if ppp == 0 {
            ppp = 1;
        }
        qv.insert("posts_per_page".into(), json!(ppp));
        if !isset(&qv, "comments_per_page")
            || crate::util::to_f64(&get(&qv, "comments_per_page")) == 0.0
        {
            qv.insert(
                "comments_per_page".into(),
                get_option(ctx, "comments_per_page"),
            );
        }
        {
            let query_empty = self.data().query.as_ref().is_none_or(|m| m.is_empty());
            if f.is_home
                && (query_empty || get_s(&qv, "preview") == "true")
                && get_option_str(ctx, "show_on_front") == "page"
                && truthy(&get_option(ctx, "page_on_front"))
            {
                let mut d = self.data_mut();
                d.flags.is_page = true;
                d.flags.is_home = false;
                qv.insert("page_id".into(), get_option(ctx, "page_on_front"));
            }
        }
        if isset(&qv, "page") {
            let p = get(&qv, "page");
            let n = if crate::util::is_scalar(&p) {
                absint(&json!(vs(&p).trim_matches('/')))
            } else {
                0
            };
            qv.insert("page".into(), json!(n));
        }
        let nfr = isset(&qv, "no_found_rows") && truthy(&get(&qv, "no_found_rows"));
        qv.insert("no_found_rows".into(), json!(nfr));

        let fields_qv = get(&qv, "fields");
        let mut fields = match fields_qv {
            Value::String(ref s) if s == "ids" => format!("{posts_t}.ID"),
            Value::String(ref s) if s == "id=>parent" => {
                format!("{posts_t}.ID, {posts_t}.post_parent")
            }
            ref v if !crate::query::loose_ne_empty(v) => {
                qv.insert("fields".into(), json!("all"));
                format!("{posts_t}.*")
            }
            _ => format!("{posts_t}.*"),
        };

        if not_empty_str(&get(&qv, "menu_order")) {
            where_.push_str(&format!(
                " AND {posts_t}.menu_order = {}",
                get_i(&qv, "menu_order")
            ));
        }
        let m = get_s(&qv, "m");
        if truthy(&json!(m)) {
            let part = |s: usize, l: usize| intval(&crate::util::substr(&m, s, Some(l)));
            where_.push_str(&format!(" AND YEAR({posts_t}.post_date)={}", part(0, 4)));
            if m.len() > 5 {
                where_.push_str(&format!(
                    " AND MONTH({posts_t}.post_date)={:02}",
                    part(4, 2)
                ));
            }
            if m.len() > 7 {
                where_.push_str(&format!(
                    " AND DAYOFMONTH({posts_t}.post_date)={:02}",
                    part(6, 2)
                ));
            }
            if m.len() > 9 {
                where_.push_str(&format!(" AND HOUR({posts_t}.post_date)={:02}", part(8, 2)));
            }
            if m.len() > 11 {
                where_.push_str(&format!(
                    " AND MINUTE({posts_t}.post_date)={:02}",
                    part(10, 2)
                ));
            }
            if m.len() > 13 {
                where_.push_str(&format!(
                    " AND SECOND({posts_t}.post_date)={:02}",
                    part(12, 2)
                ));
            }
        }
        let mut dp = Map::new();
        for k in ["hour", "minute", "second"] {
            if not_empty_str(&get(&qv, k)) {
                dp.insert(k.into(), get(&qv, k));
            }
        }
        for (k, dk) in [
            ("year", "year"),
            ("monthnum", "monthnum"),
            ("w", "week"),
            ("day", "day"),
        ] {
            if truthy(&get(&qv, k)) {
                dp.insert(dk.into(), get(&qv, k));
            }
        }
        if !dp.is_empty() {
            let dq = DateQuery::new(ctx, &json!([Value::Object(dp)]), "post_date");
            where_.push_str(&dq.get_sql(ctx));
        }
        if !empty_key(&qv, "date_query") {
            let dq = DateQuery::new(ctx, &get(&qv, "date_query"), "post_date");
            where_.push_str(&dq.get_sql(ctx));
            self.data_mut().date_query = Some(dq);
        }

        if !empty_key(&qv, "post_type") && !(get(&qv, "post_type") == json!("any")) {
            for pt in arr(&get(&qv, "post_type")) {
                let Some(obj) = rf_models::post_types::get_post_type_object(ctx, &vs(&pt)) else {
                    continue;
                };
                if !truthy(&obj.query_var) || empty_key(&qv, &vs(&obj.query_var)) {
                    continue;
                }
                let val = get(&qv, &vs(&obj.query_var));
                if !obj.hierarchical {
                    qv.insert("name".into(), val);
                } else {
                    qv.insert("pagename".into(), val);
                    qv.insert("name".into(), json!(""));
                }
                break;
            }
        }

        if not_empty_str(&get(&qv, "title")) {
            where_.push_str(&format!(
                " AND {posts_t}.post_title = {}",
                q(&rf_formatting::phpfn::stripslashes(&get_s(&qv, "title")))
            ));
        }
        if not_empty_str(&get(&qv, "name")) {
            let n = rf_formatting::sanitize::sanitize_title_for_query(ctx, &get_s(&qv, "name"));
            qv.insert("name".into(), json!(n));
            where_.push_str(&format!(" AND {posts_t}.post_name = '{n}'"));
        } else if not_empty_str(&get(&qv, "pagename")) {
            let pagename = get_s(&qv, "pagename");
            let reqpage: u64 = if let Some(id) = self.data().queried_object_id {
                id.max(0) as u64
            } else {
                let mut found: Option<Post> = None;
                if get(&qv, "post_type") != json!("page") {
                    for pt in arr(&get(&qv, "post_type")) {
                        let pt = vs(&pt);
                        let Some(obj) = rf_models::post_types::get_post_type_object(ctx, &pt)
                        else {
                            continue;
                        };
                        if !obj.hierarchical {
                            continue;
                        }
                        found = rf_models::posts::query::get_page_by_path(
                            ctx,
                            &pagename,
                            &[pt.as_str()],
                        )?;
                        if found.is_some() {
                            break;
                        }
                    }
                } else {
                    found = rf_models::posts::query::get_page_by_path(ctx, &pagename, &["page"])?;
                }
                found.map(|p| p.id).unwrap_or(0)
            };
            let page_for_posts = get_option(ctx, "page_for_posts");
            if get_option_str(ctx, "show_on_front") != "page"
                || !truthy(&page_for_posts)
                || reqpage as i64 != value_intval(&page_for_posts)
            {
                let pn = rf_formatting::sanitize::sanitize_title_for_query(
                    ctx,
                    &rf_formatting::url::wp_basename(&pagename, ""),
                );
                qv.insert("pagename".into(), json!(pn));
                qv.insert("name".into(), json!(pn));
                where_.push_str(&format!(" AND ({posts_t}.ID = '{reqpage}')"));
                if let Some(obj) = rf_models::posts::get_post(ctx, reqpage)?
                    && obj.post_type == "attachment"
                {
                    let mut d = self.data_mut();
                    d.flags.is_attachment = true;
                    d.flags.is_page = true;
                    post_type = json!("attachment");
                    qv.insert("post_type".into(), json!("attachment"));
                    qv.insert("attachment_id".into(), json!(reqpage));
                }
            }
        } else if not_empty_str(&get(&qv, "attachment")) {
            let a = rf_formatting::sanitize::sanitize_title_for_query(
                ctx,
                &rf_formatting::url::wp_basename(&get_s(&qv, "attachment"), ""),
            );
            qv.insert("attachment".into(), json!(a));
            qv.insert("name".into(), json!(a));
            where_.push_str(&format!(" AND {posts_t}.post_name = '{a}'"));
        } else if is_array(&get(&qv, "post_name__in")) && !empty_key(&qv, "post_name__in") {
            let names: Vec<Value> = arr(&get(&qv, "post_name__in"))
                .iter()
                .map(|v| {
                    json!(rf_formatting::sanitize::sanitize_title_for_query(
                        ctx,
                        &vs(v)
                    ))
                })
                .collect();
            qv.insert("post_name__in".into(), Value::Array(names.clone()));
            let mut w = crate::util::array_unique(names);
            php_sort(&mut w);
            let list = w.iter().map(vs).collect::<Vec<_>>().join("','");
            where_.push_str(&format!(" AND {posts_t}.post_name IN ('{list}')"));
        }

        if truthy(&get(&qv, "attachment_id")) {
            qv.insert("p".into(), json!(absint(&get(&qv, "attachment_id"))));
        }
        let id_list = |v: &Value| -> String {
            let mut ids: Vec<u64> = Vec::new();
            for x in arr(v) {
                let n = absint(&x);
                if !ids.contains(&n) {
                    ids.push(n);
                }
            }
            ids.sort();
            ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
        };
        let sorted_list = |v: &Value| -> (Vec<Value>, String) {
            let mut l = arr(v);
            php_sort(&mut l);
            let s = l
                .iter()
                .map(|x| absint(x).to_string())
                .collect::<Vec<_>>()
                .join(",");
            (l, s)
        };
        if truthy(&get(&qv, "p")) {
            where_.push_str(&format!(" AND {posts_t}.ID = {}", get_i(&qv, "p")));
        } else if truthy(&get(&qv, "post__in")) {
            where_.push_str(&format!(
                " AND {posts_t}.ID IN ({})",
                id_list(&get(&qv, "post__in"))
            ));
        } else if truthy(&get(&qv, "post__not_in")) {
            let (l, s) = sorted_list(&get(&qv, "post__not_in"));
            qv.insert("post__not_in".into(), Value::Array(l));
            where_.push_str(&format!(" AND {posts_t}.ID NOT IN ({s})"));
        }
        let pp = get(&qv, "post_parent");
        if matches!(pp, Value::Number(_)) || matches!(pp, Value::String(ref s) if is_numeric(s)) {
            where_.push_str(&format!(
                " AND {posts_t}.post_parent = {} ",
                value_intval(&pp)
            ));
        } else if truthy(&get(&qv, "post_parent__in")) {
            where_.push_str(&format!(
                " AND {posts_t}.post_parent IN ({})",
                id_list(&get(&qv, "post_parent__in"))
            ));
        } else if truthy(&get(&qv, "post_parent__not_in")) {
            let (l, s) = sorted_list(&get(&qv, "post_parent__not_in"));
            qv.insert("post_parent__not_in".into(), Value::Array(l));
            where_.push_str(&format!(" AND {posts_t}.post_parent NOT IN ({s})"));
        }
        if truthy(&get(&qv, "page_id")) {
            let page_id = get(&qv, "page_id");
            if get_option_str(ctx, "show_on_front") != "page"
                || value_intval(&get_option(ctx, "page_for_posts")) != value_intval(&page_id)
            {
                qv.insert("p".into(), page_id.clone());
                // Note: replaces the WHERE clause built so far, exactly like WordPress.
                where_ = format!(" AND {posts_t}.ID = {}", value_intval(&page_id));
            }
        }

        if !get_s(&qv, "s").is_empty() {
            self.sync_out(&qv);
            search = self.parse_search(ctx, &mut qv);
        }
        let suppress = truthy(&get(&qv, "suppress_filters"));
        if !suppress {
            search = self.qfilter(ctx, &mut qv, "posts_search", search);
        }

        if !self.flags().is_singular {
            self.parse_tax_query(ctx, &mut qv);
            let sql = {
                let mut d = self.data_mut();
                let tq = d.tax_query.as_mut().expect("parse_tax_query sets it");
                let mut tq2 = tq.clone();
                drop(d);
                let r = tq2.get_sql(ctx, &posts_t, "ID")?;
                self.data_mut().tax_query = Some(tq2);
                r
            };
            join.push_str(&sql.join);
            where_.push_str(&sql.where_);
        }

        let (tax_queries_empty, queried_terms) = {
            let d = self.data();
            let tq = d.tax_query.as_ref();
            (
                tq.is_none_or(|t| t.queries.is_empty()),
                tq.map(|t| t.queried_terms.clone()).unwrap_or_default(),
            )
        };
        if self.flags().is_tax {
            if empty(&post_type) {
                let taxonomies: Vec<&String> = queried_terms.keys().collect();
                let mut pts: Vec<Value> = Vec::new();
                for pt in rf_models::post_types::get_post_types(
                    ctx,
                    &json!({"exclude_from_search": false}),
                    "and",
                ) {
                    let obj_tax = if pt == "attachment" {
                        get_taxonomies_for_attachments(ctx)
                    } else {
                        rf_models::taxonomies::get_object_taxonomies(ctx, &[pt.as_str()])
                    };
                    if taxonomies.iter().any(|t| obj_tax.contains(t)) {
                        pts.push(json!(pt));
                    }
                }
                post_type = if pts.is_empty() {
                    json!("any")
                } else if pts.len() == 1 {
                    pts[0].clone()
                } else {
                    php_sort(&mut pts);
                    Value::Array(pts)
                };
                post_status_join = true;
            } else if arr(&post_type).iter().any(|v| *v == json!("attachment")) {
                post_status_join = true;
            }
        }

        if !queried_terms.is_empty() {
            if !isset(&qv, "taxonomy") {
                for (tax, items) in &queried_terms {
                    let first = items
                        .terms
                        .as_ref()
                        .and_then(|t| t.first().cloned())
                        .unwrap_or(Value::Null);
                    if empty(&first) {
                        continue;
                    }
                    if tax != "category" && tax != "post_tag" {
                        qv.insert("taxonomy".into(), json!(tax));
                        if items.field.as_deref() == Some("slug") {
                            qv.insert("term".into(), first);
                        } else {
                            qv.insert("term_id".into(), first);
                        }
                        break;
                    }
                }
            }
            for (tax, items) in &queried_terms {
                let first = items
                    .terms
                    .as_ref()
                    .and_then(|t| t.first().cloned())
                    .unwrap_or(Value::Null);
                if empty(&first) {
                    continue;
                }
                let field = items.field.clone().unwrap_or_default();
                if tax == "category"
                    && let Some(c) = rf_models::terms::get_term_by(ctx, &field, &first, "category")?
                {
                    qv.insert("cat".into(), json!(c.term_id));
                    qv.insert("category_name".into(), json!(c.slug));
                }
                if tax == "post_tag"
                    && let Some(t) = rf_models::terms::get_term_by(ctx, &field, &first, "post_tag")?
                {
                    qv.insert("tag_id".into(), json!(t.term_id));
                }
            }
        }

        let meta_queries_empty = self
            .data()
            .meta_query
            .as_ref()
            .is_none_or(|m| m.queries.is_empty());
        if !tax_queries_empty || !meta_queries_empty || allow {
            groupby = format!("{posts_t}.ID");
        }

        let author = get(&qv, "author");
        if !empty(&author) && vs(&author) != "0" {
            let a = rf_formatting::phpfn::addslashes(&rf_core::util::urldecode(&vs(&author)));
            let mut authors: Vec<i64> = Vec::new();
            for x in super::split_runs(&a, |c| c == ',' || c.is_whitespace()) {
                let n = intval(&x);
                if !authors.contains(&n) {
                    authors.push(n);
                }
            }
            authors.sort();
            for n in &authors {
                let key = if *n > 0 {
                    "author__in"
                } else {
                    "author__not_in"
                };
                let mut l = arr(&get(&qv, key));
                l.push(json!(n.abs()));
                qv.insert(key.into(), Value::Array(l));
            }
            qv.insert(
                "author".into(),
                json!(
                    authors
                        .iter()
                        .map(i64::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                ),
            );
        }
        if !empty_key(&qv, "author__not_in") {
            let mut l = wp_parse_id_list(&get(&qv, "author__not_in"));
            if !l.is_empty() {
                l.sort();
                where_.push_str(&format!(
                    " AND {posts_t}.post_author NOT IN ({}) ",
                    crate::util::join_ids(&l, ",")
                ));
                qv.insert("author__not_in".into(), json!(l));
            }
        } else if !empty_key(&qv, "author__in") {
            let ain = get(&qv, "author__in");
            if is_array(&ain) {
                let mut l: Vec<u64> = Vec::new();
                for x in arr(&ain) {
                    let n = absint(&x);
                    if !l.contains(&n) {
                        l.push(n);
                    }
                }
                l.sort();
                qv.insert("author__in".into(), json!(l));
            }
            let mut l: Vec<u64> = Vec::new();
            for x in crate::util::array_unique(arr(&get(&qv, "author__in"))) {
                l.push(absint(&x));
            }
            where_.push_str(&format!(
                " AND {posts_t}.post_author IN ({}) ",
                crate::util::join_ids(&l, ",")
            ));
        }
        if not_empty_str(&get(&qv, "author_name")) {
            let mut an = get_s(&qv, "author_name");
            if an.contains('/') {
                let parts: Vec<&str> = an.split('/').collect();
                let last = parts.last().copied().unwrap_or("");
                an = if truthy(&json!(last)) {
                    last.to_string()
                } else {
                    parts
                        .get(parts.len().wrapping_sub(2))
                        .copied()
                        .unwrap_or("")
                        .to_string()
                };
            }
            let an = rf_formatting::sanitize::sanitize_title_for_query(ctx, &an);
            qv.insert("author_name".into(), json!(an));
            let uid = match rf_models::users::get_user_by(ctx, "slug", &an)? {
                Some(u) => {
                    qv.insert("author".into(), json!(u.id));
                    u.id
                }
                None => {
                    qv.insert("author".into(), json!(false));
                    0
                }
            };
            whichauthor.push_str(&format!(" AND ({posts_t}.post_author = {uid})"));
        }

        if isset(&qv, "comment_count") {
            let cc = get(&qv, "comment_count");
            let cc = if matches!(cc, Value::Number(_))
                || matches!(cc, Value::String(ref s) if is_numeric(s))
            {
                json!({"value": value_intval(&cc)})
            } else {
                cc
            };
            qv.insert("comment_count".into(), cc.clone());
            if let Value::Object(ccm) = &cc
                && isset(ccm, "value")
            {
                let mut merged = Map::new();
                merged.insert("compare".into(), json!("="));
                for (k, v) in ccm {
                    merged.insert(k.clone(), v.clone());
                }
                let ops = ["=", "!=", ">", ">=", "<", "<="];
                if !matches!(merged.get("compare"), Some(Value::String(s)) if ops.contains(&s.as_str()))
                {
                    merged.insert("compare".into(), json!("="));
                }
                where_.push_str(&format!(
                    " AND {posts_t}.comment_count {} {}",
                    get_s(&merged, "compare"),
                    get_i(&merged, "value")
                ));
                qv.insert("comment_count".into(), Value::Object(merged));
            }
        }
        if isset(&qv, "post_mime_type") && not_empty_str(&get(&qv, "post_mime_type")) {
            let types: Vec<String> = arr(&get(&qv, "post_mime_type")).iter().map(vs).collect();
            whichmimetype = rf_models::posts::counts::wp_post_mime_type_where(&types, &posts_t);
        }
        where_.push_str(&search);
        where_.push_str(&whichauthor);
        where_.push_str(&whichmimetype);

        if allow {
            join.push_str(&format!(" LEFT JOIN {} AS sq1 ON ( {posts_t}.ID = sq1.post_id AND sq1.meta_key = '_wp_attached_file' )", db.postmeta()));
        }
        if !meta_queries_empty {
            let mut mq = self.data().meta_query.clone().unwrap_or_default();
            if let Some(c) = mq.get_sql(ctx, "post", &posts_t, "ID") {
                join.push_str(&c.join);
                where_.push_str(&c.where_);
            }
            self.data_mut().meta_query = Some(mq);
        }

        let rand = isset(&qv, "orderby") && get(&qv, "orderby") == json!("rand");
        if !isset(&qv, "order") {
            qv.insert("order".into(), json!(if rand { "" } else { "DESC" }));
        } else {
            let o = if rand {
                ""
            } else {
                Self::parse_order(&get(&qv, "order"))
            };
            qv.insert("order".into(), json!(o));
        }
        if let Some(Value::String(o)) = qv.get("orderby")
            && ["post__in", "post_name__in", "post_parent__in"].contains(&o.as_str())
        {
            qv.insert("order".into(), json!(""));
        }
        let order = get_s(&qv, "order");
        self.sync_out(&qv);
        let mut orderby: String;
        if empty_key(&qv, "orderby") {
            let ob = get(&qv, "orderby");
            orderby = if isset(&qv, "orderby") && (is_array(&ob) || ob == json!(false)) {
                String::new()
            } else {
                format!("{posts_t}.post_date {order}")
            };
        } else if get(&qv, "orderby") == json!("none") {
            orderby = String::new();
        } else {
            let mut parts: Vec<String> = Vec::new();
            let ob = get(&qv, "orderby");
            if is_array(&ob) {
                for (k, o) in entries(&ob) {
                    let key = rf_formatting::phpfn::addslashes(&rf_core::util::urldecode(&k));
                    let Some(parsed) = self.parse_orderby(ctx, &key) else {
                        continue;
                    };
                    parts.push(format!("{parsed} {}", Self::parse_order(&o)));
                }
                orderby = parts.join(", ");
            } else {
                let s = rf_formatting::phpfn::addslashes(&rf_core::util::urldecode(&vs(&ob)));
                qv.insert("orderby".into(), json!(s));
                self.sync_out(&qv);
                for o in s.split(' ') {
                    let Some(parsed) = self.parse_orderby(ctx, o) else {
                        continue;
                    };
                    parts.push(parsed);
                }
                orderby = parts.join(&format!(" {order}, "));
                if orderby.is_empty() {
                    orderby = format!("{posts_t}.post_date {order}");
                } else if !order.is_empty() {
                    orderby.push_str(&format!(" {order}"));
                }
            }
        }

        if !empty_key(&qv, "s") {
            let mut search_orderby = String::new();
            let obq = get(&qv, "orderby");
            if (!empty_key(&qv, "search_orderby_title") && (empty(&obq) && !self.flags().is_feed))
                || (isset(&qv, "orderby") && obq == json!("relevance"))
            {
                search_orderby = self.parse_search_order(ctx, &qv);
            }
            if !suppress && has_filter(ctx, "posts_search_orderby") {
                self.sync_out(&qv);
                let snap = self.to_value();
                search_orderby = vs(&self.with_hook(ctx, || {
                    apply_filters(ctx, "posts_search_orderby", json!(search_orderby), &[snap])
                }));
                self.sync_in(&mut qv);
            }
            if !search_orderby.is_empty() {
                orderby = if orderby.is_empty() {
                    search_orderby
                } else {
                    format!("{search_orderby}, {orderby}")
                };
            }
        }

        let mut post_type_cap = String::new();
        let mut post_type_object: Option<rf_models::PostType> = None;
        if is_array(&post_type) && arr(&post_type).len() > 1 {
            post_type_cap = "multiple_post_type".into();
        } else {
            if is_array(&post_type) {
                post_type = arr(&post_type).into_iter().next().unwrap_or(json!(false));
            }
            post_type_object =
                rf_models::post_types::get_post_type_object(ctx, &vs(&post_type)).cloned();
            if post_type_object.is_none() {
                post_type_cap = vs(&post_type);
            }
        }

        if isset(&qv, "post_password") {
            where_.push_str(&format!(
                " AND {posts_t}.post_password = {}",
                q(&get_s(&qv, "post_password"))
            ));
            if empty_key(&qv, "perm") {
                qv.insert("perm".into(), json!("readable"));
            }
        } else if isset(&qv, "has_password") {
            where_.push_str(&format!(
                " AND {posts_t}.post_password {} ''",
                if truthy(&get(&qv, "has_password")) {
                    "!="
                } else {
                    "="
                }
            ));
        }
        if !empty_key(&qv, "comment_status") {
            where_.push_str(&format!(
                " AND {posts_t}.comment_status = {} ",
                q(&get_s(&qv, "comment_status"))
            ));
        }
        if !empty_key(&qv, "ping_status") {
            where_.push_str(&format!(
                " AND {posts_t}.ping_status = {} ",
                q(&get_s(&qv, "ping_status"))
            ));
        }

        let f = self.flags();
        let mut skip_post_status = false;
        let post_type_where: String;
        let pt_is_any = post_type == json!("any");
        if pt_is_any {
            let types = rf_models::post_types::get_post_types(
                ctx,
                &json!({"exclude_from_search": false}),
                "and",
            );
            if types.is_empty() {
                post_type_where = " AND 1=0 ".into();
                skip_post_status = true;
            } else {
                let l: Vec<String> = types.iter().map(|t| crate::util::esc_sql(t)).collect();
                post_type_where = format!(" AND {posts_t}.post_type IN ('{}')", l.join("', '"));
            }
        } else if !empty(&post_type) && is_array(&post_type) {
            let mut l = arr(&post_type);
            php_sort(&mut l);
            let l: Vec<String> = l.iter().map(|t| crate::util::esc_sql(&vs(t))).collect();
            post_type_where = format!(" AND {posts_t}.post_type IN ('{}')", l.join("', '"));
        } else if !empty(&post_type) {
            post_type_where = format!(" AND {posts_t}.post_type = {}", q(&vs(&post_type)));
            post_type_object =
                rf_models::post_types::get_post_type_object(ctx, &vs(&post_type)).cloned();
        } else if f.is_attachment {
            post_type_where = format!(" AND {posts_t}.post_type = 'attachment'");
            post_type_object =
                rf_models::post_types::get_post_type_object(ctx, "attachment").cloned();
        } else if f.is_page {
            post_type_where = format!(" AND {posts_t}.post_type = 'page'");
            post_type_object = rf_models::post_types::get_post_type_object(ctx, "page").cloned();
        } else {
            post_type_where = format!(" AND {posts_t}.post_type = 'post'");
            post_type_object = rf_models::post_types::get_post_type_object(ctx, "post").cloned();
        }

        let edit_cap = "edit_post";
        let read_cap = "read_post";
        let (edit_others_cap, read_private_cap) = match &post_type_object {
            Some(o) => (
                o.cap.get("edit_others_posts").cloned().unwrap_or_default(),
                o.cap.get("read_private_posts").cloned().unwrap_or_default(),
            ),
            None => (
                format!("edit_others_{post_type_cap}s"),
                format!("read_private_{post_type_cap}s"),
            ),
        };
        let user_id = rf_models::users::get_current_user_id(ctx);
        let mut q_status: Vec<String> = Vec::new();
        let can = |cap: &str| rf_models::capabilities::current_user_can(ctx, cap, &[]);
        if skip_post_status {
            where_.push_str(&post_type_where);
        } else if !empty_key(&qv, "post_status") {
            where_.push_str(&post_type_where);
            let mut statuswheres: Vec<String> = Vec::new();
            let ps = get(&qv, "post_status");
            let mut qs: Vec<Value> = if is_array(&ps) {
                arr(&ps)
            } else {
                vs(&ps).split(',').map(|s| json!(s)).collect()
            };
            php_sort(&mut qs);
            q_status = qs.iter().map(vs).collect();
            let qs_has = |s: &str| qs.iter().any(|v| *v == json!(s));
            let mut r_status: Vec<String> = Vec::new();
            let mut p_status: Option<Vec<String>> = Some(Vec::new());
            let mut e_status: Vec<String> = Vec::new();
            if qs_has("any") {
                for st in rf_models::post_types::get_post_stati(
                    ctx,
                    &json!({"exclude_from_search": true}),
                    "and",
                ) {
                    if !qs_has(&st) {
                        e_status.push(format!("{posts_t}.post_status <> {}", q(&st)));
                    }
                }
            } else {
                for st in rf_models::post_types::get_post_stati(ctx, &json!({}), "and") {
                    if qs_has(&st) {
                        let w = format!("{posts_t}.post_status = {}", q(&st));
                        if st == "private" {
                            p_status.as_mut().expect("set").push(w);
                        } else {
                            r_status.push(w);
                        }
                    }
                }
            }
            let perm = get_s(&qv, "perm");
            if empty_key(&qv, "perm") || perm != "readable" {
                r_status.extend(p_status.take().unwrap_or_default());
            }
            if !e_status.is_empty() {
                statuswheres.push(format!("({})", e_status.join(" AND ")));
            }
            if !r_status.is_empty() {
                if !empty_key(&qv, "perm") && perm == "editable" && !can(&edit_others_cap) {
                    statuswheres.push(format!(
                        "({posts_t}.post_author = {user_id} AND ({}))",
                        r_status.join(" OR ")
                    ));
                } else {
                    statuswheres.push(format!("({})", r_status.join(" OR ")));
                }
            }
            if let Some(p) = &p_status
                && !p.is_empty()
            {
                if !empty_key(&qv, "perm") && perm == "readable" && !can(&read_private_cap) {
                    statuswheres.push(format!(
                        "({posts_t}.post_author = {user_id} AND ({}))",
                        p.join(" OR ")
                    ));
                } else {
                    statuswheres.push(format!("({})", p.join(" OR ")));
                }
            }
            if post_status_join {
                join.push_str(&format!(
                    " LEFT JOIN {posts_t} AS p2 ON ({posts_t}.post_parent = p2.ID) "
                ));
                for sw in statuswheres.iter_mut() {
                    *sw = format!(
                        "({sw} OR ({posts_t}.post_status = 'inherit' AND {}))",
                        sw.replace(&posts_t, "p2")
                    );
                }
            }
            let where_status = statuswheres.join(" OR ");
            if !where_status.is_empty() {
                where_.push_str(&format!(" AND ({where_status})"));
            }
        } else if !f.is_singular {
            let mut queried: Vec<Value> = if pt_is_any {
                rf_models::post_types::get_post_types(
                    ctx,
                    &json!({"exclude_from_search": false}),
                    "and",
                )
                .into_iter()
                .map(Value::String)
                .collect()
            } else if is_array(&post_type) {
                arr(&post_type)
            } else if !empty(&post_type) {
                vec![post_type.clone()]
            } else {
                vec![json!("post")]
            };
            if !queried.is_empty() {
                php_sort(&mut queried);
                let mut clauses: Vec<String> = Vec::new();
                let logged_in = rf_models::users::is_user_logged_in(ctx);
                for qpt in &queried {
                    let qpt = vs(qpt);
                    let obj = rf_models::post_types::get_post_type_object(ctx, &qpt).cloned();
                    let mut tw = format!("({posts_t}.post_type = {} AND (", q(&qpt));
                    let public: Vec<String> =
                        rf_models::post_types::get_post_stati(ctx, &json!({"public": true}), "and")
                            .iter()
                            .map(|s| format!("{posts_t}.post_status = {}", q(s)))
                            .collect();
                    tw.push_str(&public.join(" OR "));
                    if f.is_admin {
                        for s in rf_models::post_types::get_post_stati(
                            ctx,
                            &json!({"protected": true, "show_in_admin_all_list": true}),
                            "and",
                        ) {
                            tw.push_str(&format!(" OR {posts_t}.post_status = {}", q(&s)));
                        }
                    }
                    if logged_in && let Some(o) = &obj {
                        let rpc = o.cap.get("read_private_posts").cloned().unwrap_or_default();
                        for s in rf_models::post_types::get_post_stati(
                            ctx,
                            &json!({"private": true}),
                            "and",
                        ) {
                            if can(&rpc) {
                                tw.push_str(&format!(" \nOR {posts_t}.post_status = {}", q(&s)));
                            } else {
                                tw.push_str(&format!(" \nOR ({posts_t}.post_author = {user_id} AND {posts_t}.post_status = {})", q(&s)));
                            }
                        }
                    }
                    tw.push_str("))");
                    clauses.push(tw);
                }
                if !clauses.is_empty() {
                    where_.push_str(&format!(" AND ({})", clauses.join(" OR ")));
                }
            } else {
                where_.push_str(" AND 1=0 ");
            }
        } else {
            where_.push_str(&post_type_where);
        }

        if !suppress {
            where_ = self.qfilter(ctx, &mut qv, "posts_where", where_);
            join = self.qfilter(ctx, &mut qv, "posts_join", join);
        }

        let f = self.flags();
        if empty_key(&qv, "nopaging") && !f.is_singular {
            page = absint(&get(&qv, "paged"));
            if page == 0 {
                page = 1;
            }
            let ppp = get_i(&qv, "posts_per_page");
            let pgstrt = if isset(&qv, "offset")
                && crate::util::is_scalar(&get(&qv, "offset"))
                && is_numeric(&get_s(&qv, "offset"))
            {
                let o = absint(&get(&qv, "offset"));
                qv.insert("offset".into(), json!(o));
                format!("{o}, ")
            } else {
                format!("{}, ", ((page as i64 - 1) * ppp).unsigned_abs())
            };
            limits = format!("LIMIT {pgstrt}{ppp}");
        }

        if f.is_comment_feed && !f.is_singular {
            let comments_t = db.comments();
            let (mut cjoin, mut cwhere, mut cgroupby) = if f.is_archive || f.is_search {
                (
                    format!(
                        "JOIN {posts_t} ON ( {comments_t}.comment_post_ID = {posts_t}.ID ) {join} "
                    ),
                    format!(
                        "WHERE comment_approved = '1' AND {comments_t}.comment_type != 'note' {where_}"
                    ),
                    format!("{comments_t}.comment_id"),
                )
            } else {
                (
                    format!("JOIN {posts_t} ON ( {comments_t}.comment_post_ID = {posts_t}.ID )"),
                    format!(
                        "WHERE ( post_status = 'publish' OR ( post_status = 'inherit' AND post_type = 'attachment' ) ) AND comment_approved = '1' AND {comments_t}.comment_type != 'note'"
                    ),
                    String::new(),
                )
            };
            let mut corderby = String::new();
            let mut climits = String::new();
            if !suppress {
                cjoin = self.qfilter(ctx, &mut qv, "comment_feed_join", cjoin);
                cwhere = self.qfilter(ctx, &mut qv, "comment_feed_where", cwhere);
                cgroupby = self.qfilter(ctx, &mut qv, "comment_feed_groupby", cgroupby);
                corderby = self.qfilter(
                    ctx,
                    &mut qv,
                    "comment_feed_orderby",
                    "comment_date_gmt DESC".into(),
                );
                climits = format!("LIMIT {}", value_intval(&get_option(ctx, "posts_per_rss")));
                climits = self.qfilter(ctx, &mut qv, "comment_feed_limits", climits);
            }
            let cgroupby = if cgroupby.is_empty() {
                String::new()
            } else {
                format!("GROUP BY {cgroupby}")
            };
            let corderby = if corderby.is_empty() {
                String::new()
            } else {
                format!("ORDER BY {corderby}")
            };
            let comments_request = format!(
                "SELECT {distinct} {comments_t}.comment_ID FROM {comments_t} {cjoin} {cwhere} {cgroupby} {corderby} {climits}"
            );
            let comment_ids = self.cached_comment_ids(ctx, &comments_request, true)?;
            let mut post_ids: Vec<String> = Vec::new();
            {
                let comments = self.load_comments(ctx, &comment_ids)?;
                for c in &comments {
                    post_ids.push(c.comment_post_id.to_string());
                }
                let mut d = self.data_mut();
                d.comment_count = comments.len() as i64;
                d.comments = comments;
            }
            join = String::new();
            where_ = if post_ids.is_empty() {
                "AND 0".into()
            } else {
                format!("AND {posts_t}.ID IN ({}) ", post_ids.join(","))
            };
        }

        let mut c = Clauses {
            where_,
            groupby,
            join,
            orderby,
            distinct,
            fields: fields.clone(),
            limits,
        };
        if !suppress {
            c.where_ = self.qfilter(ctx, &mut qv, "posts_where_paged", c.where_);
            c.groupby = self.qfilter(ctx, &mut qv, "posts_groupby", c.groupby);
            c.join = self.qfilter(ctx, &mut qv, "posts_join_paged", c.join);
            c.orderby = self.qfilter(ctx, &mut qv, "posts_orderby", c.orderby);
            c.distinct = self.qfilter(ctx, &mut qv, "posts_distinct", c.distinct);
            c.limits = self.qfilter(ctx, &mut qv, "post_limits", c.limits);
            c.fields = self.qfilter(ctx, &mut qv, "posts_fields", c.fields);
            if has_filter(ctx, "posts_clauses") {
                self.sync_out(&qv);
                let r = self.filter_this(ctx, "posts_clauses", c.to_value());
                self.sync_in(&mut qv);
                c.assign_from_value(&r);
            }
        }
        if has_filter(ctx, "posts_selection") {
            do_action(
                ctx,
                "posts_selection",
                &[json!(format!(
                    "{}{}{}{}{}",
                    c.where_, c.groupby, c.orderby, c.limits, c.join
                ))],
            );
        }
        if !suppress {
            c.where_ = self.qfilter(ctx, &mut qv, "posts_where_request", c.where_);
            c.groupby = self.qfilter(ctx, &mut qv, "posts_groupby_request", c.groupby);
            c.join = self.qfilter(ctx, &mut qv, "posts_join_request", c.join);
            c.orderby = self.qfilter(ctx, &mut qv, "posts_orderby_request", c.orderby);
            c.distinct = self.qfilter(ctx, &mut qv, "posts_distinct_request", c.distinct);
            c.fields = self.qfilter(ctx, &mut qv, "posts_fields_request", c.fields);
            c.limits = self.qfilter(ctx, &mut qv, "post_limits_request", c.limits);
            if has_filter(ctx, "posts_clauses_request") {
                self.sync_out(&qv);
                let r = self.filter_this(ctx, "posts_clauses_request", c.to_value());
                self.sync_in(&mut qv);
                c.assign_from_value(&r);
            }
        }
        let clauses_value = c.to_value();
        if !c.groupby.is_empty() {
            c.groupby = format!("GROUP BY {}", c.groupby);
        }
        if !c.orderby.is_empty() {
            c.orderby = format!("ORDER BY {}", c.orderby);
        }
        let found_rows = if !truthy(&get(&qv, "no_found_rows")) && !c.limits.is_empty() {
            "SQL_CALC_FOUND_ROWS"
        } else {
            ""
        };
        fields = c.fields.clone();
        let old_request = sql_request(found_rows, &c.distinct, &fields, &posts_t, &c);
        let mut request = old_request.clone();
        self.data_mut().request = Some(request.clone());
        if !suppress {
            request = self.qfilter(ctx, &mut qv, "posts_request", request);
            self.data_mut().request = Some(request.clone());
        }
        let mut pre: Option<Vec<Post>> = None;
        if has_filter(ctx, "posts_pre_query") {
            self.sync_out(&qv);
            let r = self.filter_this(ctx, "posts_pre_query", Value::Null);
            self.sync_in(&mut qv);
            if !r.is_null() {
                pre = Some(posts_from_value(ctx, &r));
            }
        }
        self.sync_out(&qv);

        let mut id_query_is_cacheable = !c.orderby.to_uppercase().contains(" RAND(");
        let cacheable = [
            format!("{posts_t}.*"),
            format!("{posts_t}.ID, {posts_t}.post_parent"),
            format!("{posts_t}.ID"),
        ];
        if !cacheable.contains(&fields) {
            id_query_is_cacheable = false;
        }
        let mut last_changed = vec![rf_models::posts::wp_cache_get_last_changed(ctx, "posts")];
        if !tax_queries_empty
            || self
                .data()
                .tax_query
                .as_ref()
                .is_some_and(|t| !t.queries.is_empty())
        {
            last_changed.push(rf_models::posts::wp_cache_get_last_changed(ctx, "terms"));
        }
        let cache_results = truthy(&get(&qv, "cache_results"));
        let upd_term = truthy(&get(&qv, "update_post_term_cache"));
        let upd_meta = truthy(&get(&qv, "update_post_meta_cache"));
        let fields_qv = get_s(&qv, "fields");
        let mut cache_key = String::new();
        let mut cache_found = false;
        let mut posts: Option<Vec<Post>> = pre;
        if cache_results && id_query_is_cacheable {
            let new_request = request.replace(&fields, &format!("{posts_t}.*"));
            cache_key = self.generate_cache_key(ctx, &qv, &new_request);
            if posts.is_none()
                && let Some(cached) =
                    wp_cache_get_salted(ctx, &cache_key, "post-queries", &last_changed)
                && truthy(&cached)
            {
                cache_found = true;
                let ids: Vec<u64> = arr(&cached["posts"]).iter().map(absint).collect();
                {
                    let mut d = self.data_mut();
                    d.post_count = ids.len() as i64;
                    d.found_posts = value_intval(&cached["found_posts"]);
                    d.max_num_pages = value_intval(&cached["max_num_pages"]);
                }
                if fields_qv == "ids" {
                    self.data_mut().posts = ids.iter().map(|i| id_post(*i, 0)).collect();
                    return Ok(PostsResult::Ids(ids));
                } else if fields_qv == "id=>parent" {
                    let mut map = IndexMap::new();
                    let mut ps = Vec::new();
                    for id in &ids {
                        let parent = match ctx
                            .cache
                            .borrow_mut()
                            .get(&format!("post_parent:{id}"), "posts")
                        {
                            Some(v) => absint(&v),
                            None => continue,
                        };
                        map.insert(*id, parent);
                        ps.push(id_post(*id, parent));
                    }
                    if map.len() != ids.len() {
                        map.clear();
                        ps.clear();
                        for id in &ids {
                            let parent = rf_models::posts::get_post(ctx, *id)?
                                .map(|p| p.post_parent)
                                .unwrap_or(0);
                            map.insert(*id, parent);
                            ps.push(id_post(*id, parent));
                        }
                    }
                    self.data_mut().posts = ps;
                    return Ok(PostsResult::IdParent(map));
                } else {
                    prime_post_caches(ctx, &ids, upd_term, upd_meta)?;
                    let mut ps = Vec::new();
                    for id in ids {
                        if let Some(p) = rf_models::posts::get_post(ctx, id)? {
                            ps.push(p);
                        }
                    }
                    posts = Some(ps);
                }
            }
        }
        let want_found = !truthy(&get(&qv, "no_found_rows")) && !c.limits.is_empty();

        if fields_qv == "ids" {
            let (ids, found): (Vec<u64>, Option<u64>) = match posts {
                Some(p) => (p.iter().map(|p| p.id).collect(), None),
                None => {
                    let (rows, found) = Self::select(ctx, &request, want_found)?;
                    (
                        rows.iter()
                            .map(|r| {
                                r.0.values()
                                    .next()
                                    .and_then(|v| v.as_deref())
                                    .map(intval)
                                    .unwrap_or(0) as u64
                            })
                            .collect(),
                        found,
                    )
                }
            };
            {
                let mut d = self.data_mut();
                d.posts = ids.iter().map(|i| id_post(*i, 0)).collect();
                d.post_count = ids.len() as i64;
            }
            self.set_found_posts(ctx, &mut qv, &c.limits, found, ids.len())?;
            if cache_results && id_query_is_cacheable {
                let d = self.data();
                let v = json!({"posts": ids, "found_posts": d.found_posts, "max_num_pages": d.max_num_pages});
                drop(d);
                wp_cache_set_salted(ctx, &cache_key, v, "post-queries", &last_changed);
            }
            return Ok(PostsResult::Ids(ids));
        }
        if fields_qv == "id=>parent" {
            let (pairs, found): (Vec<(u64, u64)>, Option<u64>) = match posts {
                Some(p) => (p.iter().map(|p| (p.id, p.post_parent)).collect(), None),
                None => {
                    let (rows, found) = Self::select(ctx, &request, want_found)?;
                    (
                        rows.iter()
                            .map(|r| (r.u64("ID"), r.u64("post_parent")))
                            .collect(),
                        found,
                    )
                }
            };
            {
                let mut d = self.data_mut();
                d.posts = pairs.iter().map(|(i, p)| id_post(*i, *p)).collect();
                d.post_count = pairs.len() as i64;
            }
            self.set_found_posts(ctx, &mut qv, &c.limits, found, pairs.len())?;
            let mut map = IndexMap::new();
            for (i, p) in &pairs {
                map.insert(*i, *p);
                ctx.cache
                    .borrow_mut()
                    .add(&format!("post_parent:{i}"), json!(p), "posts");
            }
            if cache_results && id_query_is_cacheable {
                let ids: Vec<u64> = pairs.iter().map(|(i, _)| *i).collect();
                let d = self.data();
                let v = json!({"posts": ids, "found_posts": d.found_posts, "max_num_pages": d.max_num_pages});
                drop(d);
                wp_cache_set_salted(ctx, &cache_key, v, "post-queries", &last_changed);
            }
            return Ok(PostsResult::IdParent(map));
        }

        let is_unfiltered_query = old_request == request && fields == format!("{posts_t}.*");
        let mut posts: Vec<Post> = match posts {
            Some(p) => p,
            None => {
                let ext_cache = false;
                let mut split = is_unfiltered_query
                    && (ext_cache || (!c.limits.is_empty() && get_i(&qv, "posts_per_page") < 500));
                if has_filter(ctx, "split_the_query") {
                    let snap = self.to_value();
                    split = truthy(&self.with_hook(ctx, || {
                        apply_filters(
                            ctx,
                            "split_the_query",
                            json!(split),
                            &[snap, json!(old_request), clauses_value.clone()],
                        )
                    }));
                }
                if split {
                    let mut r = format!(
                        "SELECT {found_rows} {} {posts_t}.ID\n\t\t\t\t\t FROM {posts_t} {}\n\t\t\t\t\t WHERE 1=1 {}\n\t\t\t\t\t {}\n\t\t\t\t\t {}\n\t\t\t\t\t {}",
                        c.distinct, c.join, c.where_, c.groupby, c.orderby, c.limits
                    );
                    if has_filter(ctx, "posts_request_ids") {
                        let snap = self.to_value();
                        r = vs(&self.with_hook(ctx, || {
                            apply_filters(ctx, "posts_request_ids", json!(r), &[snap])
                        }));
                    }
                    self.data_mut().request = Some(r.clone());
                    let (rows, found) = Self::select(ctx, &r, want_found)?;
                    let ids: Vec<u64> = rows
                        .iter()
                        .map(|r| {
                            r.0.values()
                                .next()
                                .and_then(|v| v.as_deref())
                                .map(intval)
                                .unwrap_or(0) as u64
                        })
                        .collect();
                    if !ids.is_empty() {
                        self.data_mut().posts = ids.iter().map(|i| id_post(*i, 0)).collect();
                        self.set_found_posts(ctx, &mut qv, &c.limits, found, ids.len())?;
                        prime_post_caches(ctx, &ids, upd_term, upd_meta)?;
                        let mut ps = Vec::new();
                        for id in ids {
                            if let Some(p) = rf_models::posts::get_post(ctx, id)? {
                                ps.push(p);
                            }
                        }
                        ps
                    } else {
                        Vec::new()
                    }
                } else {
                    let (rows, found) = Self::select(ctx, &request, want_found)?;
                    let ps: Vec<Post> = rows.iter().map(Post::from_row).collect();
                    self.data_mut().posts = ps.clone();
                    self.set_found_posts(ctx, &mut qv, &c.limits, found, ps.len())?;
                    ps
                }
            }
        };
        let unfiltered_ids: Vec<u64> = posts.iter().map(|p| p.id).collect();
        if cache_results && id_query_is_cacheable && !cache_found {
            let d = self.data();
            let v = json!({"posts": unfiltered_ids, "found_posts": d.found_posts, "max_num_pages": d.max_num_pages});
            drop(d);
            wp_cache_set_salted(ctx, &cache_key, v, "post-queries", &last_changed);
        }
        let unfiltered_posts = posts.clone();
        if !suppress && has_filter(ctx, "posts_results") {
            self.data_mut().posts = posts.clone();
            self.sync_out(&qv);
            let r = self.filter_this(ctx, "posts_results", posts_to_value(&posts));
            self.sync_in(&mut qv);
            posts = posts_from_value(ctx, &r);
        }

        let f = self.flags();
        if !posts.is_empty() && (f.is_single || f.is_page) {
            let status = rf_models::posts::get_post_status_of(ctx, &posts[0])?;
            if posts[0].post_type == "attachment" && posts[0].post_parent == 0 {
                let mut d = self.data_mut();
                d.flags.is_page = false;
                d.flags.is_single = true;
                d.flags.is_attachment = true;
            }
            if !q_status.contains(&status) {
                let obj = rf_models::post_types::get_post_status_object(ctx, &status).cloned();
                let first_id = json!(posts[0].id);
                match obj {
                    Some(o) if !o.public => {
                        if !rf_models::users::is_user_logged_in(ctx) {
                            posts.clear();
                        } else if o.protected {
                            if !rf_models::capabilities::current_user_can(
                                ctx,
                                edit_cap,
                                std::slice::from_ref(&first_id),
                            ) {
                                posts.clear();
                            } else {
                                self.data_mut().flags.is_preview = true;
                                if status != "future" {
                                    posts[0].post_date = rf_l10n::current_time(ctx, "mysql", false);
                                }
                            }
                        } else if o.private {
                            if !rf_models::capabilities::current_user_can(
                                ctx,
                                read_cap,
                                std::slice::from_ref(&first_id),
                            ) {
                                posts.clear();
                            }
                        } else {
                            posts.clear();
                        }
                    }
                    None if !rf_models::capabilities::current_user_can(
                        ctx,
                        edit_cap,
                        std::slice::from_ref(&first_id),
                    ) =>
                    {
                        posts.clear();
                    }
                    _ => {}
                }
            }
            if self.flags().is_preview
                && !posts.is_empty()
                && rf_models::capabilities::current_user_can(ctx, edit_cap, &[json!(posts[0].id)])
                && has_filter(ctx, "the_preview")
            {
                self.sync_out(&qv);
                let r = self.filter_this(ctx, "the_preview", posts[0].to_value());
                self.sync_in(&mut qv);
                if let Some(p) = posts_from_value(ctx, &json!([r])).into_iter().next() {
                    posts[0] = p;
                }
            }
        }

        let f = self.flags();
        if !posts.is_empty() && f.is_comment_feed && f.is_singular {
            let comments_t = db.comments();
            let cjoin = self.qfilter(ctx, &mut qv, "comment_feed_join", String::new());
            let cwhere = self.qfilter(
                ctx,
                &mut qv,
                "comment_feed_where",
                format!("WHERE comment_post_ID = '{}' AND comment_approved = '1' AND {comments_t}.comment_type != 'note'", posts[0].id),
            );
            let cgroupby = self.qfilter(ctx, &mut qv, "comment_feed_groupby", String::new());
            let cgroupby = if cgroupby.is_empty() {
                String::new()
            } else {
                format!("GROUP BY {cgroupby}")
            };
            let corderby = self.qfilter(
                ctx,
                &mut qv,
                "comment_feed_orderby",
                "comment_date_gmt DESC".into(),
            );
            let corderby = if corderby.is_empty() {
                String::new()
            } else {
                format!("ORDER BY {corderby}")
            };
            let climits = format!("LIMIT {}", value_intval(&get_option(ctx, "posts_per_rss")));
            let climits = self.qfilter(ctx, &mut qv, "comment_feed_limits", climits);
            let comments_request = format!(
                "SELECT {comments_t}.comment_ID FROM {comments_t} {cjoin} {cwhere} {cgroupby} {corderby} {climits}"
            );
            let ids = self.cached_comment_ids(ctx, &comments_request, false)?;
            let comments = self.load_comments(ctx, &ids)?;
            let mut d = self.data_mut();
            d.comment_count = comments.len() as i64;
            d.comments = comments;
        }

        let sticky = get_option(ctx, "sticky_posts");
        if self.flags().is_home
            && page <= 1
            && is_array(&sticky)
            && truthy(&sticky)
            && !truthy(&get(&qv, "ignore_sticky_posts"))
        {
            let mut sticky_posts: Vec<Value> = arr(&sticky);
            let num = posts.len();
            let mut sticky_offset = 0usize;
            for i in 0..num {
                let pid = posts[i].id as i64;
                if let Some(pos) = sticky_posts
                    .iter()
                    .position(|v| matches!(v, Value::Number(n) if n.as_i64() == Some(pid)))
                {
                    let sp = posts.remove(i);
                    posts.insert(sticky_offset, sp);
                    sticky_offset += 1;
                    sticky_posts.remove(pos);
                }
            }
            if !sticky_posts.is_empty() && !empty_key(&qv, "post__not_in") {
                let not_in: Vec<String> = arr(&get(&qv, "post__not_in")).iter().map(vs).collect();
                sticky_posts.retain(|v| !not_in.contains(&vs(v)));
            }
            if !sticky_posts.is_empty() {
                let n = sticky_posts.len();
                let stickies = get_posts(
                    ctx,
                    &json!({
                        "post__in": sticky_posts,
                        "post_type": post_type,
                        "post_status": "publish",
                        "posts_per_page": n,
                        "suppress_filters": get(&qv, "suppress_filters"),
                        "cache_results": get(&qv, "cache_results"),
                        "update_post_meta_cache": get(&qv, "update_post_meta_cache"),
                        "update_post_term_cache": get(&qv, "update_post_term_cache"),
                        "lazy_load_term_meta": get(&qv, "lazy_load_term_meta"),
                    }),
                );
                for sp in stickies {
                    posts.insert(sticky_offset.min(posts.len()), sp);
                    sticky_offset += 1;
                }
            }
        }

        if !suppress && has_filter(ctx, "the_posts") {
            self.data_mut().posts = posts.clone();
            self.sync_out(&qv);
            let r = self.filter_this(ctx, "the_posts", posts_to_value(&posts));
            self.sync_in(&mut qv);
            posts = posts_from_value(ctx, &r);
        }

        if !posts.is_empty() {
            if cache_results {
                if is_unfiltered_query && unfiltered_posts == posts {
                    update_post_caches(ctx, &posts, upd_term, upd_meta)?;
                } else {
                    let ids: Vec<u64> = posts.iter().map(|p| p.id).collect();
                    prime_post_caches(ctx, &ids, upd_term, upd_meta)?;
                }
            }
            let mut d = self.data_mut();
            d.post_count = posts.len() as i64;
            d.post = posts.first().cloned();
            d.posts = posts.clone();
        } else {
            let mut d = self.data_mut();
            d.post_count = 0;
            d.posts = Vec::new();
        }
        let _ = get_i(&qv, "update_menu_item_cache");
        self.sync_out(&qv);
        Ok(PostsResult::Posts(posts))
    }

    /// Comment IDs for a comment-feed request, through the `comment-queries` cache.
    fn cached_comment_ids(&self, ctx: &Ctx, sql: &str, with_posts: bool) -> RfResult<Vec<u64>> {
        let key = format!("comment_feed:{}", rf_core::util::md5_hex(sql.as_bytes()));
        let mut lc = vec![rf_models::posts::wp_cache_get_last_changed(ctx, "comment")];
        if with_posts {
            lc.push(rf_models::posts::wp_cache_get_last_changed(ctx, "posts"));
        }
        if let Some(v) = wp_cache_get_salted(ctx, &key, "comment-queries", &lc) {
            return Ok(arr(&v).iter().map(absint).collect());
        }
        let ids: Vec<u64> = ctx
            .db()
            .get_col(sql, ())?
            .iter()
            .map(|s| intval(s) as u64)
            .collect();
        wp_cache_set_salted(ctx, &key, json!(ids), "comment-queries", &lc);
        Ok(ids)
    }

    fn load_comments(&self, ctx: &Ctx, ids: &[u64]) -> RfResult<Vec<rf_models::Comment>> {
        rf_models::comments::_prime_comment_caches(ctx, ids, true)?;
        let mut out = Vec::new();
        for id in ids {
            if let Some(c) = rf_models::comments::get_comment(ctx, *id)? {
                out.push(c);
            }
        }
        Ok(out)
    }
}
